//! FB2 → XHTML для читалки: разделы, оглавление, картинки.
//!
//! Разметка как у fb2.js из foliate-js (элементы HTML с классами по именам элементов FB2), но
//! книга разбирается на Rust — в браузере DOMParser тратил на 3 МБ XML больше 100 мс — и
//! большие разделы (часть романа со всеми главами) делятся по вложенным разделам, чтобы
//! читалка не верстала сотни килобайт текста ради одной страницы.
//!
//! Позиции чтения (CFI) привязаны к этой разметке: при её изменении нужно увеличить VERSION
//! (читалка тогда откроет книгу по проценту, а не по устаревшему CFI).

use std::collections::HashMap;

use base64::Engine;
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::Serialize;

use super::xml::{decode, push_ref};
use crate::error::{Error, Result};

pub const VERSION: u32 = 1;

/// Раздел больше этого (байт текста) делится: по подразделам, а длинные цепочки абзацев —
/// по размеру. Вёрстка такого куска в WebView2 — десятки миллисекунд.
const SPLIT_TEXT: usize = 100_000;
/// Цепочка абзацев режется перед подзаголовком, если набралось столько текста.
const MIN_RUN_TEXT: usize = 40_000;

/// Стили разделов — из fb2.js (foliate-js, MIT), с поправкой на разметку ниже.
pub(crate) const STYLE: &str = r#"@namespace epub "http://www.idpf.org/2007/ops";
body > img, section > img { display: block; margin: auto; }
.title h1 { text-align: center; }
body > section > .title, body.notesBodyType > .title { margin: 3em 0; }
body.notesBodyType > section .title h1 { text-align: start; font-size: 1em; }
body.notesBodyType > section .title { margin: 1em 0; }
p { text-indent: 1em; margin: 0; }
:not(p) + p, p:first-child { text-indent: 0; }
.poem p { text-indent: 0; margin: 1em 0; }
.text-author, .date { text-align: end; }
.text-author:before { content: "—"; }
table { border-collapse: collapse; }
td, th { padding: .25em; }
a[epub|type~="noteref"] { font-size: .75em; vertical-align: super; }
body:not(.notesBodyType) > .title, body:not(.notesBodyType) > .epigraph { margin: 3em 0; }
.cont > p:first-child { text-indent: 1em; }
"#;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SectionInfo {
    /// Размер для подсчёта прогресса (байты XHTML).
    pub size: usize,
    /// false — вне основного текста (примечания).
    pub linear: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TocEntry {
    pub label: String,
    /// «номер раздела» или «номер раздела#data-foliate-id».
    pub href: String,
    pub subitems: Vec<TocEntry>,
}

/// Всё о книге, кроме самих разделов: читалка получает это вместе со сведениями о книге.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Manifest {
    pub version: u32,
    pub language: Option<String>,
    pub sections: Vec<SectionInfo>,
    pub toc: Vec<TocEntry>,
    /// id элемента (сноски, раздела) → номер раздела: для ссылок «#n12».
    pub ids: HashMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Binary {
    pub content_type: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fb2Book {
    pub manifest: Manifest,
    /// XHTML разделов.
    pub sections: Vec<String>,
    pub binaries: HashMap<String, Binary>,
}

// --- Разбор в дерево ---

#[derive(Debug)]
enum Node {
    Element(Element),
    Text(String),
}

#[derive(Debug, Default)]
struct Element {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
}

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    fn text(&self, out: &mut String) {
        for node in &self.children {
            match node {
                Node::Text(t) => out.push_str(t),
                Node::Element(e) => {
                    e.text(out);
                    out.push(' ');
                }
            }
        }
    }

    /// Длина текста поддерева (для решения, делить ли раздел).
    fn text_len(&self) -> usize {
        self.children
            .iter()
            .map(|n| match n {
                Node::Text(t) => t.len(),
                Node::Element(e) => e.text_len(),
            })
            .sum()
    }
}

fn local(name: &str) -> String {
    match name.rsplit_once(':') {
        Some((_, local)) => local.to_string(),
        None => name.to_string(),
    }
}

fn start_element(e: &quick_xml::events::BytesStart<'_>) -> Element {
    let attrs = e
        .attributes()
        .with_checks(false)
        .flatten()
        .filter_map(|a| {
            let value = a
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()?
                .into_owned();
            Some((local(a.key.as_ref()), value))
        })
        .collect();
    Element {
        name: local(e.name().as_ref()),
        attrs,
        children: Vec::new(),
    }
}

fn push_text(parent: &mut Element, text: &str) {
    if let Some(Node::Text(last)) = parent.children.last_mut() {
        last.push_str(text);
    } else {
        parent.children.push(Node::Text(text.to_string()));
    }
}

/// Дерево документа. Незакрытые и лишние закрывающие теги прощаются, как в разборе метаданных.
fn parse_tree(xml: &str) -> Result<Element> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    let mut stack: Vec<Element> = vec![Element::default()];
    let mut text = String::new();
    loop {
        let event = reader.read_event()?;
        let top = stack.last_mut().expect("в стеке всегда есть корень");
        match &event {
            Event::Start(e) => stack.push(start_element(e)),
            Event::Empty(e) => top.children.push(Node::Element(start_element(e))),
            Event::Text(t) => push_text(top, &t.xml10_content()),
            Event::CData(t) => push_text(top, t),
            Event::GeneralRef(r) => {
                text.clear();
                push_ref(&mut text, r);
                push_text(top, &text);
            }
            Event::End(e) => {
                let name = local(e.name().as_ref());
                if let Some(pos) = stack
                    .iter()
                    .rposition(|el| el.name == name)
                    .filter(|&p| p > 0)
                {
                    while stack.len() > pos {
                        let done = stack.pop().expect("pos < len");
                        stack
                            .last_mut()
                            .expect("корень не снимается")
                            .children
                            .push(Node::Element(done));
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    while stack.len() > 1 {
        let done = stack.pop().expect("len > 1");
        stack
            .last_mut()
            .expect("корень")
            .children
            .push(Node::Element(done));
    }
    let root = stack.pop().expect("корень");
    root.elements()
        .find(|e| e.name == "FictionBook")
        .map(|_| ())
        .ok_or_else(|| Error::InvalidBook("no FictionBook element".into()))?;
    Ok(root
        .children
        .into_iter()
        .find_map(|n| match n {
            Node::Element(e) if e.name == "FictionBook" => Some(e),
            _ => None,
        })
        .expect("проверено выше"))
}

// --- Разметка ---

/// Что разрешено внутри элемента (как словари STYLE, SECTION… в fb2.js).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ctx {
    /// Строчные элементы.
    Inline,
    Section,
    /// Заголовок раздела: абзацы — h1.
    Title,
    Poem,
    Stanza,
    Table,
    Row,
}

enum Rule {
    Element {
        tag: &'static str,
        inner: Ctx,
        attrs: &'static [&'static str],
    },
    Image,
    Anchor,
    Stanza,
    /// Пустая строка.
    Break,
}

const CELL_ATTRS: &[&str] = &["colspan", "rowspan", "align", "valign"];

fn rule(ctx: Ctx, name: &str) -> Option<Rule> {
    use Ctx::{Inline, Poem, Row, Section, Table, Title};
    let el = |tag, inner| Rule::Element {
        tag,
        inner,
        attrs: &[],
    };
    Some(match (ctx, name) {
        (Inline | Title | Section | Poem | Ctx::Stanza, "image") => Rule::Image,
        (Inline, "strong") => el("strong", Inline),
        (Inline, "emphasis") => el("em", Inline),
        (Inline, "style") => el("span", Inline),
        (Inline, "a") => Rule::Anchor,
        (Inline, "strikethrough") => el("s", Inline),
        (Inline, "sub") => el("sub", Inline),
        (Inline, "sup") => el("sup", Inline),
        (Inline, "code") => el("code", Inline),
        (Title, "p") => el("h1", Inline),
        (Title | Section | Ctx::Stanza, "empty-line") => Rule::Break,
        (Section, "title") => el("header", Title),
        (Section | Poem, "epigraph") => el("blockquote", Section),
        (Section, "annotation" | "cite") => el("blockquote", Section),
        (Section, "section") => el("section", Section),
        (Section, "p" | "text-author") | (Poem, "text-author" | "date") => el("p", Inline),
        (Section, "poem") => el("blockquote", Poem),
        (Section | Poem | Ctx::Stanza, "subtitle") => el("h2", Inline),
        (Section, "table") => el("table", Table),
        (Poem, "title") => el("header", Title),
        (Poem, "stanza") => Rule::Stanza,
        (Ctx::Stanza, "title") => el("header", Inline),
        (Table, "tr") => Rule::Element {
            tag: "tr",
            inner: Row,
            attrs: &["align"],
        },
        (Row, "th") => Rule::Element {
            tag: "th",
            inner: Inline,
            attrs: CELL_ATTRS,
        },
        (Row, "td") => Rule::Element {
            tag: "td",
            inner: Inline,
            attrs: CELL_ATTRS,
        },
        _ => return None,
    })
}

fn escape_text(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            // Управляющие символы недопустимы в XML (в старых FB2 встречаются).
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
}

fn escape_attr(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
}

/// Пишет XHTML одного раздела книги.
struct Writer<'a> {
    out: String,
    /// Адрес картинок: `<база>/~b/<id>`.
    binary_base: &'a str,
    /// id элементов раздела (для ссылок на сноски).
    ids: Vec<String>,
    /// Счётчик data-foliate-id для заголовков вложенных разделов.
    anchors: usize,
    /// Пункты оглавления вложенных разделов, по уровням.
    toc: Vec<Vec<TocEntry>>,
    section_index: usize,
}

impl Writer<'_> {
    fn open(&mut self, tag: &str, class: &str, el: &Element, attrs: &[&str]) {
        self.out.push('<');
        self.out.push_str(tag);
        if !class.is_empty() {
            self.out.push_str(r#" class=""#);
            escape_attr(&mut self.out, class);
            self.out.push('"');
        }
        if let Some(id) = el.attr("id").filter(|id| !id.is_empty()) {
            self.out.push_str(r#" id=""#);
            escape_attr(&mut self.out, id);
            self.out.push('"');
            self.ids.push(id.to_string());
        }
        for name in attrs {
            if let Some(value) = el.attr(name) {
                self.out.push(' ');
                self.out.push_str(name);
                self.out.push_str(r#"=""#);
                escape_attr(&mut self.out, value);
                self.out.push('"');
            }
        }
        self.out.push('>');
    }

    fn close(&mut self, tag: &str) {
        self.out.push_str("</");
        self.out.push_str(tag);
        self.out.push('>');
    }

    fn children(&mut self, el: &Element, ctx: Ctx) {
        for node in &el.children {
            match node {
                Node::Text(t) => escape_text(&mut self.out, t),
                Node::Element(child) => self.element(child, ctx),
            }
        }
    }

    fn element(&mut self, el: &Element, ctx: Ctx) {
        let Some(rule) = rule(ctx, &el.name) else {
            // Неизвестный элемент: текст не теряем.
            self.children(el, Ctx::Inline);
            return;
        };
        match rule {
            Rule::Element { tag, inner, attrs } => {
                if el.name == "section" {
                    return self.nested_section(el);
                }
                self.open(tag, &el.name, el, attrs);
                self.children(el, inner);
                self.close(tag);
            }
            Rule::Break => self.out.push_str("<br/>"),
            Rule::Image => self.image(el),
            Rule::Anchor => {
                let href = el.attr("href").unwrap_or("");
                self.out.push_str(r#"<a class="a" href=""#);
                escape_attr(&mut self.out, href);
                self.out.push('"');
                if el.attr("type") == Some("note") {
                    self.out.push_str(r#" epub:type="noteref""#);
                }
                if let Some(id) = el.attr("id").filter(|id| !id.is_empty()) {
                    self.out.push_str(r#" id=""#);
                    escape_attr(&mut self.out, id);
                    self.out.push('"');
                    self.ids.push(id.to_string());
                }
                self.out.push('>');
                self.children(el, Ctx::Inline);
                self.close("a");
            }
            Rule::Stanza => {
                self.open("p", "stanza", el, &[]);
                for node in &el.children {
                    match node {
                        Node::Element(v) if v.name == "v" => {
                            self.children(v, Ctx::Inline);
                            self.out.push_str("<br/>");
                        }
                        Node::Element(other) => self.element(other, Ctx::Stanza),
                        Node::Text(_) => {}
                    }
                }
                self.close("p");
            }
        }
    }

    /// Раздел целиком: вложенные разделы — внутри, с якорями для оглавления.
    fn whole_section(&mut self, el: &Element) {
        self.open("section", "section", el, &[]);
        self.children(el, Ctx::Section);
        self.close("section");
    }

    /// Вложенный раздел: заголовок получает data-foliate-id и попадает в оглавление.
    fn nested_section(&mut self, el: &Element) {
        self.open("section", "section", el, &[]);
        let label = section_label(el);
        let anchor = label.as_ref().map(|_| {
            self.anchors += 1;
            self.anchors - 1
        });
        self.toc.push(Vec::new());
        for node in &el.children {
            match node {
                Node::Element(title) if title.name == "title" && anchor.is_some() => {
                    self.out
                        .push_str(r#"<header class="title" data-foliate-id=""#);
                    self.out.push_str(&anchor.unwrap_or_default().to_string());
                    self.out.push_str(r#"">"#);
                    self.children(title, Ctx::Title);
                    self.out.push_str("</header>");
                }
                Node::Element(child) => self.element(child, Ctx::Section),
                Node::Text(t) => escape_text(&mut self.out, t),
            }
        }
        let subitems = self.toc.pop().unwrap_or_default();
        self.close("section");
        let entry = match (label, anchor) {
            (Some(label), Some(anchor)) => Some(TocEntry {
                label,
                href: format!("{}#{anchor}", self.section_index),
                subitems,
            }),
            // Раздел без заголовка: его подразделы — на уровень выше.
            _ => {
                if let Some(level) = self.toc.last_mut() {
                    level.extend(subitems);
                }
                None
            }
        };
        if let (Some(entry), Some(level)) = (entry, self.toc.last_mut()) {
            level.push(entry);
        }
    }

    fn image(&mut self, el: &Element) {
        let href = el.attr("href").unwrap_or("");
        let src = match href.strip_prefix('#') {
            Some(id) => format!("{}/~b/{}", self.binary_base, encode_segment(id)),
            None if href.is_empty() => String::new(),
            None => href.to_string(),
        };
        self.out.push_str("<img");
        for (name, value) in [
            ("src", Some(src.as_str())),
            ("alt", el.attr("alt")),
            ("title", el.attr("title")),
        ] {
            if let Some(value) = value {
                self.out.push(' ');
                self.out.push_str(name);
                self.out.push_str(r#"=""#);
                escape_attr(&mut self.out, value);
                self.out.push('"');
            }
        }
        self.out.push_str("/>");
    }
}

/// Текст заголовка раздела для оглавления.
fn section_label(el: &Element) -> Option<String> {
    let title = el.child("title")?;
    let mut text = String::new();
    title.text(&mut text);
    crate::text::non_empty(&text)
}

/// Сегмент пути URL: всё, кроме букв, цифр и «-._~», — %XX.
fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Цепочка блоков (абзацев, стихов, картинок…) делится на части: перед подзаголовком, если
/// набралось столько текста, и где придётся, если набралось SPLIT_TEXT.
fn split_run<'a, 'b>(blocks: &'b [&'a Element]) -> Vec<&'b [&'a Element]> {
    let mut groups = Vec::new();
    let mut first = 0;
    let mut size = 0;
    for (i, el) in blocks.iter().enumerate() {
        if i > first && (size >= SPLIT_TEXT || (size >= MIN_RUN_TEXT && el.name == "subtitle")) {
            groups.push(&blocks[first..i]);
            first = i;
            size = 0;
        }
        size += el.text_len();
    }
    if first < blocks.len() {
        groups.push(&blocks[first..]);
    }
    groups
}

fn title_text(el: &Element) -> Option<String> {
    let mut s = String::new();
    el.text(&mut s);
    crate::text::non_empty(&s)
}

/// Собирает разделы читалки по порядку книги.
struct Converter<'a> {
    base: &'a str,
    language: Option<String>,
    sections: Vec<String>,
    infos: Vec<SectionInfo>,
    ids: HashMap<String, usize>,
}

impl<'a> Converter<'a> {
    /// Пишет раздел читалки; возвращает пункты оглавления вложенных в него разделов.
    fn piece(
        &mut self,
        body_class: &str,
        linear: bool,
        write: impl FnOnce(&mut Writer),
    ) -> Vec<TocEntry> {
        let index = self.sections.len();
        let mut w = Writer {
            out: String::new(),
            binary_base: self.base,
            ids: Vec::new(),
            anchors: 0,
            toc: vec![Vec::new()],
            section_index: index,
        };
        write(&mut w);
        for id in w.ids.drain(..) {
            self.ids.entry(id).or_insert(index);
        }
        let nested = w.toc.pop().unwrap_or_default();
        let mut html = String::with_capacity(w.out.len() + STYLE.len() + 300);
        document(&mut html, self.language.as_deref(), body_class, &w.out);
        self.infos.push(SectionInfo {
            size: html.len(),
            linear,
        });
        self.sections.push(html);
        nested
    }

    /// Содержимое body или большого раздела после его начала: разделы и цепочки блоков между ними.
    fn content(&mut self, children: &[&'a Element]) -> Vec<TocEntry> {
        let mut toc = Vec::new();
        let mut run: Vec<&'a Element> = Vec::new();
        for &el in children {
            if el.name == "section" {
                self.loose_run(&mut run, &mut toc);
                toc.extend(self.section(el));
            } else {
                run.push(el);
            }
        }
        self.loose_run(&mut run, &mut toc);
        toc
    }

    /// Блоки вне разделов; заголовок книги в начале body попадает в оглавление.
    fn loose_run(&mut self, run: &mut Vec<&'a Element>, toc: &mut Vec<TocEntry>) {
        if run.is_empty() {
            return;
        }
        let index = self.sections.len();
        let label = run
            .first()
            .filter(|el| el.name == "title")
            .and_then(|el| title_text(el));
        self.run(None, run);
        run.clear();
        if let Some(label) = label {
            toc.push(TocEntry {
                label,
                href: index.to_string(),
                subitems: Vec::new(),
            });
        }
    }

    /// Раздел: целиком, если небольшой (подразделы — внутри, с якорями для оглавления), иначе
    /// начало до первого подраздела (по частям, если длинное) и дальше подразделы отдельно.
    fn section(&mut self, el: &'a Element) -> Vec<TocEntry> {
        let index = self.sections.len();
        let subitems = if el.text_len() <= SPLIT_TEXT {
            self.piece("", true, |w| w.whole_section(el))
        } else {
            let children: Vec<&'a Element> = el.elements().collect();
            let first_sub = children
                .iter()
                .position(|c| c.name == "section")
                .unwrap_or(children.len());
            self.run(Some(el), &children[..first_sub]);
            self.content(&children[first_sub..])
        };
        match section_label(el) {
            Some(label) => vec![TocEntry {
                label,
                href: index.to_string(),
                subitems,
            }],
            None => subitems,
        }
    }

    /// Цепочка блоков одним или несколькими разделами читалки. Первый открывает `section`
    /// (с его id), продолжения помечены классом cont.
    fn run(&mut self, section: Option<&'a Element>, blocks: &[&'a Element]) {
        if blocks.is_empty() {
            // Ссылка на раздел без своего текста ведёт к его первому подразделу.
            if let Some(id) = section
                .and_then(|s| s.attr("id"))
                .filter(|id| !id.is_empty())
            {
                self.ids
                    .entry(id.to_string())
                    .or_insert(self.sections.len());
            }
            return;
        }
        for (k, group) in split_run(blocks).into_iter().enumerate() {
            self.piece("", true, |w| {
                match section {
                    Some(s) if k == 0 => w.open("section", "section", s, &[]),
                    _ if k == 0 => w.out.push_str(r#"<section class="section">"#),
                    _ => w.out.push_str(r#"<section class="section cont">"#),
                }
                for el in group {
                    w.element(el, Ctx::Section);
                }
                w.close("section");
            });
        }
    }

    /// Body примечаний: вне основного текста, в оглавлении — одним пунктом.
    fn notes(&mut self, body: &'a Element) -> Option<TocEntry> {
        let index = self.sections.len();
        let blocks: Vec<&'a Element> = body.elements().collect();
        for group in split_run(&blocks) {
            self.piece("notesBodyType", false, |w| {
                for el in group {
                    if el.name == "title" {
                        w.open("section", "title", el, &[]);
                        w.children(el, Ctx::Title);
                        w.close("section");
                    } else {
                        w.element(el, Ctx::Section);
                    }
                }
            });
        }
        let label = body.child("title").and_then(title_text)?;
        (index < self.sections.len()).then(|| TocEntry {
            label,
            href: index.to_string(),
            subitems: Vec::new(),
        })
    }
}

fn document(out: &mut String, language: Option<&str>, body_class: &str, content: &str) {
    out.push_str(
        r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops""#,
    );
    if let Some(lang) = language {
        out.push_str(r#" lang=""#);
        escape_attr(out, lang);
        out.push_str(r#"" xml:lang=""#);
        escape_attr(out, lang);
        out.push('"');
    }
    out.push_str("><head><meta charset=\"utf-8\"/><style>");
    out.push_str(STYLE);
    out.push_str("</style></head><body");
    if !body_class.is_empty() {
        out.push_str(r#" class=""#);
        out.push_str(body_class);
        out.push('"');
    }
    out.push('>');
    out.push_str(content);
    out.push_str("</body></html>");
}

/// Книга FB2 (байты файла) → разделы XHTML, оглавление и картинки.
/// `base` — адрес книги по протоколу book:// (картинки — `<base>/~b/<id>`).
pub fn convert(bytes: &[u8], base: &str) -> Result<Fb2Book> {
    let xml = decode(bytes);
    let root = parse_tree(&xml)?;
    drop(xml);

    let language = root
        .child("description")
        .and_then(|d| d.child("title-info"))
        .and_then(|t| t.child("lang"))
        .and_then(title_text);
    let bodies: Vec<&Element> = root.elements().filter(|e| e.name == "body").collect();
    let Some(main) = bodies.first() else {
        return Err(Error::InvalidBook("no body in FB2".into()));
    };

    let mut c = Converter {
        base,
        language,
        sections: Vec::new(),
        infos: Vec::new(),
        ids: HashMap::new(),
    };
    let children: Vec<&Element> = main.elements().collect();
    let mut toc = c.content(&children);
    for notes in bodies.iter().skip(1) {
        toc.extend(c.notes(notes));
    }
    if c.sections.is_empty() {
        return Err(Error::InvalidBook("empty FB2 body".into()));
    }

    let binaries = root
        .elements()
        .filter(|e| e.name == "binary")
        .filter_map(|e| {
            let id = e.attr("id")?.to_string();
            let mut data = String::new();
            e.text(&mut data);
            let compact: Vec<u8> = data.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
            let data = base64::engine::general_purpose::STANDARD
                .decode(&compact)
                .ok()?;
            let content_type = e.attr("content-type").unwrap_or("image/jpeg").to_string();
            Some((id, Binary { content_type, data }))
        })
        .collect();

    Ok(Fb2Book {
        manifest: Manifest {
            version: VERSION,
            language: c.language,
            sections: c.infos,
            toc,
            ids: c.ids,
        },
        sections: c.sections,
        binaries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(body: &str) -> Fb2Book {
        let xml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
<description><title-info><lang>ru</lang></title-info></description>{body}
<binary id="pic.jpg" content-type="image/jpeg">AAEC</binary></FictionBook>"#
        );
        convert(xml.as_bytes(), "http://book.localhost/L/1/FB2").unwrap()
    }

    #[test]
    fn converts_sections_notes_and_images() {
        let b = book(
            r##"<body><title><p>Книга</p></title>
<section id="s1"><title><p>Глава 1</p></title><p>Текст &amp; <emphasis>курсив</emphasis><a l:href="#n1" type="note">1</a></p>
<image l:href="#pic.jpg"/><poem><stanza><v>Строка <strong>раз</strong></v><v>два</v></stanza></poem></section>
<section><title><p>Глава 2</p></title><section><title><p>Часть А</p></title><p>а</p></section></section></body>
<body name="notes"><title><p>Примечания</p></title><section id="n1"><title><p>1</p></title><p>Сноска</p></section></body>"##,
        );
        assert_eq!(b.sections.len(), 4, "заголовок, две главы, примечания");
        let ch1 = &b.sections[1];
        assert!(ch1.contains(r#"lang="ru""#));
        assert!(
            ch1.contains(r#"<section class="section" id="s1">"#),
            "{ch1}"
        );
        assert!(ch1.contains("<h1 class=\"p\">Глава 1</h1>"), "{ch1}");
        assert!(
            ch1.contains("Текст &amp; <em class=\"emphasis\">курсив</em>"),
            "{ch1}"
        );
        assert!(
            ch1.contains(r##"<a class="a" href="#n1" epub:type="noteref">1</a>"##),
            "{ch1}"
        );
        assert!(
            ch1.contains(r#"<img src="http://book.localhost/L/1/FB2/~b/pic.jpg"/>"#),
            "{ch1}"
        );
        assert!(
            ch1.contains("Строка <strong class=\"strong\">раз</strong><br/>два<br/>"),
            "{ch1}"
        );
        assert!(b.sections[3].contains(r#"<body class="notesBodyType">"#));
        assert_eq!(b.manifest.ids.get("n1"), Some(&3));
        assert_eq!(b.manifest.ids.get("s1"), Some(&1));
        assert!(!b.manifest.sections[3].linear);
        assert_eq!(b.binaries["pic.jpg"].data, vec![0, 1, 2]);

        let labels: Vec<&str> = b.manifest.toc.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels, ["Книга", "Глава 1", "Глава 2", "Примечания"]);
        let ch2 = &b.manifest.toc[2];
        assert_eq!(ch2.href, "2");
        assert_eq!(ch2.subitems[0].label, "Часть А");
        assert_eq!(ch2.subitems[0].href, "2#0");
        assert!(b.sections[2].contains(r#"<header class="title" data-foliate-id="0">"#));
        // Каждый раздел — правильный XML.
        for s in &b.sections {
            let mut r = Reader::from_str(s);
            loop {
                match r.read_event() {
                    Ok(Event::Eof) => break,
                    Ok(_) => {}
                    Err(e) => panic!("{e}: {s}"),
                }
            }
        }
    }

    #[test]
    fn splits_large_sections_by_subsections() {
        let para = format!("<p>{}</p>", "слово ".repeat(2000));
        let chapters: String = (1..=12)
            .map(|i| format!("<section><title><p>Глава {i}</p></title>{para}{para}{para}{para}{para}</section>"))
            .collect();
        let b = book(&format!(
            "<body><section><title><p>Часть 1</p></title><epigraph><p>Эпиграф</p></epigraph>{chapters}</section></body>"
        ));
        assert_eq!(b.sections.len(), 13, "начало части и 12 глав");
        assert!(b.sections[0].contains("Эпиграф") && !b.sections[0].contains("Глава 1"));
        assert!(b.sections[1].contains("Глава 1") && !b.sections[1].contains("Глава 2"));
        let part = &b.manifest.toc[0];
        assert_eq!(part.label, "Часть 1");
        assert_eq!(part.subitems.len(), 12);
        assert_eq!(part.subitems[11].href, "12");
    }

    #[test]
    fn splits_long_runs_before_subtitles() {
        let para = format!("<p>{}</p>", "слово ".repeat(1000)); // 11 000 байт текста
        let mut blocks = String::new();
        for i in 0..30 {
            if i % 5 == 0 {
                blocks.push_str(&format!("<subtitle>Глава {i}</subtitle>"));
            }
            blocks.push_str(&para);
            if i == 17 {
                blocks.push_str(r#"<p id="mark">Метка</p>"#);
            }
        }
        let b = book(&format!(
            r#"<body><section id="all"><title><p>Вся книга</p></title>{blocks}</section></body>"#
        ));
        // 330 000 байт текста: части режутся перед подзаголовками, набрав не меньше 40 000.
        assert_eq!(b.sections.len(), 6, "{:?}", b.manifest.sections);
        assert!(b.sections[0].contains(r#"<section class="section" id="all">"#));
        assert!(b.sections[0].contains("Вся книга"));
        for (i, s) in b.sections.iter().enumerate().skip(1) {
            assert!(
                s.contains(r#"<section class="section cont"><h2 class="subtitle">Глава"#),
                "{i}"
            );
        }
        assert_eq!(b.manifest.ids.get("all"), Some(&0));
        assert_eq!(b.manifest.ids.get("mark"), Some(&3));
        assert_eq!(b.manifest.toc.len(), 1);
        assert_eq!(b.manifest.toc[0].href, "0");
    }

    #[test]
    fn keeps_order_around_subsections() {
        let para = format!("<p>{}</p>", "слово ".repeat(2000));
        let chapter = |i: usize| {
            format!(
                "<section><title><p>Глава {i}</p></title>{para}{para}{para}{para}{para}</section>"
            )
        };
        let b = book(&format!(
            "<body><section><title><p>Часть</p></title>{}<p>Между главами</p>{}<p>Конец части</p></section></body>",
            chapter(1),
            chapter(2)
        ));
        let order: Vec<usize> = [
            "Часть",
            "Глава 1",
            "Между главами",
            "Глава 2",
            "Конец части",
        ]
        .iter()
        .map(|t| b.sections.iter().position(|s| s.contains(t)).unwrap())
        .collect();
        assert_eq!(order, [0, 1, 2, 3, 4]);
        let part = &b.manifest.toc[0];
        assert_eq!(part.label, "Часть");
        let labels: Vec<&str> = part.subitems.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels, ["Глава 1", "Глава 2"]);
    }

    #[test]
    fn keeps_loose_paragraphs_and_survives_broken_markup() {
        let b = book("<body><p>Без разделов</p><p>Второй <emphasis>абзац</p></body>");
        assert_eq!(b.sections.len(), 1);
        assert!(b.sections[0].contains("Без разделов"));
        assert!(b.sections[0].contains("абзац"));
    }
}

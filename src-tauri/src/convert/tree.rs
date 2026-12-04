//! Дерево XHTML (и XML) для конвертации: разбор, прощающий ошибки разметки, и запись.
//!
//! Имена элементов — локальные, в нижнем регистре; атрибуты пространств имён — с приставками
//! `epub:`, `xml:` и `xlink:` (по адресу пространства, а не по приставке в файле), прочие
//! атрибуты с приставками и объявления xmlns отбрасываются.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::text::decode_entity;

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const OPS_NS: &str = "http://www.idpf.org/2007/ops";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

/// Блоки, перед которыми HTML закрывает незакрытый `<p>` (неряшливая разметка не вкладывает
/// абзацы друг в друга до бесконечности).
const CLOSES_P: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "ul",
];

/// Глубже этого элементы не вкладываются (их содержимое остаётся): обход дерева рекурсивный.
const MAX_DEPTH: usize = 256;

/// Пустые элементы HTML: содержимого у них не бывает, даже если разметка их не закрыла.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            ..Self::default()
        }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn set_attr(&mut self, name: &str, value: &str) {
        match self.attrs.iter_mut().find(|(k, _)| k == name) {
            Some((_, v)) => *v = value.to_string(),
            None => self.attrs.push((name.to_string(), value.to_string())),
        }
    }

    pub fn remove_attr(&mut self, name: &str) -> Option<String> {
        let pos = self.attrs.iter().position(|(k, _)| k == name)?;
        Some(self.attrs.remove(pos).1)
    }

    /// Слово в списке через пробелы (`class`, `epub:type`), без учёта регистра.
    pub fn has_word(&self, attr: &str, word: &str) -> bool {
        self.attr(attr).is_some_and(|v| {
            v.split_ascii_whitespace()
                .any(|w| w.eq_ignore_ascii_case(word))
        })
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.has_word("class", class)
    }

    pub fn push(&mut self, node: Node) {
        self.children.push(node);
    }

    pub fn push_text(&mut self, text: &str) {
        if let Some(Node::Text(last)) = self.children.last_mut() {
            last.push_str(text);
        } else {
            self.children.push(Node::Text(text.to_string()));
        }
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    pub fn elements_mut(&mut self) -> impl Iterator<Item = &mut Element> {
        self.children.iter_mut().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    /// Первый элемент с таким именем в поддереве (сам элемент — тоже), в порядке документа.
    pub fn find(&self, name: &str) -> Option<&Element> {
        if self.name == name {
            return Some(self);
        }
        self.elements().find_map(|e| e.find(name))
    }

    /// Весь текст поддерева подряд.
    pub fn text(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        for node in &self.children {
            match node {
                Node::Text(t) => out.push_str(t),
                Node::Element(e) => e.collect_text(out),
            }
        }
    }

    /// Первый элемент с таким именем (сам элемент — тоже), вынутый из дерева.
    pub fn take(self, name: &str) -> Option<Element> {
        if self.name == name {
            return Some(self);
        }
        self.children.into_iter().find_map(|n| match n {
            Node::Element(e) => e.take(name),
            Node::Text(_) => None,
        })
    }

    /// Обход поддерева в порядке документа (сам элемент — первым).
    pub fn walk<'a, F: FnMut(&'a Element)>(&'a self, f: &mut F) {
        f(self);
        for e in self.elements() {
            e.walk(f);
        }
    }

    pub fn walk_mut<F: FnMut(&mut Element)>(&mut self, f: &mut F) {
        f(self);
        for e in self.elements_mut() {
            e.walk_mut(f);
        }
    }
}

/// Обходит потомков (элемент, затем его потомков); `keep` может изменить элемент или вернуть
/// false — тогда элемент удаляется вместе с поддеревом.
pub fn retain<F: FnMut(&mut Element) -> bool>(el: &mut Element, keep: &mut F) {
    el.children.retain_mut(|node| match node {
        Node::Element(child) => {
            if !keep(child) {
                return false;
            }
            retain(child, &mut *keep);
            true
        }
        Node::Text(_) => true,
    });
}

/// Заменяет потомков, для которых `unwrap` вернул true, их содержимым.
pub fn unwrap<F: FnMut(&Element) -> bool>(el: &mut Element, unwrap_if: &mut F) {
    let children = std::mem::take(&mut el.children);
    for node in children {
        match node {
            Node::Element(mut child) => {
                unwrap(&mut child, &mut *unwrap_if);
                if unwrap_if(&child) {
                    el.children.extend(child.children);
                } else {
                    el.children.push(Node::Element(child));
                }
            }
            text => el.children.push(text),
        }
    }
}

/// Объявления пространств имён одного элемента: (приставка, адрес); "" — по умолчанию.
type Scope = Vec<(String, String)>;

fn lookup<'a>(scopes: &'a [Scope], own: &'a Scope, prefix: &str) -> Option<&'a str> {
    if prefix == "xml" {
        return Some(XML_NS);
    }
    own.iter()
        .chain(scopes.iter().rev().flatten())
        .find(|(p, _)| p == prefix)
        .map(|(_, uri)| uri.as_str())
}

fn local_lower(name: &str) -> String {
    let local = name.rsplit_once(':').map_or(name, |(_, l)| l);
    local.to_ascii_lowercase()
}

/// Элемент из открывающего тега и объявления пространств имён в нём.
fn start(e: &BytesStart<'_>, scopes: &[Scope]) -> (Element, Scope) {
    let mut own: Scope = Vec::new();
    let mut raw: Vec<(String, String)> = Vec::new();
    for attr in e.attributes().with_checks(false).flatten() {
        let key: &str = attr.key.as_ref();
        let key = key.to_string();
        let Ok(value) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) else {
            continue;
        };
        let value = value.into_owned();
        if key == "xmlns" {
            own.push((String::new(), value));
        } else if let Some(prefix) = key.strip_prefix("xmlns:") {
            own.push((prefix.to_string(), value));
        } else {
            raw.push((key, value));
        }
    }
    let mut attrs = Vec::with_capacity(raw.len());
    for (key, value) in raw {
        let name = match key.split_once(':') {
            None => key,
            Some((prefix, local)) => match lookup(scopes, &own, prefix) {
                Some(XML_NS) => format!("xml:{local}"),
                Some(OPS_NS) => format!("epub:{local}"),
                Some(XLINK_NS) => format!("xlink:{local}"),
                _ => continue,
            },
        };
        if !attrs.iter().any(|(k, _): &(String, String)| *k == name) {
            attrs.push((name, value));
        }
    }
    let element = Element {
        name: local_lower(e.name().as_ref()),
        attrs,
        children: Vec::new(),
    };
    (element, own)
}

/// Разбор XML (или правильного XHTML) в дерево: корень — безымянный элемент с узлами верхнего
/// уровня. Незакрытые элементы закрываются, лишние закрывающие теги пропускаются, пустые элементы
/// HTML (`<br>`) не получают содержимого, ссылки на сущности HTML (`&nbsp;`, `&mdash;`)
/// раскрываются. На ошибке синтаксиса разбор останавливается: прочитанное остаётся.
pub fn parse(text: &str) -> Element {
    parse_with(text, false).0
}

/// Документ XHTML: правильный разбирается как XML (в нём `<p>` может содержать что угодно —
/// так пишет разметка FB2), с ошибками (незакрытые абзацы) — ещё и по правилам HTML: блок
/// закрывает незакрытый `<p>`, а `<li>` — `<li>`.
pub fn parse_html(text: &str) -> Element {
    match parse_with(text, false) {
        (root, true) => root,
        _ => parse_with(text, true).0,
    }
}

/// Дерево и признак правильной разметки (все теги закрыты по порядку).
fn parse_with(text: &str, html: bool) -> (Element, bool) {
    let mut reader = Reader::from_str(text);
    let config = reader.config_mut();
    config.check_end_names = false;
    config.allow_unmatched_ends = true;
    config.allow_dangling_amp = true;
    let mut stack: Vec<Element> = vec![Element::default()];
    let mut scopes: Vec<Scope> = vec![Vec::new()];
    let mut clean = true;
    loop {
        let Ok(event) = reader.read_event() else {
            clean = false;
            break;
        };
        let top = stack.last_mut().expect("в стеке всегда есть корень");
        match &event {
            Event::Start(e) => {
                let (el, own) = start(e, &scopes);
                if html && implied_end(&top.name, &el.name) {
                    close(&mut stack, &mut scopes);
                }
                let top = stack.last_mut().expect("корень");
                if VOID.contains(&el.name.as_str()) {
                    top.push(Node::Element(el));
                } else if stack.len() >= MAX_DEPTH {
                    clean = false;
                } else {
                    stack.push(el);
                    scopes.push(own);
                }
            }
            Event::Empty(e) => {
                let (el, _) = start(e, &scopes);
                if html && implied_end(&top.name, &el.name) {
                    close(&mut stack, &mut scopes);
                }
                let top = stack.last_mut().expect("корень");
                top.push(Node::Element(el));
            }
            Event::Text(t) => top.push_text(&t.xml10_content()),
            Event::CData(t) => top.push_text(t),
            Event::GeneralRef(r) => {
                let c = r
                    .resolve_char_ref()
                    .ok()
                    .flatten()
                    .or_else(|| decode_entity(r));
                match c {
                    Some(c) => top.push_text(c.encode_utf8(&mut [0; 4])),
                    None => top.push_text(&format!("&{};", &**r)),
                }
            }
            Event::End(e) => {
                let name = local_lower(e.name().as_ref());
                match stack
                    .iter()
                    .rposition(|el| el.name == name)
                    .filter(|&p| p > 0)
                {
                    Some(pos) => {
                        clean &= pos + 1 == stack.len();
                        while stack.len() > pos {
                            close(&mut stack, &mut scopes);
                        }
                    }
                    None => clean &= VOID.contains(&name.as_str()),
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    clean &= stack.len() == 1;
    while stack.len() > 1 {
        close(&mut stack, &mut scopes);
    }
    (stack.pop().expect("корень"), clean)
}

/// Новый элемент `next` закрывает открытый `open` (правила HTML для абзацев и пунктов).
fn implied_end(open: &str, next: &str) -> bool {
    (open == "p" && CLOSES_P.contains(&next)) || (open == "li" && next == "li")
}

fn close(stack: &mut Vec<Element>, scopes: &mut Vec<Scope>) {
    let done = stack.pop().expect("не корень");
    scopes.pop();
    stack
        .last_mut()
        .expect("корень не снимается")
        .push(Node::Element(done));
}

pub fn escape_text(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            // Управляющие символы недопустимы в XML.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
}

pub fn escape_attr(out: &mut String, s: &str) {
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

/// Открывающий тег; `empty` — сразу закрытый (`<br/>`).
pub fn open_tag(out: &mut String, el: &Element, empty: bool) {
    out.push('<');
    out.push_str(&el.name);
    for (k, v) in &el.attrs {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        escape_attr(out, v);
        out.push('"');
    }
    out.push_str(if empty { "/>" } else { ">" });
}

pub fn close_tag(out: &mut String, el: &Element) {
    out.push_str("</");
    out.push_str(&el.name);
    out.push('>');
}

/// XHTML: пустые элементы HTML — `<br/>`, остальные всегда с закрывающим тегом
/// (`<p/>` в HTML не закрывает элемент).
pub fn write_xhtml(out: &mut String, el: &Element) {
    let void = el.children.is_empty() && VOID.contains(&el.name.as_str());
    open_tag(out, el, void);
    if void {
        return;
    }
    for node in &el.children {
        match node {
            Node::Text(t) => escape_text(out, t),
            Node::Element(e) => write_xhtml(out, e),
        }
    }
    close_tag(out, el);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(html: &str) -> Element {
        parse(html).find("body").cloned().unwrap()
    }

    #[test]
    fn forgives_broken_markup() {
        let b = body(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><P>Один<br>два &nbsp;&mdash; три<p>Второй</b></body></html>"#,
        );
        let mut out = String::new();
        write_xhtml(&mut out, &b);
        assert_eq!(
            out,
            "<body><p>Один<br/>два \u{a0}— три<p>Второй</p></p></body>"
        );
    }

    #[test]
    fn closes_paragraphs_like_html() {
        // Правильный XHTML — как XML: блоки внутри абзаца остаются в нём.
        let root = parse_html(r#"<body><p class="stanza"><header>З</header>a<br/>b</p></body>"#);
        let mut out = String::new();
        write_xhtml(&mut out, root.find("body").unwrap());
        assert_eq!(
            out,
            r#"<body><p class="stanza"><header>З</header>a<br/>b</p></body>"#
        );
        let root = parse_html("<body><p>a<p>b<div>c</div><ul><li>1<li>2</ul></p></body>");
        let mut out = String::new();
        write_xhtml(&mut out, root.find("body").unwrap());
        assert_eq!(
            out,
            "<body><p>a</p><p>b</p><div>c</div><ul><li>1</li><li>2</li></ul></body>"
        );
    }

    #[test]
    fn maps_namespaced_attributes_by_uri() {
        let root = parse(
            r##"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:ops="http://www.idpf.org/2007/ops" xmlns:x="http://www.w3.org/1999/xlink" xmlns:m="urn:other"><body xml:lang="ru"><a ops:type="noteref" href="#n1" m:foo="1">1</a><svg:image x:href="a.png" xmlns:svg="http://www.w3.org/2000/svg"/></body></html>"##,
        );
        let b = root.find("body").unwrap();
        assert_eq!(b.attr("xml:lang"), Some("ru"));
        let a = b.find("a").unwrap();
        assert_eq!(
            a.attrs,
            vec![
                ("epub:type".into(), "noteref".into()),
                ("href".into(), "#n1".into())
            ]
        );
        assert!(a.has_word("epub:type", "NoteRef"));
        assert_eq!(b.find("image").unwrap().attr("xlink:href"), Some("a.png"));
    }

    #[test]
    fn retains_and_unwraps() {
        let mut b = body("<body><p>a<script>x</script><span>b<i>c</i></span></p></body>");
        retain(&mut b, &mut |el| el.name != "script");
        unwrap(&mut b, &mut |el| el.name == "span");
        let mut out = String::new();
        write_xhtml(&mut out, &b);
        assert_eq!(out, "<body><p>ab<i>c</i></p></body>");
        assert_eq!(b.text(), "abc");
    }
}

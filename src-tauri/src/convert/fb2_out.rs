//! Выход FB2. Разделы FB2 строятся по оглавлению книги (без оглавления — по заголовкам): пункт
//! оглавления открывает раздел, заголовок раздела — заголовок из текста (или подпись пункта).
//! Сноски уходят в body примечаний, картинки — в binary. Метаданные и обложку пишет
//! formats::embed — тем же кодом, что у копий для устройств.

use std::collections::{HashMap, HashSet, VecDeque};
use std::mem;

use base64::Engine;

use super::css::{Sheet, Style};
use super::tree::{self, Element, Node};
use super::{Book, Kind, TocItem, fold};
use crate::error::Result;
use crate::formats::UNKNOWN_AUTHOR;
use crate::formats::embed::{self, CoverImage, Metadata};

/// Элементы HTML, которые начинают блок; остальные — строчные.
const BLOCKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "caption",
    "center",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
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
    "li",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

/// epub:type и role целей сносок.
const NOTE_TYPES: &[&str] = &[
    "footnote",
    "endnote",
    "rearnote",
    "note",
    "doc-footnote",
    "doc-endnote",
];

/// Элементы FB2 с блоками внутри: при записи между детьми — перевод строки.
const FB2_BLOCKS: &[&str] = &[
    "body",
    "section",
    "title",
    "epigraph",
    "annotation",
    "poem",
    "stanza",
    "cite",
    "table",
    "tr",
];

/// Абзац длиннее этого заголовком раздела не считается.
const MAX_TITLE_CHARS: usize = 200;

pub fn write(book: &Book, meta: &Metadata, cover: Option<&CoverImage>) -> Result<Vec<u8>> {
    let mut w = Writer::new(book);
    let (flow, notes) = w.walk();
    let mut tree = Tree::new();
    let mut found = Vec::new();
    for item in flow {
        match item {
            Item::Mark(i) => tree.mark(w.marks[i].depth, &w.marks[i].label, Vec::new()),
            Item::Block(b) => tree.block(b),
            Item::Note(el) => found.push(el),
        }
    }
    let mut bodies = vec![body(tree.finish(), None, None)];
    bodies.extend(w.notes_body(found, notes));
    let binaries = resolve(&mut bodies, book);

    let size: usize = binaries.iter().map(|(_, _, d)| d.len() * 4 / 3 + 64).sum();
    let mut out = String::with_capacity(size + 64 * 1024);
    skeleton(&mut out, book);
    for b in &bodies {
        write_fb2(&mut out, b);
        out.push('\n');
    }
    for (id, mime, data) in &binaries {
        out.push_str("<binary id=\"");
        tree::escape_attr(&mut out, id);
        out.push_str("\" content-type=\"");
        out.push_str(mime);
        out.push_str("\">");
        out.push_str(&base64::engine::general_purpose::STANDARD.encode(data));
        out.push_str("</binary>\n");
    }
    out.push_str("</FictionBook>\n");
    Ok(embed::fb2_metadata(&out, meta, cover)?.into_bytes())
}

/// Начало раздела FB2: пункт оглавления (или заголовок, если оглавления нет).
struct Mark {
    depth: usize,
    label: String,
}

enum Item<'b> {
    /// Начало раздела (номер в `Writer::marks`).
    Mark(usize),
    Block(Block),
    /// Блок сноски: пишется в body примечаний.
    Note(&'b Element),
}

struct Block {
    el: Element,
    kind: BlockKind,
    /// id книги, которые ведут сюда (на id FB2 их заменяет `resolve`).
    ids: Vec<String>,
}

enum BlockKind {
    /// Заголовок (`el` — `<title>`) и его текст для сравнения с подписью оглавления.
    Heading(String),
    Epigraph,
    TextAuthor,
    /// Абзац и его текст (если короткий) — для сравнения с подписью оглавления.
    Para(Option<String>),
    Other,
}

impl Block {
    fn into_element(self) -> Element {
        let mut el = self.el;
        if !self.ids.is_empty() {
            // У пустой строки id не бывает.
            if el.name == "empty-line" {
                el.name = "p".into();
            }
            el.set_attr("data-ir", &self.ids.join(" "));
        }
        el
    }

    /// Заголовок не в начале раздела: строки — подзаголовки.
    fn into_subtitles(self) -> Vec<Element> {
        let mut ids = Some(self.ids).filter(|ids| !ids.is_empty());
        self.el
            .children
            .into_iter()
            .filter_map(|node| match node {
                Node::Element(mut e) => {
                    if e.name == "p" {
                        e.name = "subtitle".into();
                    }
                    if let Some(ids) = ids.take() {
                        if e.name == "empty-line" {
                            e.name = "p".into();
                        }
                        e.set_attr("data-ir", &ids.join(" "));
                    }
                    Some(e)
                }
                Node::Text(_) => None,
            })
            .collect()
    }
}

fn is_html_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

/// Строки абзаца: `<br>` начинает новую, обёртки (курсив, ссылка) продолжаются в ней.
struct Lines {
    done: Vec<Vec<Node>>,
    /// Открытые обёртки; первый — корень строки.
    stack: Vec<Element>,
    /// В строке уже есть текст или картинка.
    content: bool,
}

impl Lines {
    fn new(wrappers: &[&str]) -> Self {
        let mut stack = vec![Element::default()];
        stack.extend(wrappers.iter().map(|w| Element::new(w)));
        Self {
            done: Vec::new(),
            stack,
            content: false,
        }
    }

    fn top(&mut self) -> &mut Element {
        self.stack.last_mut().expect("корень строки")
    }

    fn text(&mut self, t: &str) {
        if !t.chars().all(is_html_space) {
            self.content = true;
        }
        self.top().push_text(t);
    }

    fn image(&mut self, el: Element) {
        self.content = true;
        self.top().push(Node::Element(el));
    }

    fn open(&mut self, el: Element) {
        self.stack.push(el);
    }

    fn close(&mut self) {
        let el = self.stack.pop().expect("открытая обёртка");
        self.top().push(Node::Element(el));
    }

    fn active(&self, name: &str) -> bool {
        self.stack.iter().any(|e| e.name == name)
    }

    /// `<br>`: новая строка всегда.
    fn hard_break(&mut self) {
        self.next();
    }

    /// Граница блока внутри строчного текста: новая строка, если в этой уже что-то есть.
    fn soft_break(&mut self) {
        if self.content {
            self.next();
        }
    }

    fn next(&mut self) {
        let shells: Vec<Element> = self.stack[1..]
            .iter()
            .map(|e| Element {
                name: e.name.clone(),
                attrs: e.attrs.clone(),
                children: Vec::new(),
            })
            .collect();
        while self.stack.len() > 1 {
            self.close();
        }
        let line = mem::take(&mut self.stack[0].children);
        self.done.push(line);
        self.stack.extend(shells);
        self.content = false;
    }

    fn finish(mut self) -> Vec<Vec<Node>> {
        while self.stack.len() > 1 {
            self.close();
        }
        let line = mem::take(&mut self.stack[0].children);
        self.done.push(line);
        self.done
    }
}

/// Подсчёт в поддереве: цели сносок, ссылки на них, заголовки и объём текста.
#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    notes: u32,
    refs: u32,
    heads: u32,
    chars: usize,
}

struct Scan<'s, 'b> {
    note_ids: &'s HashSet<&'b str>,
    counts: HashMap<*const Element, Counts>,
    /// Цели сносок и их предки (от body).
    found: Vec<(&'b Element, Vec<&'b Element>)>,
}

impl<'b> Scan<'_, 'b> {
    fn count(&mut self, el: &'b Element, path: &mut Vec<&'b Element>) -> Counts {
        let mut c = Counts::default();
        if el.attr("id").is_some_and(|id| self.note_ids.contains(id)) {
            c.notes += 1;
            self.found.push((el, path.clone()));
        }
        let href = el.attr("href").and_then(|h| h.strip_prefix('#'));
        if el.name == "a" && href.is_some_and(|t| self.note_ids.contains(t)) {
            c.refs += 1;
        }
        if is_heading(el) {
            c.heads += 1;
        }
        path.push(el);
        for node in &el.children {
            match node {
                Node::Text(t) => c.chars += t.len(),
                Node::Element(child) => {
                    let d = self.count(child, path);
                    c.notes += d.notes;
                    c.refs += d.refs;
                    c.heads += d.heads;
                    c.chars += d.chars;
                }
            }
        }
        path.pop();
        self.counts.insert(el as *const Element, c);
        c
    }
}

/// Блок сноски для цели `el` (`path` — её предки от body): сама цель, если она блок, иначе
/// ближайший блок-предок; дальше — предки без других сносок, ссылок на них и заголовков,
/// в которых текста немногим больше (сноска в несколько абзацев внутри обёртки).
fn container<'b>(
    el: &'b Element,
    path: &[&'b Element],
    counts: &HashMap<*const Element, Counts>,
) -> Option<&'b Element> {
    // path[0] — body: он блоком сноски не бывает.
    let mut index = if !path.is_empty() && BLOCKS.contains(&el.name.as_str()) {
        path.len()
    } else {
        (1..path.len())
            .rev()
            .find(|&i| BLOCKS.contains(&path[i].name.as_str()))?
    };
    let at = |i: usize| if i == path.len() { el } else { path[i] };
    let count = |e: &Element| {
        counts
            .get(&(e as *const Element))
            .copied()
            .unwrap_or_default()
    };
    while index > 1 {
        let (inner, outer) = (count(at(index)), count(path[index - 1]));
        let alone =
            inner.notes == outer.notes && inner.refs == outer.refs && inner.heads == outer.heads;
        if !alone || outer.chars > inner.chars * 4 + 500 {
            break;
        }
        index -= 1;
    }
    Some(at(index))
}

/// Пункты оглавления подряд (в глубину); пункты на обложку и сноски пропускаются, их
/// подпункты поднимаются на уровень выше.
fn flatten(
    items: &[TocItem],
    depth: usize,
    book: &Book,
    seen: &mut HashSet<(usize, Option<String>, usize)>,
    out: &mut Vec<(Mark, usize, Option<String>)>,
) {
    for item in items {
        let text = book
            .sections
            .get(item.section)
            .is_some_and(|s| s.kind == Kind::Text);
        let label = crate::text::clean(&item.label);
        if text && !label.is_empty() && seen.insert((item.section, item.id.clone(), depth)) {
            out.push((Mark { depth, label }, item.section, item.id.clone()));
            flatten(&item.children, depth + 1, book, seen, out);
        } else {
            flatten(&item.children, depth, book, seen, out);
        }
    }
}

fn heading_level(el: &Element) -> Option<u8> {
    match el.name.as_str() {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(3),
        "h4" => Some(4),
        "h5" => Some(5),
        "h6" => Some(6),
        "hgroup" => Some(1),
        // Заголовок раздела в разметке FB2 (header.title, section.title у примечаний).
        "header" | "section" | "div" if el.has_class("title") => Some(1),
        _ => None,
    }
}

fn is_heading(el: &Element) -> bool {
    heading_level(el).is_some()
}

/// Заголовки раздела, кроме вложенных в другие заголовки.
fn headings<'b>(el: &'b Element, out: &mut Vec<(&'b Element, u8)>) {
    for child in el.elements() {
        match heading_level(child) {
            Some(level) => out.push((child, level)),
            None => headings(child, out),
        }
    }
}

/// Строчный элемент с блоками внутри (`<span><p>…</p></span>`) разбирается как блок.
fn has_block(el: &Element) -> bool {
    el.elements()
        .any(|c| BLOCKS.contains(&c.name.as_str()) || has_block(c))
}

/// Наследуемое оформление: курсив, жирный, зачёркнутый (индексы не наследуются).
fn inherit(mut base: Style, own: Style) -> Style {
    base.italic |= own.italic;
    base.bold |= own.bold;
    base.strike |= own.strike;
    base
}

fn wrappers_of(style: Style) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (on, name) in [
        (style.bold, "strong"),
        (style.italic, "emphasis"),
        (style.strike, "strikethrough"),
        (style.sup, "sup"),
        (style.sub, "sub"),
    ] {
        if on {
            out.push(name);
        }
    }
    out
}

fn tag_wrapper(name: &str) -> Option<&'static str> {
    Some(match name {
        "em" | "i" | "cite" | "dfn" | "var" => "emphasis",
        "strong" | "b" => "strong",
        "s" | "strike" | "del" => "strikethrough",
        "sub" => "sub",
        "sup" => "sup",
        "code" | "kbd" | "samp" | "tt" => "code",
        _ => return None,
    })
}

/// Подпись сноски — текст ссылки на неё без скобок: «[1]» → «1».
fn note_label(text: &str) -> String {
    crate::text::clean(text)
        .trim_matches(|c: char| matches!(c, '[' | ']' | '(' | ')' | '{' | '}'))
        .trim()
        .to_string()
}

/// Пробелы HTML подряд — один пробел, в начале и в конце строки — ни одного; пустые обёртки
/// убираются.
fn normalize(nodes: &mut Vec<Node>) {
    let mut space = true;
    collapse(nodes, &mut space);
    trim_end(nodes);
    prune(nodes);
}

fn collapse(nodes: &mut [Node], space: &mut bool) {
    for node in nodes {
        match node {
            Node::Text(t) => {
                let mut out = String::with_capacity(t.len());
                for c in t.chars() {
                    if is_html_space(c) {
                        if !*space {
                            out.push(' ');
                            *space = true;
                        }
                    } else {
                        out.push(c);
                        *space = false;
                    }
                }
                *t = out;
            }
            Node::Element(e) => {
                if e.name == "image" {
                    *space = false;
                }
                collapse(&mut e.children, space);
            }
        }
    }
}

fn trim_end(nodes: &mut [Node]) -> bool {
    for node in nodes.iter_mut().rev() {
        match node {
            Node::Text(t) => {
                let len = t.trim_end_matches(' ').len();
                t.truncate(len);
                if !t.is_empty() {
                    return true;
                }
            }
            Node::Element(e) => {
                if e.name == "image" || trim_end(&mut e.children) {
                    return true;
                }
            }
        }
    }
    false
}

fn prune(nodes: &mut Vec<Node>) {
    nodes.retain_mut(|node| match node {
        Node::Text(t) => !t.is_empty(),
        Node::Element(e) => {
            if e.name == "image" {
                return true;
            }
            prune(&mut e.children);
            !e.children.is_empty()
        }
    });
}

fn visible(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::Text(t) => t.chars().any(|c| !c.is_whitespace()),
        Node::Element(e) => e.name == "image" || visible(&e.children),
    })
}

/// Строки после очистки: None — пустая строка; пустые в начале и в конце убраны.
fn clean_lines(lines: Vec<Vec<Node>>) -> Vec<Option<Vec<Node>>> {
    let mut out: Vec<Option<Vec<Node>>> = lines
        .into_iter()
        .map(|mut nodes| {
            normalize(&mut nodes);
            visible(&nodes).then_some(nodes)
        })
        .collect();
    while matches!(out.last(), Some(None)) {
        out.pop();
    }
    let lead = out.iter().take_while(|l| l.is_none()).count();
    out.drain(..lead);
    out
}

/// Строка из одной картинки без текста — картинка блоком.
fn sole_image(nodes: &[Node]) -> Option<Element> {
    fn scan<'a>(nodes: &'a [Node], images: &mut Vec<&'a Element>) -> bool {
        let mut text = false;
        for n in nodes {
            match n {
                Node::Text(t) => text |= t.chars().any(|c| !c.is_whitespace()),
                Node::Element(e) if e.name == "image" => images.push(e),
                Node::Element(e) => text |= scan(&e.children, images),
            }
        }
        text
    }
    let mut images = Vec::new();
    let text = scan(nodes, &mut images);
    (!text && images.len() == 1).then(|| images[0].clone())
}

/// Строка преформатированного текста: отступы и пробелы подряд — неразрывными пробелами.
fn keep_spaces(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut space = true;
    for c in line.chars() {
        match c {
            '\t' => {
                out.push_str("\u{a0}\u{a0}\u{a0}\u{a0}");
                space = true;
            }
            ' ' if space => out.push('\u{a0}'),
            ' ' => {
                out.push(' ');
                space = true;
            }
            c => {
                out.push(c);
                space = false;
            }
        }
    }
    out
}

fn align_value(v: &str) -> Option<&'static str> {
    match v.trim().to_ascii_lowercase().as_str() {
        "left" => Some("left"),
        "right" => Some("right"),
        "center" => Some("center"),
        _ => None,
    }
}

fn valign_value(v: &str) -> Option<&'static str> {
    match v.trim().to_ascii_lowercase().as_str() {
        "top" => Some("top"),
        "middle" => Some("middle"),
        "bottom" => Some("bottom"),
        _ => None,
    }
}

/// Блок внутри цитаты или эпиграфа: что схема FB2 там не разрешает — по-другому.
fn quote_child(out: &mut Element, authors: &mut Vec<Element>, e: Element, name: &str) {
    match e.name.as_str() {
        // Эпиграф в эпиграфе или цитате и цитата в цитате — их содержимое.
        "epigraph" | "cite" if e.name == "epigraph" || name == "cite" => {
            for child in e.children {
                if let Node::Element(c) = child {
                    if c.name == "text-author" {
                        authors.push(c);
                    } else {
                        quote_child(out, authors, c, name);
                    }
                }
            }
        }
        "subtitle" | "table" if name == "epigraph" => {
            let mut p = Element::new("p");
            p.push_text(&crate::text::clean(&e.text()));
            out.push(Node::Element(p));
        }
        "image" => {
            let mut p = Element::new("p");
            p.push(Node::Element(e));
            out.push(Node::Element(p));
        }
        _ => out.push(Node::Element(e)),
    }
}

/// Эпиграф не в начале раздела — цитата.
fn epigraph_to_cite(mut el: Element) -> Element {
    el.name = "cite".into();
    let mut out = Element {
        name: el.name,
        attrs: el.attrs,
        children: Vec::new(),
    };
    let mut authors = Vec::new();
    for node in el.children {
        if let Node::Element(e) = node {
            if e.name == "text-author" {
                authors.push(e);
            } else {
                quote_child(&mut out, &mut authors, e, "cite");
            }
        }
    }
    out.children.extend(authors.into_iter().map(Node::Element));
    out
}

fn trim_empty_lines(content: &mut Vec<Element>) {
    while content.last().is_some_and(|e| e.name == "empty-line") {
        content.pop();
    }
    let lead = content
        .iter()
        .take_while(|e| e.name == "empty-line")
        .count();
    content.drain(..lead);
}

/// Раздел FB2 в сборке.
#[derive(Default)]
struct Sec {
    depth: usize,
    label: String,
    /// Заголовок ещё не найден.
    pending: bool,
    title: Option<Element>,
    /// Короткие абзацы в начале, которые вместе могут оказаться заголовком.
    lead: Vec<Block>,
    lead_text: String,
    epigraphs: Vec<Element>,
    content: Vec<Element>,
    children: Vec<Element>,
    ids: Vec<String>,
}

impl Sec {
    /// Заголовка в тексте нет: подпись пункта оглавления.
    fn settle(&mut self) {
        if !mem::take(&mut self.pending) {
            return;
        }
        if !self.label.is_empty() {
            let mut p = Element::new("p");
            p.push_text(&self.label);
            let mut title = Element::new("title");
            title.push(Node::Element(p));
            self.title = Some(title);
        }
        self.lead_text.clear();
        for b in mem::take(&mut self.lead) {
            self.content.push(b.into_element());
        }
    }

    fn finish(mut self) -> Element {
        self.settle();
        let mut section = Element::new("section");
        if !self.ids.is_empty() {
            section.set_attr("data-ir", &self.ids.join(" "));
        }
        section.children.extend(self.title.map(Node::Element));
        section
            .children
            .extend(self.epigraphs.into_iter().map(Node::Element));
        trim_empty_lines(&mut self.content);
        if self.children.is_empty() {
            // Раздел FB2 без текста недопустим.
            if self.content.is_empty() {
                self.content.push(Element::new("empty-line"));
            }
            section
                .children
                .extend(self.content.into_iter().map(Node::Element));
        } else {
            // В разделе FB2 либо текст, либо подразделы: текст перед подразделами — свой раздел.
            if !self.content.is_empty() {
                let mut intro = Element::new("section");
                intro.children = self.content.into_iter().map(Node::Element).collect();
                section.push(Node::Element(intro));
            }
            section
                .children
                .extend(self.children.into_iter().map(Node::Element));
        }
        section
    }
}

/// Сборка дерева разделов: открытые разделы от корня (body) до текущего.
struct Tree {
    stack: Vec<Sec>,
}

impl Tree {
    fn new() -> Self {
        Self {
            stack: vec![Sec::default()],
        }
    }

    fn top(&mut self) -> &mut Sec {
        self.stack.last_mut().expect("корень")
    }

    fn mark(&mut self, depth: usize, label: &str, ids: Vec<String>) {
        while self.stack.len() > 1 && self.stack.last().is_some_and(|s| s.depth >= depth) {
            self.close();
        }
        self.stack.push(Sec {
            depth,
            label: label.to_string(),
            pending: true,
            ids,
            ..Sec::default()
        });
    }

    fn close(&mut self) {
        let sec = self.stack.pop().expect("раздел");
        let el = sec.finish();
        self.top().children.push(el);
    }

    /// Блок текста. Разделы, открытые с прошлого блока, ждут заголовка: заголовок из текста
    /// получает самый глубокий (или тот, чья подпись совпадает с ним), остальные — подпись
    /// оглавления. Без заголовка в начале раздела заголовком становятся короткие абзацы,
    /// которые вместе дают подпись пункта («Глава 1» + «Начало»).
    fn block(&mut self, mut b: Block) {
        loop {
            let n = self.stack.len();
            let Some(p) = (1..n).find(|&i| self.stack[i].pending) else {
                return self.append(b);
            };
            let deepest = p + 1 == n;
            let sec = &mut self.stack[p];
            let take_heading = matches!(&b.kind, BlockKind::Heading(text)
                if sec.lead.is_empty() && (deepest || *text == fold(&sec.label)));
            if take_heading {
                sec.pending = false;
                sec.ids.append(&mut b.ids);
                sec.title = Some(b.el);
                return;
            }
            let joined = match &b.kind {
                BlockKind::Para(Some(text))
                    if deepest && !text.is_empty() && sec.lead.len() < 3 =>
                {
                    Some(format!("{}{text}", sec.lead_text))
                }
                _ => None,
            };
            if let Some(joined) = joined {
                let label = fold(&sec.label);
                if label.starts_with(&joined) {
                    sec.lead.push(b);
                    if joined == label {
                        let mut title = Element::new("title");
                        for l in mem::take(&mut sec.lead) {
                            sec.ids.extend(l.ids);
                            title.push(Node::Element(l.el));
                        }
                        sec.title = Some(title);
                        sec.pending = false;
                        sec.lead_text.clear();
                    } else {
                        sec.lead_text = joined;
                    }
                    return;
                }
            }
            sec.settle();
            if deepest {
                return self.append(b);
            }
        }
    }

    fn append(&mut self, b: Block) {
        let top = self.top();
        match b.kind {
            BlockKind::Epigraph if top.content.is_empty() && top.children.is_empty() => {
                top.epigraphs.push(b.into_element());
            }
            BlockKind::Epigraph => top.content.push(epigraph_to_cite(b.into_element())),
            BlockKind::Heading(_) => top.content.extend(b.into_subtitles()),
            BlockKind::TextAuthor => {
                let mut e = b.into_element();
                e.name = "p".into();
                top.content.push(e);
            }
            _ => top.content.push(b.into_element()),
        }
    }

    /// Блок вне разделов (в начале body примечаний).
    fn append_root(&mut self, b: Block) {
        let top = self.stack.len() - 1;
        self.stack.swap(0, top);
        let saved = self.stack.split_off(1);
        self.append(b);
        self.stack.extend(saved);
        self.stack.swap(0, top);
    }

    fn finish(mut self) -> Sec {
        while self.stack.len() > 1 {
            self.close();
        }
        self.stack.pop().expect("корень")
    }
}

/// Раздел только с заголовком (страница названия книги).
fn title_only(section: &Element) -> bool {
    section.attr("data-ir").is_none()
        && section.child("title").is_some()
        && section
            .elements()
            .all(|e| matches!(e.name.as_str(), "title" | "epigraph" | "empty-line"))
}

/// Body из корня сборки: первый раздел только с заголовком становится заголовком книги.
fn body(root: Sec, name: Option<&str>, title: Option<Element>) -> Element {
    let Sec {
        mut epigraphs,
        mut content,
        mut children,
        ..
    } = root;
    let mut title = title;
    trim_empty_lines(&mut content);
    if name.is_none()
        && title.is_none()
        && epigraphs.is_empty()
        && content.is_empty()
        && children.len() > 1
        && title_only(&children[0])
    {
        for node in children.remove(0).children {
            if let Node::Element(e) = node {
                match e.name.as_str() {
                    "title" => title = Some(e),
                    "epigraph" => epigraphs.push(e),
                    _ => {}
                }
            }
        }
    }
    let mut body = Element::new("body");
    if let Some(name) = name {
        body.set_attr("name", name);
    }
    body.children.extend(title.map(Node::Element));
    body.children
        .extend(epigraphs.into_iter().map(Node::Element));
    if !content.is_empty() {
        let mut section = Element::new("section");
        section.children = content.into_iter().map(Node::Element).collect();
        body.push(Node::Element(section));
    }
    body.children
        .extend(children.into_iter().map(Node::Element));
    if body.child("section").is_none() {
        let mut section = Element::new("section");
        section.push(Node::Element(Element::new("empty-line")));
        body.push(Node::Element(section));
    }
    body
}

/// Пишет FB2 по блокам книги.
struct Writer<'b> {
    book: &'b Book,
    sheet: Sheet,
    /// Цели ссылок внутри книги: только у них остаются id.
    targets: HashSet<&'b str>,
    /// id сноски → подпись ссылки на неё.
    notes: HashMap<&'b str, String>,
    /// Блок сноски (адрес элемента) → id сноски.
    containers: HashMap<*const Element, &'b str>,
    /// id ссылок на сноски: обратные ссылки из сносок к ним не нужны.
    ref_ids: HashSet<&'b str>,
    marks: Vec<Mark>,
    marks_at: HashMap<*const Element, Vec<usize>>,
    marks_start: Vec<Vec<usize>>,
    emitted: Vec<bool>,
    /// id, которые получит следующий блок.
    pending: Vec<String>,
    /// id строчных элементов текущего блока.
    inline_ids: Vec<String>,
    /// Унаследованное от обёрток оформление.
    style: Style,
    list_depth: usize,
    /// Внутри цитаты или эпиграфа: картинки остаются в абзаце.
    in_quote: bool,
    /// Пишется сноска: обратные ссылки из неё убираются.
    in_note: bool,
    /// Только что убрана обратная ссылка: «1. Текст» → «Текст».
    after_backlink: bool,
}

impl<'b> Writer<'b> {
    fn new(book: &'b Book) -> Self {
        let mut w = Self {
            book,
            sheet: Sheet::parse(&book.css),
            targets: HashSet::new(),
            notes: HashMap::new(),
            containers: HashMap::new(),
            ref_ids: HashSet::new(),
            marks: Vec::new(),
            marks_at: HashMap::new(),
            marks_start: vec![Vec::new(); book.sections.len()],
            emitted: Vec::new(),
            pending: Vec::new(),
            inline_ids: Vec::new(),
            style: Style::default(),
            list_depth: 0,
            in_quote: false,
            in_note: false,
            after_backlink: false,
        };
        w.find_notes();
        w.find_marks();
        w.emitted = vec![false; w.marks.len()];
        w
    }

    /// Цели ссылок, сноски и их блоки.
    fn find_notes(&mut self) {
        let book = self.book;
        let mut owners: HashMap<&'b str, (usize, &'b Element)> = HashMap::new();
        for (k, s) in book.sections.iter().enumerate() {
            s.body.walk(&mut |el| {
                if let Some(id) = el.attr("id") {
                    owners.entry(id).or_insert((k, el));
                }
            });
        }
        let mut labels: HashMap<&'b str, String> = HashMap::new();
        for s in book.sections.iter().filter(|s| s.kind != Kind::Cover) {
            s.body.walk(&mut |el| {
                if el.name != "a" {
                    return;
                }
                let Some(target) = el.attr("href").and_then(|h| h.strip_prefix('#')) else {
                    return;
                };
                self.targets.insert(target);
                let Some(&(k, target_el)) = owners.get(target) else {
                    return;
                };
                let kind = book.sections[k].kind;
                let note = el.has_word("epub:type", "noteref")
                    || el.has_word("role", "doc-noteref")
                    || kind == Kind::Notes
                    || NOTE_TYPES.iter().any(|t| {
                        target_el.has_word("epub:type", t) || target_el.has_word("role", t)
                    });
                if note && kind != Kind::Cover {
                    labels
                        .entry(target)
                        .or_insert_with(|| note_label(&el.text()));
                    if let Some(id) = el.attr("id") {
                        self.ref_ids.insert(id);
                    }
                }
            });
        }
        if labels.is_empty() {
            return;
        }
        let note_ids: HashSet<&'b str> = labels.keys().copied().collect();
        for s in book.sections.iter().filter(|s| s.kind != Kind::Cover) {
            let mut scan = Scan {
                note_ids: &note_ids,
                counts: HashMap::new(),
                found: Vec::new(),
            };
            scan.count(&s.body, &mut Vec::new());
            for (el, path) in &scan.found {
                let Some(block) = container(el, path, &scan.counts) else {
                    continue;
                };
                let id = el.attr("id").unwrap_or_default();
                self.containers.entry(block as *const Element).or_insert(id);
                let label = labels.get(id).cloned().unwrap_or_default();
                self.notes.insert(id, label);
            }
        }
    }

    /// Начала разделов: пункты оглавления, без оглавления — заголовки высшего уровня
    /// в каждом документе.
    fn find_marks(&mut self) {
        let book = self.book;
        let mut flat = Vec::new();
        flatten(&book.toc, 0, book, &mut HashSet::new(), &mut flat);
        let mut wanted: HashMap<(usize, String), Vec<usize>> = HashMap::new();
        for (i, (mark, section, id)) in flat.into_iter().enumerate() {
            match id {
                Some(id) => wanted.entry((section, id)).or_default().push(i),
                None => self.marks_start[section].push(i),
            }
            self.marks.push(mark);
        }
        if !wanted.is_empty() {
            for (k, s) in book.sections.iter().enumerate() {
                s.body.walk(&mut |el| {
                    if let Some(id) = el.attr("id")
                        && let Some(list) = wanted.remove(&(k, id.to_string()))
                    {
                        self.marks_at
                            .entry(el as *const Element)
                            .or_default()
                            .extend(list);
                    }
                });
            }
            // id в разделе нет — начало раздела.
            for ((k, _), list) in wanted {
                self.marks_start[k].extend(list);
            }
            for list in &mut self.marks_start {
                list.sort_unstable();
            }
        }
        if !self.marks.is_empty() {
            return;
        }
        for s in book.sections.iter().filter(|s| s.kind == Kind::Text) {
            let mut found = Vec::new();
            headings(&s.body, &mut found);
            let Some(top) = found.iter().map(|&(_, level)| level).min() else {
                continue;
            };
            for (el, level) in found {
                let label = crate::text::clean(&el.text());
                if level != top || label.is_empty() {
                    continue;
                }
                self.marks_at
                    .entry(el as *const Element)
                    .or_default()
                    .push(self.marks.len());
                self.marks.push(Mark { depth: 0, label });
            }
        }
    }

    /// Блоки книги: основной текст (разделы текста) и разделы сносок, каждый отдельно.
    fn walk(&mut self) -> (Vec<Item<'b>>, Vec<Vec<Item<'b>>>) {
        let book = self.book;
        let mut flow = Vec::new();
        let mut notes = Vec::new();
        for (k, s) in book.sections.iter().enumerate() {
            if s.kind == Kind::Cover {
                continue;
            }
            let mut items = Vec::new();
            for i in self.marks_start[k].clone() {
                self.emit_mark(i, &mut items);
            }
            self.mark_at(&s.body, &mut items);
            if let Some(id) = s.body.attr("id").filter(|id| self.targets.contains(id)) {
                self.pending.push(id.to_string());
            }
            self.style = inherit(Style::default(), self.sheet.style(&s.body));
            self.container(&s.body, &mut items);
            self.style = Style::default();
            if s.kind == Kind::Notes {
                notes.push(items);
            } else {
                flow.extend(items);
            }
        }
        // id в самом конце книги — последнему блоку.
        if !self.pending.is_empty()
            && let Some(b) = flow.iter_mut().rev().find_map(|i| match i {
                Item::Block(b) => Some(b),
                _ => None,
            })
        {
            b.ids.append(&mut self.pending);
        }
        (flow, notes)
    }

    fn emit_mark(&mut self, i: usize, items: &mut Vec<Item<'b>>) {
        if !mem::replace(&mut self.emitted[i], true) {
            items.push(Item::Mark(i));
        }
    }

    fn mark_at(&mut self, el: &Element, items: &mut Vec<Item<'b>>) {
        if let Some(list) = self.marks_at.get(&(el as *const Element)) {
            for i in list.clone() {
                self.emit_mark(i, items);
            }
        }
    }

    /// Начала разделов внутри блока — перед блоком.
    fn marks_within(&mut self, el: &Element, items: &mut Vec<Item<'b>>) {
        if self.marks_at.is_empty() {
            return;
        }
        let mut found = Vec::new();
        el.walk(&mut |e| {
            if let Some(list) = self.marks_at.get(&(e as *const Element)) {
                found.extend(list.iter().copied());
            }
        });
        for i in found {
            self.emit_mark(i, items);
        }
    }

    fn emit(&mut self, items: &mut Vec<Item<'b>>, el: Element, kind: BlockKind) {
        let mut ids = mem::take(&mut self.pending);
        ids.append(&mut self.inline_ids);
        items.push(Item::Block(Block { el, kind, ids }));
    }

    fn target_id(&self, el: &Element) -> Option<String> {
        el.attr("id")
            .filter(|id| self.targets.contains(id))
            .map(str::to_string)
    }

    fn is_block(&self, el: &Element) -> bool {
        BLOCKS.contains(&el.name.as_str())
            || self.containers.contains_key(&(el as *const Element))
            || has_block(el)
    }

    /// Содержимое обёртки: блоки и строчный текст между ними (он — абзацами).
    fn container(&mut self, el: &'b Element, items: &mut Vec<Item<'b>>) {
        let mut run: Vec<&'b Node> = Vec::new();
        for node in &el.children {
            match node {
                Node::Element(child) if self.is_block(child) => {
                    self.run(&mut run, items);
                    self.element(child, items);
                }
                _ => run.push(node),
            }
        }
        self.run(&mut run, items);
    }

    fn run(&mut self, run: &mut Vec<&'b Node>, items: &mut Vec<Item<'b>>) {
        let nodes = mem::take(run);
        if nodes
            .iter()
            .all(|n| matches!(n, Node::Text(t) if t.chars().all(is_html_space)))
        {
            return;
        }
        for node in &nodes {
            if let Node::Element(e) = node {
                self.marks_within(e, items);
            }
        }
        // Только <br> между блоками (пустые строки разметки FB2): пустые строки.
        let breaks = nodes
            .iter()
            .filter(|n| matches!(n, Node::Element(e) if e.name == "br"))
            .count();
        let only_breaks = nodes.iter().all(|n| match n {
            Node::Text(t) => t.chars().all(is_html_space),
            Node::Element(e) => e.name == "br",
        });
        if only_breaks {
            for _ in 0..breaks {
                self.emit(items, Element::new("empty-line"), BlockKind::Other);
            }
            return;
        }
        self.paragraph(&nodes, None, items);
    }

    fn element(&mut self, el: &'b Element, items: &mut Vec<Item<'b>>) {
        if self.containers.contains_key(&(el as *const Element)) {
            items.push(Item::Note(el));
            return;
        }
        self.element_inner(el, items);
    }

    fn element_inner(&mut self, el: &'b Element, items: &mut Vec<Item<'b>>) {
        self.mark_at(el, items);
        if let Some(id) = self.target_id(el) {
            self.pending.push(id);
        }
        let name = el.name.as_str();
        if is_heading(el) {
            self.marks_within(el, items);
            return self.heading(el, items);
        }
        let quote_like = matches!(name, "blockquote" | "div" | "section" | "aside");
        if quote_like && el.has_class("poem") {
            self.marks_within(el, items);
            match self.poem(el, items) {
                Some(poem) => self.emit(items, poem, BlockKind::Other),
                None => self.quote_block(el, "cite", items),
            }
            return;
        }
        if quote_like && el.has_class("epigraph") {
            self.marks_within(el, items);
            return self.quote_block(el, "epigraph", items);
        }
        match name {
            "p" => {
                self.marks_within(el, items);
                let nodes: Vec<&'b Node> = el.children.iter().collect();
                self.paragraph(&nodes, Some(el), items);
            }
            "blockquote" => {
                self.marks_within(el, items);
                self.quote_block(el, "cite", items);
            }
            "pre" => {
                self.marks_within(el, items);
                self.pre(el, items);
            }
            "ul" | "ol" | "menu" | "dir" => self.list(el, items),
            "dl" => self.definitions(el, items),
            "table" => {
                self.marks_within(el, items);
                self.table(el, items);
            }
            "hr" => self.emit(items, Element::new("empty-line"), BlockKind::Other),
            _ => {
                let saved = self.style;
                self.style = inherit(saved, self.sheet.style(el));
                self.container(el, items);
                self.style = saved;
            }
        }
    }

    // --- Строчный текст ---

    fn inline_node(&mut self, node: &'b Node, lines: &mut Lines) {
        match node {
            Node::Text(t) if self.after_backlink => {
                let rest = t.trim_start_matches(|c: char| {
                    c.is_whitespace() || matches!(c, '.' | ')' | ']' | ':' | '—' | '–' | '-')
                });
                if !rest.is_empty() {
                    self.after_backlink = false;
                }
                lines.text(rest);
            }
            Node::Text(t) => lines.text(t),
            Node::Element(el) => self.inline_element(el, lines),
        }
    }

    fn inline_element(&mut self, el: &'b Element, lines: &mut Lines) {
        if let Some(id) = self.target_id(el) {
            self.inline_ids.push(id);
        }
        let name = el.name.as_str();
        match name {
            "br" => return lines.hard_break(),
            "img" => {
                if let Some(src) = el.attr("src") {
                    let mut image = Element::new("image");
                    image.set_attr("data-img", src);
                    lines.image(image);
                    self.after_backlink = false;
                }
                return;
            }
            _ => {}
        }
        let block = BLOCKS.contains(&name);
        if block {
            lines.soft_break();
        }
        let mut opened = 0;
        if name == "a" {
            let href = el.attr("href").map(str::trim).unwrap_or("");
            if !href.is_empty() && !lines.active("a") {
                let mut a = Element::new("a");
                match href.strip_prefix('#') {
                    Some(target) if self.in_note && self.ref_ids.contains(target) => {
                        // Обратная ссылка из сноски к месту ссылки на неё.
                        self.after_backlink = true;
                        return;
                    }
                    Some(target) => {
                        a.set_attr("data-ref", target);
                        if self.notes.contains_key(target) {
                            a.set_attr("type", "note");
                        }
                    }
                    None => a.set_attr("l:href", href),
                }
                lines.open(a);
                opened += 1;
            }
        }
        let mut wrappers: Vec<&str> = tag_wrapper(name).into_iter().collect();
        if !block {
            for w in wrappers_of(self.sheet.style(el)) {
                if !wrappers.contains(&w) {
                    wrappers.push(w);
                }
            }
        }
        for w in wrappers {
            if !lines.active(w) {
                lines.open(Element::new(w));
                opened += 1;
            }
        }
        for node in &el.children {
            self.inline_node(node, lines);
        }
        for _ in 0..opened {
            lines.close();
        }
        if block {
            lines.soft_break();
        }
    }

    /// Строчное содержимое одной строкой (ячейка таблицы, автор цитаты).
    fn inline_flat(&mut self, el: &'b Element) -> Vec<Node> {
        let mut lines = Lines::new(&[]);
        for node in &el.children {
            self.inline_node(node, &mut lines);
        }
        let mut out = Vec::new();
        for line in clean_lines(lines.finish()).into_iter().flatten() {
            if !out.is_empty() {
                out.push(Node::Text(" ".into()));
            }
            out.extend(line);
        }
        out
    }

    // --- Блоки ---

    /// Абзац (`own` — элемент `<p>`, иначе строчный текст между блоками): строки через
    /// `<br>` — отдельные абзацы, пустой `<p>` — пустая строка, одна картинка — картинка блоком.
    fn paragraph(
        &mut self,
        nodes: &[&'b Node],
        own: Option<&'b Element>,
        items: &mut Vec<Item<'b>>,
    ) {
        let mut style = self.style;
        if let Some(p) = own {
            let s = self.sheet.style(p);
            style = inherit(style, s);
            style.sup |= s.sup;
            style.sub |= s.sub;
        }
        self.after_backlink = false;
        let mut lines = Lines::new(&wrappers_of(style));
        for &node in nodes {
            self.inline_node(node, &mut lines);
        }
        let lines = clean_lines(lines.finish());
        if lines.is_empty() {
            if own.is_some() {
                self.emit(items, Element::new("empty-line"), BlockKind::Other);
            } else {
                self.pending.append(&mut self.inline_ids);
            }
            return;
        }
        let author = own.is_some_and(|p| p.has_class("text-author"));
        for line in lines {
            let Some(nodes) = line else {
                self.emit(items, Element::new("empty-line"), BlockKind::Other);
                continue;
            };
            if !self.in_quote
                && let Some(image) = sole_image(&nodes)
            {
                self.emit(items, image, BlockKind::Other);
                continue;
            }
            let el = Element {
                name: if author { "text-author" } else { "p" }.into(),
                attrs: Vec::new(),
                children: nodes,
            };
            let kind = if author {
                BlockKind::TextAuthor
            } else {
                let text = el.text();
                BlockKind::Para((text.chars().count() <= MAX_TITLE_CHARS).then(|| fold(&text)))
            };
            self.emit(items, el, kind);
        }
    }

    /// Строки заголовка: `<title>` с абзацами и пустыми строками.
    fn title_of(&mut self, el: &'b Element) -> Option<Element> {
        let mut lines = Lines::new(&[]);
        for node in &el.children {
            self.inline_node(node, &mut lines);
        }
        let lines = clean_lines(lines.finish());
        if lines.is_empty() {
            return None;
        }
        let mut title = Element::new("title");
        for line in lines {
            title.push(Node::Element(match line {
                Some(nodes) => Element {
                    name: "p".into(),
                    attrs: Vec::new(),
                    children: nodes,
                },
                None => Element::new("empty-line"),
            }));
        }
        Some(title)
    }

    fn heading(&mut self, el: &'b Element, items: &mut Vec<Item<'b>>) {
        match self.title_of(el) {
            Some(title) => {
                let text = fold(&title.text());
                self.emit(items, title, BlockKind::Heading(text));
            }
            // Пустой заголовок (якорь): его id — следующему блоку.
            None => self.pending.append(&mut self.inline_ids),
        }
    }

    /// Цитата или эпиграф: блоки внутри по правилам схемы FB2, автор — в конце.
    fn quote_block(&mut self, el: &'b Element, name: &str, items: &mut Vec<Item<'b>>) {
        let mut ids = mem::take(&mut self.pending);
        let mut inner = Vec::new();
        let was = mem::replace(&mut self.in_quote, true);
        let saved = self.style;
        self.style = inherit(saved, self.sheet.style(el));
        self.container(el, &mut inner);
        self.style = saved;
        self.in_quote = was;
        ids.append(&mut self.pending);
        let mut out = Element::new(name);
        let mut authors = Vec::new();
        for item in inner {
            let b = match item {
                Item::Block(b) => b,
                // Начала разделов и сноски внутри — перед цитатой.
                other => {
                    items.push(other);
                    continue;
                }
            };
            match b.kind {
                BlockKind::TextAuthor => authors.push(b.into_element()),
                BlockKind::Heading(_) => {
                    for e in b.into_subtitles() {
                        quote_child(&mut out, &mut authors, e, name);
                    }
                }
                _ => quote_child(&mut out, &mut authors, b.into_element(), name),
            }
        }
        out.children.extend(authors.into_iter().map(Node::Element));
        if out.children.is_empty() {
            self.pending.extend(ids);
            return;
        }
        let kind = if name == "epigraph" {
            BlockKind::Epigraph
        } else {
            BlockKind::Other
        };
        items.push(Item::Block(Block { el: out, kind, ids }));
    }

    /// Стихи (разметка FB2: `blockquote.poem` со строфами `p.stanza`). None — строф нет.
    fn poem(&mut self, el: &'b Element, items: &mut Vec<Item<'b>>) -> Option<Element> {
        let mut poem = Element::new("poem");
        let mut stanzas: Vec<Element> = Vec::new();
        let mut authors: Vec<Element> = Vec::new();
        let mut date: Option<Element> = None;
        let mut loose = Element::new("stanza");
        let flush = |loose: &mut Element, stanzas: &mut Vec<Element>| {
            if !loose.children.is_empty() {
                stanzas.push(mem::replace(loose, Element::new("stanza")));
            }
        };
        for child in el.elements() {
            if let Some(id) = self.target_id(child) {
                self.inline_ids.push(id);
            }
            let first = stanzas.is_empty() && loose.children.is_empty();
            if first && is_heading(child) && poem.children.is_empty() {
                if let Some(title) = self.title_of(child) {
                    poem.push(Node::Element(title));
                }
            } else if first && child.has_class("epigraph") {
                let mut inner = Vec::new();
                self.quote_block(child, "epigraph", &mut inner);
                for item in inner {
                    match item {
                        Item::Block(b) => poem.push(Node::Element(b.into_element())),
                        other => items.push(other),
                    }
                }
            } else if child.has_class("text-author") {
                let mut a = Element::new("text-author");
                a.children = self.inline_flat(child);
                if !a.children.is_empty() {
                    authors.push(a);
                }
            } else if child.has_class("date") {
                let mut d = Element::new("date");
                d.push_text(&crate::text::clean(&child.text()));
                date.get_or_insert(d);
            } else if child.has_class("stanza") {
                flush(&mut loose, &mut stanzas);
                stanzas.extend(self.stanza(child));
            } else {
                // Строки без разметки строф: пустая строка разделяет строфы.
                let mut lines = Lines::new(&[]);
                for node in &child.children {
                    self.inline_node(node, &mut lines);
                }
                let lines = clean_lines(lines.finish());
                if lines.is_empty() {
                    flush(&mut loose, &mut stanzas);
                }
                for line in lines {
                    match line {
                        Some(nodes) => loose.push(Node::Element(Element {
                            name: "v".into(),
                            attrs: Vec::new(),
                            children: nodes,
                        })),
                        None => flush(&mut loose, &mut stanzas),
                    }
                }
            }
        }
        flush(&mut loose, &mut stanzas);
        if stanzas.is_empty() {
            return None;
        }
        poem.children.extend(stanzas.into_iter().map(Node::Element));
        poem.children.extend(authors.into_iter().map(Node::Element));
        poem.children.extend(date.map(Node::Element));
        Some(poem)
    }

    /// Строфа: строки через `<br>` (или абзацы), заголовок и подзаголовок в начале.
    fn stanza(&mut self, el: &'b Element) -> Option<Element> {
        let mut title: Option<Element> = None;
        let mut subtitle: Option<Element> = None;
        let mut lines = Lines::new(&[]);
        for node in &el.children {
            match node {
                Node::Element(e) if is_heading(e) && !lines.content => {
                    let nodes = self.inline_flat(e);
                    if nodes.is_empty() {
                        continue;
                    }
                    if e.name == "h2" || e.has_class("subtitle") {
                        subtitle.get_or_insert(Element {
                            name: "subtitle".into(),
                            attrs: Vec::new(),
                            children: nodes,
                        });
                    } else {
                        let mut t = Element::new("title");
                        t.push(Node::Element(Element {
                            name: "p".into(),
                            attrs: Vec::new(),
                            children: nodes,
                        }));
                        title.get_or_insert(t);
                    }
                }
                _ => self.inline_node(node, &mut lines),
            }
        }
        let verses: Vec<Node> = clean_lines(lines.finish())
            .into_iter()
            .flatten()
            .map(|nodes| {
                Node::Element(Element {
                    name: "v".into(),
                    attrs: Vec::new(),
                    children: nodes,
                })
            })
            .collect();
        if verses.is_empty() {
            return None;
        }
        let mut stanza = Element::new("stanza");
        stanza.children.extend(title.map(Node::Element));
        stanza.children.extend(subtitle.map(Node::Element));
        stanza.children.extend(verses);
        Some(stanza)
    }

    /// Преформатированный текст: строка — абзац моноширинным шрифтом.
    fn pre(&mut self, el: &'b Element, items: &mut Vec<Item<'b>>) {
        for child in el.elements() {
            child.walk(&mut |e| {
                if let Some(id) = e.attr("id").filter(|id| self.targets.contains(id)) {
                    self.inline_ids.push(id.to_string());
                }
            });
        }
        let text = el.text();
        let mut lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        let lead = lines.iter().take_while(|l| l.trim().is_empty()).count();
        if lead == lines.len() {
            self.pending.append(&mut self.inline_ids);
            return;
        }
        for line in &lines[lead..] {
            if line.trim().is_empty() {
                self.emit(items, Element::new("empty-line"), BlockKind::Other);
                continue;
            }
            let mut code = Element::new("code");
            code.push_text(&keep_spaces(line));
            let mut p = Element::new("p");
            p.push(Node::Element(code));
            self.emit(items, p, BlockKind::Other);
        }
    }

    /// Список: пункт — абзацы, у первого — «• » (вложенный — «◦ ») или номер.
    fn list(&mut self, el: &'b Element, items: &mut Vec<Item<'b>>) {
        let ordered = el.name == "ol";
        let mut n: i64 = el
            .attr("start")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(1);
        for child in el.elements() {
            if child.name != "li" {
                self.element(child, items);
                continue;
            }
            if self.containers.contains_key(&(child as *const Element)) {
                items.push(Item::Note(child));
                continue;
            }
            if let Some(v) = child.attr("value").and_then(|s| s.trim().parse().ok()) {
                n = v;
            }
            let prefix = if ordered {
                format!("{n}. ")
            } else if self.list_depth == 0 {
                "• ".to_string()
            } else {
                "◦ ".to_string()
            };
            n += 1;
            self.mark_at(child, items);
            if let Some(id) = self.target_id(child) {
                self.pending.push(id);
            }
            let start = items.len();
            self.list_depth += 1;
            self.container(child, items);
            self.list_depth -= 1;
            let first = items[start..].iter_mut().find_map(|i| match i {
                Item::Block(b) if b.el.name == "p" => Some(b),
                _ => None,
            });
            if let Some(b) = first {
                b.el.children.insert(0, Node::Text(prefix));
                b.kind = BlockKind::Other;
            }
        }
    }

    /// Список определений: термин — жирным абзацем, определение — блоками.
    fn definitions(&mut self, el: &'b Element, items: &mut Vec<Item<'b>>) {
        for child in el.elements() {
            if child.name != "dt" || self.containers.contains_key(&(child as *const Element)) {
                self.element(child, items);
                continue;
            }
            self.mark_at(child, items);
            if let Some(id) = self.target_id(child) {
                self.pending.push(id);
            }
            self.marks_within(child, items);
            let saved = self.style;
            self.style.bold = true;
            let nodes: Vec<&'b Node> = child.children.iter().collect();
            self.paragraph(&nodes, None, items);
            self.style = saved;
        }
    }

    fn table(&mut self, el: &'b Element, items: &mut Vec<Item<'b>>) {
        let mut rows: Vec<&'b Element> = Vec::new();
        let mut caption = None;
        for child in el.elements() {
            match child.name.as_str() {
                "tr" => rows.push(child),
                "thead" | "tbody" | "tfoot" => {
                    rows.extend(child.elements().filter(|r| r.name == "tr"));
                }
                "caption" => caption = Some(child),
                _ => {}
            }
        }
        if let Some(caption) = caption {
            let saved = mem::take(&mut self.pending);
            let nodes: Vec<&'b Node> = caption.children.iter().collect();
            self.paragraph(&nodes, None, items);
            let leftover = mem::replace(&mut self.pending, saved);
            self.pending.extend(leftover);
        }
        let mut table = Element::new("table");
        for tr in rows {
            if self.containers.contains_key(&(tr as *const Element)) {
                items.push(Item::Note(tr));
                continue;
            }
            if let Some(id) = self.target_id(tr) {
                self.inline_ids.push(id);
            }
            let mut row = Element::new("tr");
            if let Some(align) = tr.attr("align").and_then(align_value) {
                row.set_attr("align", align);
            }
            for cell in tr.elements().filter(|c| c.name == "td" || c.name == "th") {
                if self.containers.contains_key(&(cell as *const Element)) {
                    items.push(Item::Note(cell));
                    continue;
                }
                if let Some(id) = self.target_id(cell) {
                    self.inline_ids.push(id);
                }
                let mut c = Element::new(&cell.name);
                for attr in ["colspan", "rowspan"] {
                    if let Some(v) = cell
                        .attr(attr)
                        .map(str::trim)
                        .filter(|v| v.parse::<u32>().is_ok_and(|n| n > 1))
                    {
                        c.set_attr(attr, v);
                    }
                }
                if let Some(align) = cell.attr("align").and_then(align_value) {
                    c.set_attr("align", align);
                }
                if let Some(valign) = cell.attr("valign").and_then(valign_value) {
                    c.set_attr("valign", valign);
                }
                c.children = self.inline_flat(cell);
                row.push(Node::Element(c));
            }
            if !row.children.is_empty() {
                table.push(Node::Element(row));
            }
        }
        if table.children.is_empty() {
            self.pending.append(&mut self.inline_ids);
            return;
        }
        self.emit(items, table, BlockKind::Other);
    }

    // --- Сноски ---

    /// Body примечаний: сноски из текста (по порядку ссылок на них), затем разделы сносок
    /// (заголовок до первой сноски — заголовок body, текст после сноски — к ней).
    fn notes_body(
        &mut self,
        found: Vec<&'b Element>,
        sections: Vec<Vec<Item<'b>>>,
    ) -> Option<Element> {
        let mut tree = Tree::new();
        let mut title: Option<Element> = None;
        let mut queue: VecDeque<&'b Element> = found.into();
        self.drain_notes(&mut tree, &mut queue);
        for items in sections {
            let mut started = false;
            for item in items {
                match item {
                    Item::Note(el) => {
                        queue.push_back(el);
                        self.drain_notes(&mut tree, &mut queue);
                        started = true;
                    }
                    Item::Block(b) if started => tree.block(b),
                    Item::Block(b) => {
                        let root = &tree.stack[0];
                        if title.is_none()
                            && root.content.is_empty()
                            && matches!(b.kind, BlockKind::Heading(_))
                        {
                            title = Some(b.el);
                        } else {
                            tree.append_root(b);
                        }
                    }
                    Item::Mark(_) => {}
                }
            }
        }
        let root = tree.finish();
        if root.children.is_empty() && root.content.is_empty() {
            return None;
        }
        Some(body(root, Some("notes"), title))
    }

    fn drain_notes(&mut self, tree: &mut Tree, queue: &mut VecDeque<&'b Element>) {
        while let Some(el) = queue.pop_front() {
            self.note(tree, el, queue);
        }
    }

    /// Сноска — раздел body примечаний: id сноски, заголовок — заголовок сноски или подпись
    /// ссылки на неё.
    fn note(&mut self, tree: &mut Tree, el: &'b Element, queue: &mut VecDeque<&'b Element>) {
        let id = self.containers[&(el as *const Element)];
        let label = self.notes.get(id).cloned().unwrap_or_default();
        let mut items = Vec::new();
        let saved = mem::take(&mut self.pending);
        self.in_note = true;
        self.element_inner(el, &mut items);
        self.in_note = false;
        self.after_backlink = false;
        let leftover = mem::replace(&mut self.pending, saved);
        tree.mark(0, &label, vec![id.to_string()]);
        for item in items {
            match item {
                Item::Block(mut b) => {
                    b.ids.retain(|i| i != id);
                    tree.block(b);
                }
                Item::Note(inner) => queue.push_back(inner),
                Item::Mark(_) => {}
            }
        }
        tree.top()
            .ids
            .extend(leftover.into_iter().filter(|i| i != id));
    }
}

/// id FB2 (NCName): латиница, цифры, «-», «_», «.»; начало — буква или «_».
fn ncname(s: &str, prefix: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if !out.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        out.insert_str(0, prefix);
    }
    out
}

fn unique(base: String, used: &mut HashSet<String>) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|c| !used.contains(c))
        .inspect(|c| {
            used.insert(c.clone());
        })
        .expect("свободный id найдётся")
}

/// id FB2 вместо id книги, ссылки на них, картинки — binary (только те, что в тексте).
fn resolve(bodies: &mut [Element], book: &Book) -> Vec<(String, &'static str, Vec<u8>)> {
    let mut used: HashSet<String> = HashSet::new();
    let mut alias: HashMap<String, String> = HashMap::new();
    let mut in_notes: HashSet<String> = HashSet::new();
    for body in bodies.iter_mut() {
        let notes = body.attr("name") == Some("notes");
        body.walk_mut(&mut |el| {
            let Some(ir) = el.remove_attr("data-ir") else {
                return;
            };
            let mut sources = ir.split(' ').filter(|s| !s.is_empty());
            let Some(first) = sources.next() else {
                return;
            };
            let id = unique(ncname(first, "id_"), &mut used);
            alias.entry(first.to_string()).or_insert_with(|| id.clone());
            for s in sources {
                alias.entry(s.to_string()).or_insert_with(|| id.clone());
            }
            if el.name == "empty-line" {
                el.name = "p".into();
            }
            el.attrs.insert(0, ("id".into(), id.clone()));
            if notes {
                in_notes.insert(id);
            }
        });
    }
    for body in bodies.iter_mut() {
        body.walk_mut(&mut |el| {
            if el.name != "a" {
                return;
            }
            let Some(id) = el.attr("data-ref").and_then(|t| alias.get(t)).cloned() else {
                return;
            };
            el.remove_attr("data-ref");
            if el.attr("type") == Some("note") && !in_notes.contains(&id) {
                el.remove_attr("type");
            }
            el.attrs.insert(0, ("l:href".into(), format!("#{id}")));
        });
        // Ссылки на то, чего в FB2 нет (обложка, пропущенный блок), — просто текст.
        tree::unwrap(body, &mut |el| {
            el.name == "a" && el.attr("data-ref").is_some()
        });
    }

    let mut binaries = Vec::new();
    let mut ids: HashMap<String, Option<String>> = HashMap::new();
    for body in bodies.iter_mut() {
        tree::retain(body, &mut |el| {
            if el.name != "image" {
                return true;
            }
            let Some(name) = el.remove_attr("data-img") else {
                return true;
            };
            let id = ids
                .entry(name.clone())
                .or_insert_with(|| {
                    let image = book.images.iter().find(|i| i.name == name)?;
                    let (mime, data) = match image.media_type {
                        "image/jpeg" | "image/png" | "image/gif" => {
                            (image.media_type, image.data.clone())
                        }
                        // SVG читалки FB2 не показывают.
                        "image/svg+xml" => return None,
                        // WebP, BMP — в JPEG.
                        _ => {
                            let c = CoverImage::new(image.data.clone())?;
                            (c.mime, c.bytes)
                        }
                    };
                    let id = unique(ncname(&name, "img_"), &mut used);
                    binaries.push((id.clone(), mime, data));
                    Some(id)
                })
                .clone();
            match id {
                Some(id) => {
                    el.set_attr("l:href", &format!("#{id}"));
                    true
                }
                None => false,
            }
        });
    }
    binaries
}

/// Начало файла: описание книги (метаданные библиотеки вписывает formats::embed).
fn skeleton(out: &mut String, book: &Book) {
    out.push_str(concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
        "<FictionBook xmlns=\"http://www.gribuser.ru/xml/fictionbook/2.0\" ",
        "xmlns:l=\"http://www.w3.org/1999/xlink\">\n",
        "<description>\n<title-info>\n<genre>other</genre>\n<author><nickname>",
    ));
    tree::escape_text(out, UNKNOWN_AUTHOR);
    out.push_str("</nickname></author>\n<book-title>");
    tree::escape_text(out, book.title.as_deref().unwrap_or_default());
    out.push_str("</book-title>\n<lang>");
    tree::escape_text(out, book.language.as_deref().unwrap_or("und"));
    out.push_str(concat!(
        "</lang>\n</title-info>\n<document-info>\n",
        "<author><nickname>BurmaReader</nickname></author>\n<program-used>BurmaReader ",
        env!("CARGO_PKG_VERSION"),
        "</program-used>\n",
    ));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    let date = crate::time::iso_date(now);
    let today = &date[..10];
    out.push_str(&format!(
        "<date value=\"{today}\">{today}</date>\n<id>{}</id>\n<version>1.0</version>\n",
        uuid::Uuid::new_v4()
    ));
    out.push_str("</document-info>\n</description>\n");
}

fn write_fb2(out: &mut String, el: &Element) {
    if el.children.is_empty() {
        tree::open_tag(out, el, true);
        return;
    }
    tree::open_tag(out, el, false);
    let block = FB2_BLOCKS.contains(&el.name.as_str());
    if block {
        out.push('\n');
    }
    for node in &el.children {
        match node {
            Node::Text(t) if block && t.trim().is_empty() => {}
            Node::Text(t) => tree::escape_text(out, t),
            Node::Element(e) => {
                write_fb2(out, e);
                if block {
                    out.push('\n');
                }
            }
        }
    }
    tree::close_tag(out, el);
}

#[cfg(test)]
mod tests {
    use super::super::{Image, Section};
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0000";

    fn section(html: &str, kind: Kind) -> Section {
        Section {
            body: tree::parse_html(html).take("body").unwrap(),
            kind,
            linear: kind != Kind::Notes,
        }
    }

    fn item(label: &str, section: usize, id: Option<&str>, children: Vec<TocItem>) -> TocItem {
        TocItem {
            label: label.into(),
            section,
            id: id.map(str::to_string),
            children,
        }
    }

    fn fb2(book: &Book) -> String {
        String::from_utf8(write(book, &Metadata::default(), None).unwrap()).unwrap()
    }

    /// Текст между тегами без переводов строк (структура проверяется по нему).
    fn compact(text: &str) -> String {
        text.lines().map(str::trim).collect()
    }

    #[test]
    fn builds_sections_from_toc_and_moves_notes() {
        let book = Book {
            title: Some("Книга".into()),
            language: Some("ru".into()),
            sections: vec![
                section(
                    r##"<body xmlns:epub="http://www.idpf.org/2007/ops"><h1>Часть первая</h1><p>Вступление<a epub:type="noteref" href="#n1" id="r1">[1]</a></p><h2 id="c1">Глава 1</h2><p>Текст <em>главы</em>.<br/>Вторая строка</p><p><img src="pic.png"/></p></body>"##,
                    Kind::Text,
                ),
                section(
                    r##"<body id="doc2"><p class="chapter">Глава</p><p class="chapter">вторая</p><p>Текст второй <a href="#c1">главы</a>.</p></body>"##,
                    Kind::Text,
                ),
                section(
                    r##"<body xmlns:epub="http://www.idpf.org/2007/ops"><h1>Примечания</h1><aside epub:type="footnote" id="n1"><p><a href="#r1">1</a>. Сноска</p></aside></body>"##,
                    Kind::Notes,
                ),
            ],
            toc: vec![
                item(
                    "Часть первая",
                    0,
                    None,
                    vec![
                        item("Глава 1", 0, Some("c1"), vec![]),
                        item("Глава вторая", 1, None, vec![]),
                    ],
                ),
                item("Примечания", 2, None, vec![]),
            ],
            images: vec![Image {
                name: "pic.png".into(),
                media_type: "image/png",
                data: PNG.to_vec(),
            }],
            css: String::new(),
        };
        let text = fb2(&book);
        let body = compact(text.split("<body>").nth(1).unwrap());
        assert_eq!(
            body.split("</body>").next().unwrap(),
            concat!(
                "<section><title><p>Часть первая</p></title>",
                r##"<section><p id="r1">Вступление<a l:href="#n1" type="note">[1]</a></p></section>"##,
                r##"<section id="c1"><title><p>Глава 1</p></title><p>Текст <emphasis>главы</emphasis>.</p><p>Вторая строка</p><image l:href="#pic.png"/></section>"##,
                r##"<section><title><p>Глава</p><p>вторая</p></title><p>Текст второй <a l:href="#c1">главы</a>.</p></section>"##,
                "</section>",
            ),
            "{text}"
        );
        let notes = compact(text.split(r#"<body name="notes">"#).nth(1).unwrap());
        assert_eq!(
            notes.split("</body>").next().unwrap(),
            r##"<title><p>Примечания</p></title><section id="n1"><title><p>1</p></title><p>Сноска</p></section>"##,
            "{text}"
        );
        assert!(
            text.contains(r#"<binary id="pic.png" content-type="image/png">"#),
            "{text}"
        );
        assert!(text.contains("<book-title>Книга</book-title>"), "{text}");
        assert!(text.contains("<lang>ru</lang>"), "{text}");
    }

    #[test]
    fn without_toc_splits_by_headings_and_keeps_book_title() {
        let book = Book {
            sections: vec![
                section(
                    r#"<body><div class="title"><p>Автор</p><p>Книга</p></div><div class="epigraph"><p>Эпиграф</p><p class="text-author">Кто-то</p></div></body>"#,
                    Kind::Text,
                ),
                section(
                    r#"<body><h2>Один</h2><p>Раз</p><h3>Подзаголовок</h3><pre>  код
    ещё</pre><h2>Два</h2><ul><li>первый</li><li>второй</li></ul></body>"#,
                    Kind::Text,
                ),
            ],
            ..Book::default()
        };
        let text = compact(&fb2(&book));
        assert!(
            text.contains(concat!(
                "<body><title><p>Автор</p><p>Книга</p></title>",
                "<epigraph><p>Эпиграф</p><text-author>Кто-то</text-author></epigraph>",
                "<section><title><p>Один</p></title><p>Раз</p><subtitle>Подзаголовок</subtitle>",
                "<p><code>\u{a0}\u{a0}код</code></p><p><code>\u{a0}\u{a0}\u{a0}\u{a0}ещё</code></p></section>",
                "<section><title><p>Два</p></title><p>• первый</p><p>• второй</p></section></body>",
            )),
            "{text}"
        );
    }
}

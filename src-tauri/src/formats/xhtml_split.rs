//! Деление большого файла XHTML из EPUB на части для читалки с сохранением позиций (CFI).
//!
//! Файл на мегабайт текста WebView2 верстает в колонки около 0,4 с, а показать нужно одну
//! страницу. Поэтому большой файл читалка получает частями. Часть — тот же документ, где
//! элементы других частей заменены пустыми скрытыми элементами с тем же именем: номера
//! элементов, по которым считается CFI, у всех частей те же, что у исходного файла, так что
//! позиции и закладки остаются обычными CFI. id (и name у `<a>`) из других частей остаются
//! в заглушках: по ним оглавление определяет текущую главу.
//!
//! Делятся дети «контейнера» — body или элемента, в котором почти весь текст body
//! (`<body><div class="book">…</div></body>`). То, что вне контейнера, показывает первая часть
//! (если оно до контейнера) или последняя (если после).

use std::collections::HashMap;

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use serde::Serialize;

/// Файлы больше этого делятся на части.
pub const SPLIT_BYTES: usize = 192 << 10;
/// Часть режется перед заголовком, набрав MIN_PIECE, и где придётся, набрав MAX_PIECE:
/// вёрстка 100 КБ текста — около 30 мс.
const MIN_PIECE: usize = 48 << 10;
const MAX_PIECE: usize = 128 << 10;
/// Контейнер — ребёнок, в котором столько десятых текста родителя.
const DOMINANT_TENTHS: usize = 8;
/// Глубже этого элементы не запоминаются (только их id).
const MAX_DEPTH: usize = 48;

const HIDDEN: &[u8] = br#" style="display:none!important""#;
const BOM: &[u8] = b"\xEF\xBB\xBF";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SplitInfo {
    /// Шаги CFI от корневого элемента до контейнера.
    pub container: Vec<u32>,
    pub pieces: Vec<PieceInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PieceInfo {
    /// Шаг CFI первого ребёнка контейнера в части.
    pub start: u32,
    /// Размер части в байтах (для прогресса чтения).
    pub size: usize,
    /// Знаков текста в части — как считает читалка (src/reader/moon.ts): по ним она находит место
    /// в главе для MoonReader, не загружая предыдущие части.
    pub text: u64,
}

#[derive(Debug)]
struct Node {
    start: usize,
    content_start: usize,
    content_end: usize,
    end: usize,
    /// Границы локального имени в исходнике.
    name: (usize, usize),
    parent: Option<usize>,
    children: Vec<usize>,
    heading: bool,
    /// Знаков текста документа до начала элемента и до его конца (TextCount).
    text_before: u64,
    text_end: u64,
}

#[derive(Debug)]
struct Anchor {
    /// Начало элемента.
    offset: usize,
    value: String,
    /// Атрибут name у `<a>` (иначе id).
    name: bool,
}

/// Разметка большого файла: из неё собираются части.
#[derive(Debug)]
pub struct Split {
    pub info: SplitInfo,
    nodes: Vec<Node>,
    /// Узлы от body до контейнера.
    path: Vec<usize>,
    /// Номера детей контейнера в каждой части (полуинтервалы).
    ranges: Vec<(usize, usize)>,
    anchors: Vec<Anchor>,
}

fn is_heading(local: &str) -> bool {
    matches!(
        local,
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "article" | "header"
    )
}

/// Запоминает id и name элемента; true — класс похож на заголовок или главу.
fn attributes(e: &BytesStart<'_>, offset: usize, anchors: &mut Vec<Anchor>) -> bool {
    let is_a = e.local_name().as_ref() == "a";
    let mut heading = false;
    for a in e.attributes().with_checks(false).flatten() {
        if a.key.prefix().is_some() {
            continue;
        }
        let key = a.key.local_name();
        let key = key.as_ref();
        if key != "id" && key != "class" && !(is_a && key == "name") {
            continue;
        }
        let Ok(value) = a.normalized_value(XmlVersion::Implicit1_0) else {
            continue;
        };
        if key == "class" {
            let class = value.to_ascii_lowercase();
            heading = ["chapter", "title", "head"]
                .iter()
                .any(|w| class.contains(w));
        } else if !value.is_empty() {
            anchors.push(Anchor {
                offset,
                value: value.into_owned(),
                name: key == "name",
            });
        }
    }
    heading
}

/// Элементы (до MAX_DEPTH) с границами и все id; корневой элемент.
fn scan(text: &str, shift: usize) -> Option<(Vec<Node>, Vec<Anchor>, usize)> {
    let mut reader = Reader::from_str(text);
    let mut nodes: Vec<Node> = Vec::new();
    let mut anchors = Vec::new();
    let mut stack: Vec<Option<usize>> = Vec::new();
    let mut root = None;
    let mut text = TextCount::default();
    loop {
        let before = shift + usize::try_from(reader.buffer_position()).ok()?;
        let event = reader.read_event().ok()?;
        let after = shift + usize::try_from(reader.buffer_position()).ok()?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let qname = e.name().as_ref().len();
                let local = e.local_name();
                let name = (
                    before + 1 + qname - local.as_ref().len(),
                    before + 1 + qname,
                );
                let heading = attributes(e, before, &mut anchors) | is_heading(local.as_ref());
                let parent = stack.last().copied().flatten();
                let index = (stack.len() < MAX_DEPTH).then(|| {
                    nodes.push(Node {
                        start: before,
                        content_start: after,
                        content_end: after,
                        end: after,
                        name,
                        parent,
                        children: Vec::new(),
                        heading,
                        text_before: text.count,
                        text_end: text.count,
                    });
                    nodes.len() - 1
                });
                if let Some(i) = index {
                    match parent {
                        Some(p) => nodes[p].children.push(i),
                        None if stack.is_empty() => root = root.or(Some(i)),
                        None => {}
                    }
                }
                if matches!(event, Event::Start(_)) {
                    text.open(local.as_ref());
                    stack.push(index);
                }
            }
            Event::End(_) => {
                text.close();
                if let Some(i) = stack.pop()? {
                    nodes[i].content_end = before;
                    nodes[i].end = after;
                    nodes[i].text_end = text.count;
                }
            }
            // CDATA читалка не считает (TreeWalker SHOW_TEXT его не видит) — и здесь не считается.
            Event::Text(t) => text.add(t.as_bytes()),
            Event::GeneralRef(r) => {
                // Ссылка на знак (&#160;, &amp;, &nbsp;…) — один знак.
                let c = r.resolve_char_ref().ok().flatten().unwrap_or('x');
                text.add(c.encode_utf8(&mut [0; 4]).as_bytes());
            }
            Event::Eof => break,
            _ => {}
        }
    }
    stack.is_empty().then_some(())?;
    Some((nodes, anchors, root?))
}

/// Делит файл на части; None — файл небольшой, не UTF-8, не XML или делить нечего.
pub fn analyze(bytes: &[u8]) -> Option<Split> {
    if bytes.len() <= SPLIT_BYTES {
        return None;
    }
    let skip = if bytes.starts_with(BOM) { BOM.len() } else { 0 };
    let text = std::str::from_utf8(&bytes[skip..]).ok()?;
    let (nodes, anchors, root) = scan(text, skip)?;
    let local = |n: usize| &bytes[nodes[n].name.0..nodes[n].name.1];
    let body = nodes[root]
        .children
        .iter()
        .copied()
        .find(|&c| local(c) == b"body")?;

    // Контейнер: спускаемся, пока почти весь текст — в одном ребёнке, у которого есть что делить.
    let mut path = vec![body];
    loop {
        let node = &nodes[*path.last()?];
        let size = |n: usize| nodes[n].end - nodes[n].start;
        let Some(&big) = node.children.iter().max_by_key(|&&c| size(c)) else {
            break;
        };
        let content = node.content_end - node.content_start;
        let dominant = node.children.len() == 1 || size(big) * 10 >= content * DOMINANT_TENTHS;
        if dominant && nodes[big].children.len() >= 2 {
            path.push(big);
        } else {
            break;
        }
    }
    let children = &nodes[*path.last()?].children;
    if children.len() < 2 {
        return None;
    }

    // Части: перед заголовком (или блоком, который с него начинается), набрав MIN_PIECE.
    let cut_before =
        |c: usize| nodes[c].heading || nodes[c].children.first().is_some_and(|&f| nodes[f].heading);
    let mut ranges = Vec::new();
    let (mut first, mut size) = (0, 0);
    for (i, &c) in children.iter().enumerate() {
        if i > first && (size >= MAX_PIECE || (size >= MIN_PIECE && cut_before(c))) {
            ranges.push((first, i));
            first = i;
            size = 0;
        }
        size += nodes[c].end - nodes[c].start;
    }
    // Короткий хвост — к предыдущей части.
    if size < MIN_PIECE / 2
        && let Some((a, _)) = ranges.pop()
    {
        first = a;
    }
    ranges.push((first, children.len()));
    if ranges.len() < 2 {
        return None;
    }

    let step = |pos: usize| u32::try_from(pos * 2 + 2).ok();
    let mut container = Vec::with_capacity(path.len());
    for &n in &path {
        let parent = nodes[n].parent?;
        container.push(step(nodes[parent].children.iter().position(|&c| c == n)?)?);
    }
    // Текст части — от начала её первого ребёнка до начала первого ребёнка следующей (то, что до
    // контейнера, — первой части, после — последней), как в piece_at.
    let edge = |k: usize| match k {
        0 => nodes[body].text_before,
        k if k == ranges.len() => nodes[body].text_end,
        k => nodes[children[ranges[k].0]].text_before,
    };
    let mut pieces = Vec::with_capacity(ranges.len());
    for (k, &(a, b)) in ranges.iter().enumerate() {
        pieces.push(PieceInfo {
            start: step(a)?,
            size: children[a..b]
                .iter()
                .map(|&c| nodes[c].end - nodes[c].start)
                .sum(),
            text: edge(k + 1).saturating_sub(edge(k)),
        });
    }
    Some(Split {
        info: SplitInfo { container, pieces },
        nodes,
        path,
        ranges,
        anchors,
    })
}

/// Знаки текста, как их считает читалка (src/reader/moon.ts): текст body без script и style
/// в единицах UTF-16, пробелы ASCII подряд — один знак, пробелы в начале body — ни одного.
#[derive(Debug)]
struct TextCount {
    count: u64,
    space: bool,
    /// Глубина внутри script и style.
    skip: usize,
}

impl Default for TextCount {
    fn default() -> Self {
        Self {
            count: 0,
            space: true,
            skip: 0,
        }
    }
}

impl TextCount {
    fn open(&mut self, local: &str) {
        if self.skip > 0 || matches!(local, "script" | "style") {
            self.skip += 1;
        }
        if local == "body" {
            self.space = true;
        }
    }

    fn close(&mut self) {
        self.skip = self.skip.saturating_sub(1);
    }

    /// Текст в UTF-8 как в файле: переводы строк не нормализуются — \r и \n оба пробельные.
    fn add(&mut self, text: &[u8]) {
        if self.skip > 0 {
            return;
        }
        for &b in text {
            match b {
                b' ' | b'\t' | b'\n' | b'\r' | 0x0C => {
                    if !self.space {
                        self.count += 1;
                        self.space = true;
                    }
                }
                // Продолжение многобайтного знака.
                0x80..=0xBF => {}
                // Четырёхбайтный знак — в UTF-16 суррогатная пара.
                0xF0..=0xF7 => {
                    self.count += 2;
                    self.space = false;
                }
                _ => {
                    self.count += 1;
                    self.space = false;
                }
            }
        }
    }
}

impl Split {
    fn container(&self) -> &Node {
        &self.nodes[self.path[self.path.len() - 1]]
    }

    fn piece_of_child(&self, child: usize) -> usize {
        self.ranges
            .partition_point(|&(a, _)| a <= child)
            .saturating_sub(1)
    }

    /// Часть, где элемент с этим началом: до контейнера — первая, после — последняя.
    fn piece_at(&self, offset: usize) -> usize {
        let children = &self.container().children;
        match children.partition_point(|&c| self.nodes[c].start <= offset) {
            0 => 0,
            i => self.piece_of_child(i - 1),
        }
    }

    /// id и name → номер части (для ссылок на места в файле).
    pub fn anchors(&self) -> HashMap<String, usize> {
        let mut map = HashMap::new();
        // Как в foliate-js: сначала id, потом name.
        for name in [false, true] {
            for a in self.anchors.iter().filter(|a| a.name == name) {
                map.entry(a.value.clone())
                    .or_insert_with(|| self.piece_at(a.offset));
            }
        }
        map
    }

    /// Документ части `k` из байтов исходного файла.
    pub fn piece(&self, bytes: &[u8], k: usize) -> Option<Vec<u8>> {
        if k >= self.ranges.len() {
            return None;
        }
        let body = &self.nodes[self.path[0]];
        let mut out = Vec::with_capacity(self.info.pieces[k].size + (64 << 10));
        out.extend_from_slice(&bytes[..body.content_start]);
        self.level(&mut out, bytes, 0, k);
        out.extend_from_slice(&bytes[body.content_end..]);
        Some(out)
    }

    /// Содержимое узла пути `depth` для части `k`.
    fn level(&self, out: &mut Vec<u8>, bytes: &[u8], depth: usize, k: usize) {
        let node = &self.nodes[self.path[depth]];
        let next = self.path.get(depth + 1).copied();
        let last = self.ranges.len() - 1;
        // Кому принадлежит то, что до и после ребёнка: в контейнере — части ребёнка, выше —
        // первой части до узла пути и последней после него.
        // Текст в начале узла — первой части.
        let mut owner = 0;
        let mut pos = node.content_start;
        for (i, &c) in node.children.iter().enumerate() {
            let child = &self.nodes[c];
            gap(out, &bytes[pos..child.start], owner == k);
            if Some(c) == next {
                out.extend_from_slice(&bytes[child.start..child.content_start]);
                self.level(out, bytes, depth + 1, k);
                out.extend_from_slice(&bytes[child.content_end..child.end]);
                owner = last;
            } else {
                if next.is_none() {
                    owner = self.piece_of_child(i);
                }
                if owner == k {
                    out.extend_from_slice(&bytes[child.start..child.end]);
                } else {
                    self.placeholder(out, bytes, child);
                }
            }
            pos = child.end;
        }
        gap(out, &bytes[pos..node.content_end], owner == k);
    }

    /// Пустой скрытый элемент с тем же именем; внутри — id и name его потомков.
    fn placeholder(&self, out: &mut Vec<u8>, bytes: &[u8], node: &Node) {
        let name = &bytes[node.name.0..node.name.1];
        out.push(b'<');
        out.extend_from_slice(name);
        out.extend_from_slice(HIDDEN);
        let first = self.anchors.partition_point(|a| a.offset < node.start);
        let end = self.anchors.partition_point(|a| a.offset < node.end);
        let (own, nested): (Vec<&Anchor>, Vec<&Anchor>) = self.anchors[first..end]
            .iter()
            .partition(|a| a.offset == node.start);
        for a in own {
            out.extend_from_slice(if a.name { b" name=\"" } else { b" id=\"" });
            escape_attr(out, &a.value);
            out.push(b'"');
        }
        if nested.is_empty() {
            out.extend_from_slice(b"/>");
            return;
        }
        out.push(b'>');
        for a in nested {
            out.extend_from_slice(if a.name {
                b"<a name=\""
            } else {
                b"<span id=\""
            });
            escape_attr(out, &a.value);
            out.extend_from_slice(b"\"/>");
        }
        out.extend_from_slice(b"</");
        out.extend_from_slice(name);
        out.push(b'>');
    }
}

/// Текст между элементами: в своей части как есть, в чужой — только пробелы.
fn gap(out: &mut Vec<u8>, text: &[u8], own: bool) {
    if own || text.iter().all(u8::is_ascii_whitespace) {
        out.extend_from_slice(text);
    }
}

fn escape_attr(out: &mut Vec<u8>, value: &str) {
    for b in value.bytes() {
        match b {
            b'&' => out.extend_from_slice(b"&amp;"),
            b'<' => out.extend_from_slice(b"&lt;"),
            b'"' => out.extend_from_slice(b"&quot;"),
            _ => out.push(b),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAPTERS: usize = 40;

    fn sample() -> String {
        let mut s = String::from(
            r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title><style>p { margin: 0 }</style></head>
<body><div class="titlepage" id="top"><h1>Книга</h1></div>
<div class="book">
"#,
        );
        for ch in 0..CHAPTERS {
            s.push_str(&format!("<h2 id=\"c{ch}\">Глава {ch}.</h2>"));
            for p in 0..20 {
                s.push_str(&format!(
                    "\n<p id=\"p{ch}-{p}\">{} &amp; <a name=\"m{ch}-{p}\"/></p>",
                    "текст ".repeat(60)
                ));
            }
            s.push_str(&format!(
                "<div class=\"note\"><span id=\"n{ch}\">сноска</span></div>\n"
            ));
        }
        s.push_str("</div>\n<div id=\"end\"><p>Конец</p></div>\n</body></html>");
        s
    }

    /// Дети контейнера в документе части: (имя, есть ли содержимое).
    fn container_children(doc: &[u8], steps: &[u32]) -> Vec<String> {
        let text = std::str::from_utf8(doc).unwrap();
        let (nodes, _, root) = scan(text, 0).expect("часть — правильный XML");
        let mut node = root;
        for &s in steps {
            node = nodes[node].children[(s as usize - 2) / 2];
        }
        nodes[node]
            .children
            .iter()
            .map(|&c| String::from_utf8_lossy(&doc[nodes[c].name.0..nodes[c].name.1]).into_owned())
            .collect()
    }

    #[test]
    fn splits_before_headings_and_keeps_element_numbers() {
        let src = sample();
        let bytes = src.as_bytes();
        let split = analyze(bytes).expect("файл делится");
        let info = &split.info;
        assert_eq!(info.container, [4, 4], "body > div.book");
        let n = info.pieces.len();
        assert!((5..=12).contains(&n), "{n} частей");
        let original = container_children(bytes, &info.container);
        let mut chapters_seen = [0; CHAPTERS];
        for k in 0..n {
            let piece = split.piece(bytes, k).unwrap();
            let text = String::from_utf8(piece.clone()).unwrap();
            assert_eq!(
                container_children(&piece, &info.container),
                original,
                "часть {k}"
            );
            assert!(text.contains("<style>p { margin: 0 }</style>"));
            assert_eq!(text.contains("Книга"), k == 0);
            assert_eq!(text.contains("Конец"), k == n - 1);
            for (ch, seen) in chapters_seen.iter_mut().enumerate() {
                assert_eq!(text.matches(&format!("id=\"c{ch}\"")).count(), 1);
                assert_eq!(text.matches(&format!("name=\"m{ch}-19\"")).count(), 1);
                if text.contains(&format!("Глава {ch}.")) {
                    *seen += 1;
                    assert!(text.contains(&format!(r#"<h2 id="c{ch}">"#)));
                    assert_eq!(split.anchors()[&format!("n{ch}")], k);
                }
            }
            // Часть начинается с заголовка главы.
            assert_eq!(original[info.pieces[k].start as usize / 2 - 1], "h2");
        }
        assert!(
            chapters_seen.iter().all(|&s| s == 1),
            "каждая глава ровно в одной части"
        );
        let anchors = split.anchors();
        assert_eq!(anchors["top"], 0);
        assert_eq!(anchors["c0"], 0);
        assert_eq!(anchors["end"], n - 1);
        assert_eq!(anchors[&format!("m{}-19", CHAPTERS - 1)], n - 1);
        let total: usize = info.pieces.iter().map(|p| p.size).sum();
        assert!(total > bytes.len() * 9 / 10);
    }

    /// Знаки текста body документа целиком (отдельным проходом, без деления на части).
    fn body_text(doc: &[u8]) -> u64 {
        let text = std::str::from_utf8(doc).unwrap();
        let mut reader = Reader::from_str(text);
        let mut count = TextCount::default();
        let mut inside = false;
        loop {
            match reader.read_event().unwrap() {
                Event::Start(e) => {
                    let local = e.local_name();
                    inside |= local.as_ref() == "body";
                    count.open(local.as_ref());
                }
                Event::End(e) => {
                    inside &= e.local_name().as_ref() != "body";
                    count.close();
                }
                Event::Text(t) if inside => count.add(t.as_bytes()),
                Event::GeneralRef(_) if inside => count.add(b"x"),
                Event::Eof => break,
                _ => {}
            }
        }
        count.count
    }

    #[test]
    fn counts_text_of_pieces() {
        let src = sample().replace(
            "<div class=\"book\">",
            "<div class=\"book\"><script>var x = 1;</script>",
        );
        let bytes = src.as_bytes();
        let split = analyze(bytes).expect("файл делится");
        let pieces = &split.info.pieces;
        let sum: u64 = pieces.iter().map(|p| p.text).sum();
        let whole = body_text(bytes);
        // Пробелы на стыках частей могут сосчитаться по-разному.
        assert!(
            sum.abs_diff(whole) <= pieces.len() as u64,
            "{sum} / {whole}"
        );
        for (k, piece) in pieces.iter().enumerate() {
            let own = body_text(&split.piece(bytes, k).unwrap());
            assert!(
                own.abs_diff(piece.text) <= 2,
                "часть {k}: {own} / {}",
                piece.text
            );
        }
        // «Книга» — 5 знаков, заголовок первой главы «Глава 0.» — в первой части.
        assert!(pieces[0].text > 5 + 8);
    }

    #[test]
    fn leaves_small_broken_and_flat_files() {
        assert!(analyze(b"<html><body><p>a</p><p>b</p></body></html>").is_none());
        let src = sample();
        let broken = src.replace("</div>\n<div id=\"end\">", "<div id=\"end\">");
        assert!(analyze(broken.as_bytes()).is_none(), "незакрытый элемент");
        let one = format!(
            "<html><body><p>{}</p></body></html>",
            "текст ".repeat(SPLIT_BYTES / 5)
        );
        assert!(analyze(one.as_bytes()).is_none(), "делить нечего");
        let (cp1251, _, _) = encoding_rs::WINDOWS_1251.encode(&src);
        assert!(analyze(&cp1251).is_none(), "не UTF-8");
    }

    #[test]
    fn splits_flat_body_with_bom() {
        let mut src = String::from("\u{feff}<html><head/><body>");
        for i in 0..2000 {
            src.push_str(&format!("<p>{} {i}</p>\n", "слово ".repeat(30)));
        }
        src.push_str("</body></html>");
        let split = analyze(src.as_bytes()).expect("файл делится");
        assert_eq!(split.info.container, [4]);
        let pieces = split.info.pieces.len();
        assert!(pieces >= 2);
        let piece = split.piece(src.as_bytes(), pieces - 1).unwrap();
        assert!(piece.starts_with(BOM));
        assert!(String::from_utf8(piece).unwrap().contains(" 1999</p>"));
    }
}

//! Lingvo DSL (.dsl, .dsl.dz): заголовки `#NAME`, `#INDEX_LANGUAGE`…, затем статьи — строки
//! заголовков с начала строки и тело с отступом. Кодировка — обычно UTF-16LE, бывает UTF-8 и старые
//! однобайтовые. В индекс идёт место тела статьи в несжатых данных: при поиске читается только оно.

use std::cell::Cell;
use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1251};
use flate2::read::MultiGzDecoder;

use crate::error::{Error, Result};

use super::dictzip;
use super::html::{escape_char, escape_into, valid_color, word_link};
use super::{AddWord, IndexProgress, Indexed};

/// Необязательных частей «(…)» в заголовке раскрывается не больше (2⁴ вариантов).
const MAX_OPTIONAL: usize = 4;
/// Строк между проверками отмены и отчётами о прогрессе.
const REPORT_LINES: u32 = 8192;

/// Кодировка по имени из индекса.
pub fn encoding(name: &str) -> &'static Encoding {
    Encoding::for_label(name.as_bytes()).unwrap_or(UTF_16LE)
}

/// Кодировка и длина BOM по началу файла.
fn detect(head: &[u8]) -> (&'static Encoding, usize) {
    if let Some((encoding, bom)) = Encoding::for_bom(head) {
        return (encoding, bom);
    }
    let pairs = head.len() / 2;
    if pairs > 0 {
        let le = head
            .chunks_exact(2)
            .filter(|p| p[0] != 0 && p[1] == 0)
            .count();
        let be = head
            .chunks_exact(2)
            .filter(|p| p[0] == 0 && p[1] != 0)
            .count();
        if le * 4 > pairs {
            return (UTF_16LE, 0);
        }
        if be * 4 > pairs {
            return (UTF_16BE, 0);
        }
    }
    match std::str::from_utf8(head) {
        Ok(_) => (UTF_8, 0),
        // Начало обрезано посреди знака — всё равно UTF-8.
        Err(e) if e.error_len().is_none() => (UTF_8, 0),
        Err(_) => (code_page(head).unwrap_or(WINDOWS_1251), 0),
    }
}

/// Кодировка однобайтового файла из заголовка `#SOURCE_CODE_PAGE` (или `#CODEPAGE`).
fn code_page(head: &[u8]) -> Option<&'static Encoding> {
    let text: String = head.iter().take(4096).map(|&b| b as char).collect();
    let line = text
        .lines()
        .find(|l| l.starts_with("#SOURCE_CODE_PAGE") || l.starts_with("#CODEPAGE"))?;
    let value = line
        .split_once(char::is_whitespace)?
        .1
        .trim()
        .trim_matches('"')
        .to_lowercase();
    let label = match value.as_str() {
        "latin" | "westerneuropean" => "windows-1252",
        "cyrillic" => "windows-1251",
        "easterneuropean" => "windows-1250",
        "greek" => "windows-1253",
        "turkish" => "windows-1254",
        "hebrew" => "windows-1255",
        "arabic" => "windows-1256",
        "baltic" => "windows-1257",
        "vietnamese" => "windows-1258",
        other => other,
    };
    Encoding::for_label(label.as_bytes())
}

/// Считает байты, прочитанные из файла (у сжатого — сжатые): по ним идёт прогресс.
struct Counting<R> {
    inner: R,
    read: Rc<Cell<u64>>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read.set(self.read.get() + n as u64);
        Ok(n)
    }
}

/// Строки файла с местами в данных; знак — 1 или 2 байта.
struct Lines<R> {
    input: R,
    buf: Vec<u8>,
    start: usize,
    end: usize,
    /// Сколько байт после `start` уже просмотрено в поисках перевода строки.
    scanned: usize,
    /// Место `buf[0]` в данных.
    base: u64,
    unit: usize,
    be: bool,
    eof: bool,
}

impl<R: Read> Lines<R> {
    fn new(input: R, unit: usize, be: bool) -> Self {
        Self {
            input,
            buf: vec![0; 1 << 20],
            start: 0,
            end: 0,
            scanned: 0,
            base: 0,
            unit,
            be,
            eof: false,
        }
    }

    fn is_char(&self, at: usize, c: u8) -> bool {
        match (self.unit, self.be) {
            (1, _) => self.buf[at] == c,
            (_, false) => self.buf[at] == c && self.buf[at + 1] == 0,
            (_, true) => self.buf[at] == 0 && self.buf[at + 1] == c,
        }
    }

    /// Следующая строка: её место в данных, место следующей строки и байты в `buf` без \r\n.
    fn next(&mut self) -> Result<Option<(u64, u64, Range<usize>)>> {
        loop {
            let mut i = self.start + self.scanned;
            while i + self.unit <= self.end {
                if self.is_char(i, b'\n') {
                    let mut line_end = i;
                    if line_end >= self.start + self.unit
                        && self.is_char(line_end - self.unit, b'\r')
                    {
                        line_end -= self.unit;
                    }
                    let line = self.start..line_end;
                    let pos = self.base + self.start as u64;
                    self.start = i + self.unit;
                    self.scanned = 0;
                    return Ok(Some((pos, self.base + self.start as u64, line)));
                }
                i += self.unit;
            }
            self.scanned = i - self.start;
            if self.eof {
                if self.start >= self.end {
                    return Ok(None);
                }
                let whole = self.end - (self.end - self.start) % self.unit;
                let line = self.start..whole;
                let pos = self.base + self.start as u64;
                self.start = self.end;
                return Ok(Some((pos, self.base + self.end as u64, line)));
            }
            if self.start > 0 {
                self.buf.copy_within(self.start..self.end, 0);
                self.base += self.start as u64;
                self.end -= self.start;
                self.start = 0;
            }
            if self.end == self.buf.len() {
                self.buf.resize(self.buf.len() * 2, 0);
            }
            let n = self.input.read(&mut self.buf[self.end..])?;
            self.eof = n == 0;
            self.end += n;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineKind {
    /// Пустая (или только комментарий).
    Empty,
    /// Строка заголовка статьи (или заголовок файла `#…`).
    Head,
    /// Строка тела статьи (с отступом); `sub` — подстатья «@ слово».
    Body { sub: bool },
}

/// Вид строки по её знакам; `in_comment` — внутри многострочного комментария {{…}}.
fn line_kind(line: &[u8], unit: usize, be: bool, in_comment: &mut bool) -> LineKind {
    let at = |k: usize| -> u16 {
        match (unit, be) {
            (1, _) => line[k] as u16,
            (_, false) => u16::from_le_bytes([line[k * 2], line[k * 2 + 1]]),
            (_, true) => u16::from_be_bytes([line[k * 2], line[k * 2 + 1]]),
        }
    };
    let n = line.len() / unit;
    let mut first: Option<u16> = None;
    let mut first_text: Option<u16> = None;
    let mut k = 0;
    while k < n {
        let c = at(k);
        if *in_comment {
            if c == u16::from(b'}') && k + 1 < n && at(k + 1) == u16::from(b'}') {
                *in_comment = false;
                k += 2;
            } else {
                k += 1;
            }
            continue;
        }
        if c == u16::from(b'{') && k + 1 < n && at(k + 1) == u16::from(b'{') {
            *in_comment = true;
            k += 2;
            continue;
        }
        if first.is_none() {
            first = Some(c);
        }
        if first_text.is_none() && c != u16::from(b' ') && c != u16::from(b'\t') && c != 0xFEFF {
            first_text = Some(c);
        }
        k += 1;
    }
    match (first, first_text) {
        (_, None) => LineKind::Empty,
        (Some(c), Some(t)) if c == u16::from(b' ') || c == u16::from(b'\t') => LineKind::Body {
            sub: t == u16::from(b'@'),
        },
        _ => LineKind::Head,
    }
}

/// Текст без комментариев {{…}}; `in_comment` — комментарий открыт до начала текста.
fn strip_comments(text: &str, in_comment: &mut bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        if *in_comment {
            match rest.find("}}") {
                Some(end) => {
                    rest = &rest[end + 2..];
                    *in_comment = false;
                }
                None => return out,
            }
        }
        match rest.find("{{") {
            Some(start) => {
                out.push_str(&rest[..start]);
                rest = &rest[start + 2..];
                *in_comment = true;
            }
            None => {
                out.push_str(rest);
                return out;
            }
        }
    }
}

/// Индексирует словарь: заголовки статей и подстатей → место тела статьи.
pub fn index(
    data: &Path,
    add: &mut AddWord,
    progress: &mut IndexProgress,
    cancel: &AtomicBool,
) -> Result<Indexed> {
    let file = File::open(data)?;
    let total = file.metadata()?.len().max(1);
    let read = Rc::new(Cell::new(0u64));
    let counted = Counting {
        inner: file,
        read: read.clone(),
    };
    let mut input: Box<dyn Read> = if dictzip::is_gzip(data)? {
        Box::new(MultiGzDecoder::new(BufReader::with_capacity(
            1 << 16,
            counted,
        )))
    } else {
        Box::new(counted)
    };
    let mut head = vec![0u8; 64 * 1024];
    let mut n = 0;
    while n < head.len() {
        match input.read(&mut head[n..])? {
            0 => break,
            k => n += k,
        }
    }
    head.truncate(n);
    let (encoding, bom) = detect(&head);
    let (unit, be) = match encoding {
        e if e == UTF_16LE => (2, false),
        e if e == UTF_16BE => (2, true),
        _ => (1, false),
    };
    let mut lines = Lines::new(Cursor::new(head).chain(input), unit, be);
    let mut info = Indexed {
        format: encoding.name().to_string(),
        ..Indexed::default()
    };
    let mut in_header = true;
    let mut in_comment = false;
    let mut heads: Vec<String> = Vec::new();
    let mut subs: Vec<String> = Vec::new();
    let mut body: Option<(u64, u64)> = None;
    let mut counter = 0u32;
    let mut flush = |heads: &mut Vec<String>,
                     subs: &mut Vec<String>,
                     body: &mut Option<(u64, u64)>,
                     entries: &mut u64|
     -> Result<()> {
        if let Some((start, end)) = body.take() {
            for head in heads.iter().chain(subs.iter()) {
                for variant in variants(head) {
                    add(&variant, None, start, end - start)?;
                }
            }
            *entries += 1;
        }
        heads.clear();
        subs.clear();
        Ok(())
    };
    while let Some((pos, next, range)) = lines.next()? {
        counter += 1;
        if counter.is_multiple_of(REPORT_LINES) {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            progress(read.get().min(total), total);
        }
        let mut line = &lines.buf[range];
        if pos == 0 {
            line = &line[bom.min(line.len())..];
        }
        let was_in_comment = in_comment;
        match line_kind(line, unit, be, &mut in_comment) {
            LineKind::Empty => {}
            LineKind::Head => {
                let mut state = was_in_comment;
                let text =
                    strip_comments(&encoding.decode_without_bom_handling(line).0, &mut state);
                let text = text.trim_start_matches('\u{feff}').trim();
                if in_header && text.starts_with('#') {
                    header(text, &mut info);
                    continue;
                }
                in_header = false;
                if body.is_some() {
                    flush(&mut heads, &mut subs, &mut body, &mut info.entries)?;
                }
                heads.push(text.to_string());
            }
            LineKind::Body { sub } => {
                if heads.is_empty() {
                    continue;
                }
                match body.as_mut() {
                    Some((_, end)) => *end = next,
                    None => body = Some((pos, next)),
                }
                if sub {
                    let mut state = was_in_comment;
                    let text =
                        strip_comments(&encoding.decode_without_bom_handling(line).0, &mut state);
                    let word = text.trim().trim_start_matches('@').trim();
                    if !word.is_empty() {
                        subs.push(word.to_string());
                    }
                }
            }
        }
    }
    flush(&mut heads, &mut subs, &mut body, &mut info.entries)?;
    progress(total, total);
    Ok(info)
}

/// Заголовок файла: `#NAME "Словарь"`.
fn header(line: &str, info: &mut Indexed) {
    let Some((key, value)) = line.split_once(char::is_whitespace) else {
        return;
    };
    let value = value.trim().trim_matches('"').trim().to_string();
    if value.is_empty() {
        return;
    }
    match key {
        "#NAME" => info.name = value,
        "#INDEX_LANGUAGE" => info.lang_from = Some(value),
        "#CONTENTS_LANGUAGE" => info.lang_to = Some(value),
        _ => {}
    }
}

/// Варианты заголовка для поиска: без неиндексируемых частей {…} и разметки, с необязательными
/// частями (…) и без них (сначала полный). `\\x` — сам знак x.
pub fn variants(head: &str) -> Vec<String> {
    // Части заголовка: (необязательная, текст).
    let mut parts: Vec<(bool, String)> = vec![(false, String::new())];
    let mut braces = 0usize;
    let mut optional = false;
    let mut chars = head.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next()
                    && braces == 0
                {
                    parts.last_mut().expect("есть часть").1.push(next);
                }
            }
            '{' => braces += 1,
            '}' => braces = braces.saturating_sub(1),
            _ if braces > 0 => {}
            '[' => {
                for c in chars.by_ref() {
                    if c == ']' {
                        break;
                    }
                }
            }
            '(' if !optional => {
                optional = true;
                parts.push((true, String::new()));
            }
            ')' if optional => {
                optional = false;
                parts.push((false, String::new()));
            }
            c => parts.last_mut().expect("есть часть").1.push(c),
        }
    }
    let optional_count = parts.iter().filter(|(o, s)| *o && !s.is_empty()).count();
    let mut out: Vec<String> = Vec::new();
    let combos = if optional_count > MAX_OPTIONAL {
        1
    } else {
        1usize << optional_count
    };
    for mask in 0..combos {
        let mut text = String::new();
        let mut bit = 0;
        for (is_optional, part) in &parts {
            if *is_optional && !part.is_empty() {
                // Бит 1 — часть выброшена: маска 0 — полный вариант.
                let skip = mask & (1 << bit) != 0;
                bit += 1;
                if skip {
                    continue;
                }
            }
            text.push_str(part);
        }
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() && !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

/// Открытый тег разметки: HTML начала и конца (теги закрываются в конце каждой строки
/// и открываются заново в следующей: строка — свой блок).
struct Open {
    name: String,
    start: String,
    end: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Collect {
    /// [ref]слово[/ref] и <<слово>> — ссылка на слово.
    Ref,
    Link,
    /// [url]…[/url] — адрес, показывается текстом.
    Url,
    /// [s]файл[/s] — звук или картинка, в первой версии не показываются.
    Media,
}

/// Тело статьи → HTML. `headword` подставляется вместо «~».
pub fn article_html(bytes: &[u8], encoding: &'static Encoding, headword: &str) -> String {
    let text = encoding.decode_without_bom_handling(bytes).0;
    let mut out = String::with_capacity(text.len() + text.len() / 2);
    let mut in_comment = false;
    let mut open: Vec<Open> = Vec::new();
    for line in text.split('\n') {
        let line = strip_comments(line.trim_end_matches('\r'), &mut in_comment);
        let line = line.trim_start_matches(['\u{feff}', ' ', '\t']);
        if line.trim().is_empty() {
            continue;
        }
        if let Some(sub) = line.strip_prefix('@') {
            let sub = sub.trim();
            if !sub.is_empty() {
                out.push_str("<div class=\"sub\"><b>");
                inline(sub, headword, &mut out, &mut Vec::new());
                out.push_str("</b></div>");
            }
            continue;
        }
        let (margin, rest) = margin(line);
        out.push_str("<div class=\"m");
        out.push(char::from(b'0' + margin));
        out.push_str("\">");
        inline(rest, headword, &mut out, &mut open);
        out.push_str("</div>");
    }
    out
}

/// Отступ строки из [m1]…[m9] в начале ([m] — 1, без тега — 0).
fn margin(line: &str) -> (u8, &str) {
    let Some(rest) = line.strip_prefix("[m") else {
        return (0, line);
    };
    if let Some(rest) = rest.strip_prefix(']') {
        return (1, rest);
    }
    let mut chars = rest.chars();
    match (chars.next(), chars.next()) {
        (Some(d @ '0'..='9'), Some(']')) => (d as u8 - b'0', &rest[2..]),
        _ => (0, line),
    }
}

/// HTML тега DSL: начало и конец (None — тег не показывается).
fn tag_html(name: &str, arg: &str) -> Option<(String, &'static str)> {
    let simple = |tag: &str, end: &'static str| Some((format!("<{tag}>"), end));
    let class = |class: &str| Some((format!("<span class=\"{class}\">"), "</span>"));
    match name {
        "b" => simple("b", "</b>"),
        "i" => simple("i", "</i>"),
        "u" => simple("u", "</u>"),
        "sup" => simple("sup", "</sup>"),
        "sub" => simple("sub", "</sub>"),
        "c" => {
            let color = arg.trim();
            if valid_color(color) {
                Some((format!("<font color=\"{color}\">"), "</font>"))
            } else {
                Some(("<font class=\"c\">".into(), "</font>"))
            }
        }
        "ex" => class("ex"),
        "com" => class("com"),
        "trn" | "trn1" | "!trn" => class("trn"),
        "p" => class("p"),
        "*" => class("opt"),
        "t" => class("t"),
        "lang" => class("lang"),
        _ => None,
    }
}

fn push_headword(headword: &str, invert: bool, out: &mut String) {
    if !invert {
        escape_into(headword, out);
        return;
    }
    let mut chars = headword.chars();
    if let Some(first) = chars.next() {
        if first.is_uppercase() {
            first.to_lowercase().for_each(|c| escape_char(c, out));
        } else {
            first.to_uppercase().for_each(|c| escape_char(c, out));
        }
        escape_into(chars.as_str(), out);
    }
}

/// Строка тела статьи → HTML; `open` — теги, открытые в прошлых строках.
fn inline(text: &str, headword: &str, out: &mut String, open: &mut Vec<Open>) {
    for tag in open.iter() {
        out.push_str(&tag.start);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut collect: Option<(Collect, String)> = None;
    let finish = |collect: &mut Option<(Collect, String)>, out: &mut String| {
        if let Some((kind, text)) = collect.take() {
            let text = text.trim();
            match kind {
                Collect::Ref | Collect::Link if !text.is_empty() => word_link(text, text, out),
                Collect::Url => {
                    out.push_str("<span class=\"url\">");
                    escape_into(text, out);
                    out.push_str("</span>");
                }
                _ => {}
            }
        }
    };
    // Знак текста: в собираемую ссылку или в HTML.
    fn literal(c: char, collect: &mut Option<(Collect, String)>, out: &mut String) {
        match collect.as_mut() {
            Some((_, text)) => text.push(c),
            None => escape_char(c, out),
        }
    }
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\\' if next.is_some() => {
                literal(next.expect("есть"), &mut collect, out);
                i += 2;
                continue;
            }
            '[' => {
                if let Some(len) = chars[i + 1..].iter().position(|&c| c == ']') {
                    let tag: String = chars[i + 1..i + 1 + len].iter().collect();
                    i += len + 2;
                    let closing = tag.starts_with('/');
                    let tag = tag.trim_start_matches('/');
                    let (name, arg) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
                    if let Some((kind, _)) = collect {
                        let ends = match kind {
                            Collect::Ref => name == "ref",
                            Collect::Url => name == "url",
                            Collect::Media => name == "s" || name == "video",
                            Collect::Link => false,
                        };
                        if closing && ends {
                            finish(&mut collect, out);
                        }
                        continue;
                    }
                    match (closing, name) {
                        (false, "ref") => collect = Some((Collect::Ref, String::new())),
                        (false, "url") => collect = Some((Collect::Url, String::new())),
                        (false, "s" | "video") => collect = Some((Collect::Media, String::new())),
                        (false, "'") => open.push(Open {
                            name: "'".into(),
                            start: String::new(),
                            end: "",
                        }),
                        (true, "'") => {
                            if close(open, "'", out) {
                                out.push('\u{301}');
                            }
                        }
                        (false, _) => {
                            if let Some((start, end)) = tag_html(name, arg) {
                                out.push_str(&start);
                                open.push(Open {
                                    name: name.to_string(),
                                    start,
                                    end,
                                });
                            }
                        }
                        (true, _) => {
                            close(open, name, out);
                        }
                    }
                    continue;
                }
                literal('[', &mut collect, out);
            }
            '<' if next == Some('<') && collect.is_none() => {
                collect = Some((Collect::Link, String::new()));
                i += 2;
                continue;
            }
            '>' if next == Some('>') && matches!(collect, Some((Collect::Link, _))) => {
                finish(&mut collect, out);
                i += 2;
                continue;
            }
            '^' if next == Some('~') => {
                match collect.as_mut() {
                    Some((_, text)) => text.push_str(headword),
                    None => push_headword(headword, true, out),
                }
                i += 2;
                continue;
            }
            '~' => match collect.as_mut() {
                Some((_, text)) => text.push_str(headword),
                None => push_headword(headword, false, out),
            },
            c => literal(c, &mut collect, out),
        }
        i += 1;
    }
    finish(&mut collect, out);
    for tag in open.iter().rev() {
        out.push_str(tag.end);
    }
}

/// Закрывает тег `name` (и открытые после него, которые открываются снова). false — не был открыт.
fn close(open: &mut Vec<Open>, name: &str, out: &mut String) -> bool {
    let Some(at) = open.iter().rposition(|t| t.name == name) else {
        return false;
    };
    let above = open.split_off(at + 1);
    for tag in above.iter().rev() {
        out.push_str(tag.end);
    }
    let tag = open.pop().expect("тег найден");
    out.push_str(tag.end);
    for tag in &above {
        out.push_str(&tag.start);
    }
    open.extend(above);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_expand_optional_and_drop_unsorted() {
        assert_eq!(variants("abbreviate(d)"), ["abbreviated", "abbreviate"]);
        assert_eq!(variants("go{ (went, gone)}"), ["go"]);
        assert_eq!(variants("make (up)"), ["make up", "make"]);
        assert_eq!(variants("a\\(b\\)"), ["a(b)"]);
        assert_eq!(variants("{[i]}x{[/i]}word"), ["xword"]);
        assert_eq!(variants("word{ (sl.)}"), ["word"]);
    }

    #[test]
    fn markup_to_html() {
        let html = article_html(
            "\t[m1][b]1.[/b] [trn]книга[/trn][/m]\n\t[m2][ex][lang id=1033]a ~ of[/lang] — [ref]volume[/ref][/ex][/m]\n"
                .as_bytes(),
            UTF_8,
            "book",
        );
        assert_eq!(
            html,
            "<div class=\"m1\"><b>1.</b> <span class=\"trn\">книга</span></div>\
             <div class=\"m2\"><span class=\"ex\"><span class=\"lang\">a book of</span> — \
             <a href=\"bword://volume\">volume</a></span></div>"
        );
    }

    #[test]
    fn comments_and_stress() {
        let mut state = false;
        assert_eq!(strip_comments("a {{x}} b {{y", &mut state), "a  b ");
        assert!(state);
        assert_eq!(strip_comments("z}} c", &mut state), " c");
        let html = article_html("\tкни[']г[/']а <<том>>".as_bytes(), UTF_8, "x");
        assert_eq!(
            html,
            "<div class=\"m0\">книг\u{301}а <a href=\"bword://том\">том</a></div>"
        );
    }
}

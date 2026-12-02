//! HTML статей: экранирование и XDXF (разметка статей StarDict вида «x»).
//!
//! HTML отсюда — не окончательный: читалка пропускает его через свой список разрешённых тегов.

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::formats::xml::{attr, local_name, push_ref};

pub fn escape_char(c: char, out: &mut String) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        c => out.push(c),
    }
}

pub fn escape_into(text: &str, out: &mut String) {
    for c in text.chars() {
        escape_char(c, out);
    }
}

/// Текст с переводами строк (`<br>`).
pub fn text_with_breaks(text: &str, out: &mut String) {
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push_str("<br>");
        }
        escape_into(line.trim_end_matches('\r'), out);
    }
}

/// Цвет из словаря: имя (`darkblue`) или #rrggbb.
pub fn valid_color(color: &str) -> bool {
    !color.is_empty()
        && color.len() <= 24
        && color.chars().all(|c| c.is_ascii_alphanumeric() || c == '#')
}

/// Ссылка на другое слово словаря.
pub fn word_link(target: &str, label: &str, out: &mut String) {
    out.push_str("<a href=\"bword://");
    escape_into(target.trim(), out);
    out.push_str("\">");
    escape_into(label, out);
    out.push_str("</a>");
}

/// XDXF → HTML: теги XDXF — в классы, ссылки `<kref>` — в ссылки на слова.
pub fn xdxf(text: &str, out: &mut String) {
    let mut reader = Reader::from_str(text);
    reader.config_mut().check_end_names = false;
    let mut stack: Vec<&'static str> = Vec::new();
    // Текст внутри <kref>: ссылка строится по нему.
    let mut kref: Option<String> = None;
    while let Ok(event) = reader.read_event() {
        match &event {
            Event::Start(e) => {
                let name = local_name(e).to_ascii_lowercase();
                if name == "kref" {
                    kref = Some(String::new());
                    stack.push("");
                    continue;
                }
                let (open, close) = match name.as_str() {
                    "k" => ("<b class=\"k\">".to_string(), "</b>"),
                    "b" | "i" | "u" | "sup" | "sub" | "big" | "small" => {
                        (format!("<{name}>"), close_tag(&name))
                    }
                    "tr" => ("<span class=\"t\">[".to_string(), "]</span>"),
                    "abr" | "abbr" | "gr" | "pos" => ("<span class=\"p\">".to_string(), "</span>"),
                    "ex" => ("<span class=\"ex\">".to_string(), "</span>"),
                    "co" => ("<span class=\"com\">".to_string(), "</span>"),
                    "dtrn" => ("<span class=\"trn\">".to_string(), "</span>"),
                    "c" => match attr(e, "c").filter(|c| valid_color(c)) {
                        Some(color) => (format!("<font color=\"{color}\">"), "</font>"),
                        None => ("<font class=\"c\">".to_string(), "</font>"),
                    },
                    "blockquote" | "def" => ("<div class=\"m1\">".to_string(), "</div>"),
                    "ar" => ("<div>".to_string(), "</div>"),
                    _ => ("<span>".to_string(), "</span>"),
                };
                out.push_str(&open);
                stack.push(close);
            }
            Event::End(_) => {
                if let Some(close) = stack.pop() {
                    if close.is_empty() {
                        if let Some(target) = kref.take() {
                            word_link(&target, &target, out);
                        }
                    } else {
                        out.push_str(close);
                    }
                }
            }
            Event::Empty(e) => {
                if local_name(e).eq_ignore_ascii_case("br") {
                    out.push_str("<br>");
                }
            }
            Event::Text(t) => {
                let text = t.xml10_content();
                match kref.as_mut() {
                    Some(target) => target.push_str(&text),
                    None => text_with_breaks(&text, out),
                }
            }
            Event::GeneralRef(r) => {
                let mut text = String::new();
                push_ref(&mut text, r);
                match kref.as_mut() {
                    Some(target) => target.push_str(&text),
                    None => escape_into(&text, out),
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    while let Some(close) = stack.pop() {
        out.push_str(close);
    }
}

fn close_tag(name: &str) -> &'static str {
    match name {
        "b" => "</b>",
        "i" => "</i>",
        "u" => "</u>",
        "sup" => "</sup>",
        "sub" => "</sub>",
        "big" => "</big>",
        _ => "</small>",
    }
}

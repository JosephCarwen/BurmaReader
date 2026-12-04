//! Работа с текстом метаданных: пробелы, HTML-описания.

/// Схлопывает пробельные символы и обрезает края.
pub fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for word in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// То же, что `clean`, но пустая строка превращается в `None`.
pub fn non_empty(s: &str) -> Option<String> {
    let c = clean(s);
    (!c.is_empty()).then_some(c)
}

const BLOCK_TAGS: &[&str] = &[
    "p",
    "div",
    "br",
    "li",
    "ul",
    "ol",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "tr",
    "blockquote",
    "section",
    "table",
    "hr",
    "dd",
    "dt",
];

/// Оформление внутри слова: тег не разделяет слова («<b>Ж</b>ирный»).
const INLINE_TAGS: &[&str] = &[
    "a", "abbr", "b", "big", "cite", "code", "em", "font", "i", "q", "s", "small", "span",
    "strike", "strong", "sub", "sup", "u",
];

/// HTML-фрагмент (описание книги) → простой текст; абзацы разделены пустой строкой.
pub fn html_to_text(html: &str) -> String {
    let mut raw = String::with_capacity(html.len());
    let mut rest = html;
    let mut skip_until: Option<&str> = None;
    while let Some(lt) = rest.find('<') {
        if skip_until.is_none() {
            raw.push_str(&decode_entities(&rest[..lt]));
        }
        let after = &rest[lt + 1..];
        let Some(gt) = after.find('>') else {
            rest = "";
            break;
        };
        let tag = after[..gt].trim();
        rest = &after[gt + 1..];
        let closing = tag.starts_with('/');
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        if let Some(until) = skip_until {
            if closing && name == until {
                skip_until = None;
            }
            continue;
        }
        if !closing && (name == "script" || name == "style") {
            skip_until = Some(if name == "script" { "script" } else { "style" });
            continue;
        }
        if BLOCK_TAGS.contains(&name.as_str()) {
            raw.push('\n');
        } else if !INLINE_TAGS.contains(&name.as_str()) {
            raw.push(' ');
        }
    }
    if skip_until.is_none() {
        raw.push_str(&decode_entities(rest));
    }
    let paragraphs: Vec<String> = raw
        .split('\n')
        .map(clean)
        .filter(|p| !p.is_empty())
        .collect();
    paragraphs.join("\n\n")
}

/// Раскрывает HTML-сущности: числовые и самые частые именованные.
pub fn decode_entities(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('&') {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let end = after.find(';').filter(|&e| e <= 10);
        let decoded = end.and_then(|e| decode_entity(&after[..e]).map(|c| (c, e)));
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &after[e + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.into()
}

pub(crate) fn decode_entity(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        return char::from_u32(code).filter(|&c| c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "mdash" => '—',
        "ndash" => '–',
        "laquo" => '«',
        "raquo" => '»',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "bdquo" => '„',
        "copy" => '©',
        "shy" => '\u{ad}',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_whitespace() {
        assert_eq!(clean("  a \n\t b  "), "a b");
        assert_eq!(non_empty(" \n "), None);
    }

    #[test]
    fn converts_html() {
        let html = "<p>Первый&nbsp;абзац &mdash; тут.</p><p>Второй <b>жирный</b><br/>строка</p><script>x()</script>";
        // Неразрывный пробел нормализуется в обычный.
        assert_eq!(
            html_to_text(html),
            "Первый абзац — тут.\n\nВторой жирный\n\nстрока"
        );
    }

    #[test]
    fn inline_tags_do_not_split_words() {
        assert_eq!(
            html_to_text("<b>Ж</b>ирный <i>курсив</i>."),
            "Жирный курсив."
        );
        assert_eq!(html_to_text("ячейка<td>ячейка"), "ячейка ячейка");
    }

    #[test]
    fn keeps_plain_text_and_lone_ampersands() {
        assert_eq!(html_to_text("Tom & Jerry &#1041;"), "Tom & Jerry Б");
    }
}

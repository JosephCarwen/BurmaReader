//! Оформление из CSS книги для форматов без стилей (FB2): какие классы делают текст курсивом,
//! жирным, зачёркнутым, верхним или нижним индексом. Селекторы — только `.класс` и
//! `элемент.класс`; правила внутри @media и прочих @-блоков не читаются.

use std::collections::HashMap;

use super::tree::Element;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub italic: bool,
    pub bold: bool,
    pub strike: bool,
    pub sup: bool,
    pub sub: bool,
}

impl Style {
    fn merge(&mut self, other: Style) {
        self.italic |= other.italic;
        self.bold |= other.bold;
        self.strike |= other.strike;
        self.sup |= other.sup;
        self.sub |= other.sub;
    }
}

#[derive(Debug, Default)]
pub struct Sheet {
    /// Класс → (элемент или None для любого, оформление).
    rules: HashMap<String, Vec<(Option<String>, Style)>>,
}

impl Sheet {
    pub fn parse(css: &str) -> Self {
        let mut sheet = Self::default();
        let css = strip_comments(css);
        let mut rest = css.as_str();
        while let Some(open) = rest.find('{') {
            let selectors = rest[..open].trim();
            let Some(close) = block_end(&rest[open..]) else {
                break;
            };
            let body = &rest[open + 1..open + close];
            rest = &rest[open + close + 1..];
            // @-правила: @media, @font-face, @page… (а @import и @namespace — до «;»).
            let selectors = selectors.rsplit(';').next().unwrap_or("").trim();
            if selectors.starts_with('@') {
                continue;
            }
            let style = declarations(body);
            if style == Style::default() {
                continue;
            }
            for selector in selectors.split(',') {
                if let Some((tag, class)) = simple_selector(selector.trim()) {
                    sheet.rules.entry(class).or_default().push((tag, style));
                }
            }
        }
        sheet
    }

    /// Оформление элемента: правила его классов и атрибут style.
    pub fn style(&self, el: &Element) -> Style {
        let mut style = Style::default();
        if !self.rules.is_empty()
            && let Some(classes) = el.attr("class")
        {
            for class in classes.split_ascii_whitespace() {
                for (tag, s) in self.rules.get(class).into_iter().flatten() {
                    if tag.as_deref().is_none_or(|t| t == el.name) {
                        style.merge(*s);
                    }
                }
            }
        }
        if let Some(inline) = el.attr("style") {
            style.merge(declarations(inline));
        }
        style
    }
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start + 2..]
            .find("*/")
            .map_or("", |end| &rest[start + 2 + end + 2..]);
    }
    out.push_str(rest);
    out
}

/// Конец блока, начатого `{` в начале строки: номер закрывающей `}` (с учётом вложенных).
fn block_end(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// `.класс` или `элемент.класс` → (элемент, класс).
fn simple_selector(s: &str) -> Option<(Option<String>, String)> {
    let (tag, class) = s.split_once('.')?;
    let valid = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    };
    if !valid(class) || !(tag.is_empty() || valid(tag)) {
        return None;
    }
    let tag = (!tag.is_empty()).then(|| tag.to_ascii_lowercase());
    Some((tag, class.to_string()))
}

/// Объявления CSS (`font-style: italic; …`) → оформление.
fn declarations(body: &str) -> Style {
    let mut style = Style::default();
    for declaration in body.split(';') {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        let value = value.replace("!important", "").trim().to_ascii_lowercase();
        match property.as_str() {
            "font-style" => style.italic |= value == "italic" || value == "oblique",
            "font-weight" => {
                style.bold |= value == "bold"
                    || value == "bolder"
                    || value.parse::<u32>().is_ok_and(|w| w >= 600);
            }
            "text-decoration" | "text-decoration-line" => {
                style.strike |= value.contains("line-through");
            }
            "vertical-align" => {
                style.sup |= value == "super";
                style.sub |= value == "sub";
            }
            "font" => {
                let words: Vec<&str> = value.split_whitespace().collect();
                style.italic |= words.contains(&"italic") || words.contains(&"oblique");
                style.bold |= words.contains(&"bold");
            }
            _ => {}
        }
    }
    style
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_class_rules_and_inline_styles() {
        let sheet = Sheet::parse(
            "@import url(x.css);\n/* .no { font-style: italic } */\n\
             @media print { .p { font-weight: bold } }\n\
             .it, span.b2 { font-style: italic } p.b2 { font-weight: 700 !important }\n\
             .del { text-decoration: underline line-through } .up { vertical-align: super; font-size: 70% }\n\
             div p.deep { font-style: italic } .plain { color: red }",
        );
        let el = |name: &str, class: &str| {
            let mut e = Element::new(name);
            e.set_attr("class", class);
            e
        };
        assert!(sheet.style(&el("span", "x it")).italic);
        assert!(sheet.style(&el("span", "b2")).italic);
        assert!(!sheet.style(&el("span", "b2")).bold);
        assert!(sheet.style(&el("p", "b2")).bold);
        assert!(!sheet.style(&el("p", "p")).bold, "правило из @media");
        assert!(!sheet.style(&el("p", "no")).italic, "правило в комментарии");
        assert!(!sheet.style(&el("p", "deep")).italic, "сложный селектор");
        assert!(sheet.style(&el("span", "del")).strike);
        assert!(sheet.style(&el("span", "up")).sup);
        assert_eq!(sheet.style(&el("span", "plain")), Style::default());
        let mut inline = Element::new("span");
        inline.set_attr("style", "font-weight:bold;font-style:normal");
        assert_eq!(
            sheet.style(&inline),
            Style {
                bold: true,
                ..Style::default()
            }
        );
    }
}

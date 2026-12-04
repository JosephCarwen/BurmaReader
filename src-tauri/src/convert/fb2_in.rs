//! Вход FB2 и FB2.ZIP: разметка читалки (formats::fb2_html — та же, что видит читатель)
//! → `Book`. Разделы, оглавление и сноски уже разложены там; здесь — картинки, якоря
//! оглавления и id.

use std::collections::{HashMap, HashSet};

use super::tree::{self, Element, Node};
use super::{Book, Images, Kind, Section, TocItem};
use crate::error::Result;
use crate::formats::epub::percent_decode;
use crate::formats::fb2_html::{self, TocEntry};

/// Адрес книги для fb2_html: картинки получают адреса `burma-convert:/~b/<id>`.
const BASE: &str = "burma-convert:";

pub fn read(bytes: &[u8]) -> Result<Book> {
    let fb2 = fb2_html::convert(bytes, BASE)?;
    let prefix = format!("{BASE}/~b/");
    let mut images = Images::default();
    let mut sections = Vec::with_capacity(fb2.sections.len());
    // Якоря оглавления по разделам: data-foliate-id → id.
    let mut anchors: Vec<HashMap<String, String>> = Vec::with_capacity(fb2.sections.len());
    for (index, (html, info)) in fb2.sections.iter().zip(&fb2.manifest.sections).enumerate() {
        let mut body = tree::parse(html)
            .take("body")
            .unwrap_or_else(|| Element::new("body"));
        let mut found = HashMap::new();
        tree::retain(&mut body, &mut |el| {
            if let Some(n) = el.remove_attr("data-foliate-id") {
                let id = match el.attr("id") {
                    Some(id) => id.to_string(),
                    None => {
                        let id = format!("toc-{index}-{n}");
                        el.set_attr("id", &id);
                        id
                    }
                };
                found.insert(n, id);
            }
            if el.name != "img" {
                return true;
            }
            // Картинки по адресу из интернета не скачиваются.
            let Some(id) = el
                .attr("src")
                .and_then(|src| src.strip_prefix(&prefix))
                .map(percent_decode)
            else {
                return false;
            };
            let binaries = &fb2.binaries;
            match images.add(&format!("#{id}"), || {
                binaries.get(&id).map(|b| b.data.clone())
            }) {
                Some(name) => {
                    el.set_attr("src", &name);
                    true
                }
                None => false,
            }
        });
        anchors.push(found);
        sections.push(Section {
            body,
            kind: if info.linear { Kind::Text } else { Kind::Notes },
            linear: info.linear,
        });
    }

    // id, которых нет в разметке (раздел без своего текста ведёт к первому подразделу), — пустой
    // span в начале раздела, куда ведёт ссылка.
    let mut present = HashSet::new();
    for s in &sections {
        s.body.walk(&mut |el| {
            if let Some(id) = el.attr("id") {
                present.insert(id.to_string());
            }
        });
    }
    let mut missing: Vec<(&String, &usize)> = fb2
        .manifest
        .ids
        .iter()
        .filter(|(id, _)| !present.contains(*id))
        .collect();
    missing.sort();
    for (id, &k) in missing.into_iter().rev() {
        if let Some(s) = sections.get_mut(k) {
            let mut span = Element::new("span");
            span.set_attr("id", id);
            s.body.children.insert(0, Node::Element(span));
        }
    }

    // Повторы id (в FB2 бывают): ссылки ведут к первому.
    let mut seen: HashSet<String> = HashSet::new();
    for s in &mut sections {
        s.body.walk_mut(&mut |el| {
            let Some(id) = el.attr("id").map(str::to_string) else {
                return;
            };
            if seen.insert(id.clone()) {
                return;
            }
            let fresh = (2..)
                .map(|n| format!("{id}-{n}"))
                .find(|c| !seen.contains(c))
                .expect("свободный id найдётся");
            seen.insert(fresh.clone());
            el.set_attr("id", &fresh);
        });
    }

    Ok(Book {
        title: None,
        language: fb2.manifest.language,
        toc: toc(&fb2.manifest.toc, &anchors),
        sections,
        images: images.list,
        css: fb2_html::STYLE.to_string(),
    })
}

/// Оглавление fb2_html («раздел» или «раздел#якорь») → пункты с id.
fn toc(entries: &[TocEntry], anchors: &[HashMap<String, String>]) -> Vec<TocItem> {
    let mut out = Vec::new();
    for entry in entries {
        let (section, anchor) = match entry.href.split_once('#') {
            Some((section, anchor)) => (section, Some(anchor)),
            None => (entry.href.as_str(), None),
        };
        let children = toc(&entry.subitems, anchors);
        match section.parse::<usize>().ok().filter(|&s| s < anchors.len()) {
            Some(section) => out.push(TocItem {
                label: entry.label.clone(),
                section,
                id: anchor.and_then(|a| anchors[section].get(a).cloned()),
                children,
            }),
            None => out.extend(children),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FB2: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
<description><title-info><lang>ru</lang></title-info></description>
<body><section id="part"><title><p>Часть</p></title>
<section id="c1"><title><p>Глава 1</p></title><p id="dup">Текст<a l:href="#n1" type="note">1</a></p><image l:href="#pic.png"/><image l:href="#nope.jpg"/></section>
<section><title><p>Глава 2</p></title><p id="dup">Ещё</p></section></section></body>
<body name="notes"><title><p>Примечания</p></title><section id="n1"><title><p>1</p></title><p>Сноска</p></section></body>
<binary id="pic.png" content-type="image/png">iVBORw0KGgo=</binary>
</FictionBook>"##;

    #[test]
    fn reads_reader_markup() {
        let book = read(FB2.as_bytes()).unwrap();
        assert_eq!(book.language.as_deref(), Some("ru"));
        assert_eq!(book.sections.len(), 2, "часть целиком и примечания");
        assert_eq!(book.sections[1].kind, Kind::Notes);
        assert!(!book.sections[1].linear);
        assert_eq!(book.images.len(), 1);
        assert_eq!(book.images[0].name, "pic.png");
        let mut html = String::new();
        tree::write_xhtml(&mut html, &book.sections[0].body);
        assert!(html.contains(r#"<img src="pic.png"/>"#), "{html}");
        assert!(!html.contains("nope"), "картинки без данных нет: {html}");
        assert!(html.contains(r#"id="dup-2""#), "повтор id: {html}");
        assert!(!html.contains("data-foliate-id"), "{html}");
        let part = &book.toc[0];
        assert_eq!(
            (part.label.as_str(), part.section, part.id.as_deref()),
            ("Часть", 0, None)
        );
        let ch2 = &part.children[1];
        assert_eq!(ch2.label, "Глава 2");
        let id = ch2.id.as_deref().unwrap();
        assert!(
            html.contains(&format!(r#"<header class="title" id="{id}">"#)),
            "{html}"
        );
        assert_eq!(book.toc[1].label, "Примечания");
        assert_eq!(book.toc[1].section, 1);
    }
}

//! Вход EPUB: OPF, порядок чтения (spine), оглавление (nav, иначе NCX), картинки и стили
//! → `Book`. id документов становятся уникальными во всей книге, ссылки между файлами —
//! ссылками `#id`.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use base64::Engine;
use zip::ZipArchive;

use super::tree::{self, Element};
use super::{Book, Images, Kind, Section, TocItem};
use crate::error::{Error, Result};
use crate::formats::{MAX_COVER_BYTES, epub, xml};
use crate::text;

const MAX_XML_BYTES: u64 = 8 << 20;
/// Документ книги больше этого пропускается.
const MAX_DOC_BYTES: u64 = 32 << 20;

/// Элементы, которые выходам не нужны: сценарии, стили, мультимедиа, формы.
const DROP: [&str; 18] = [
    "script", "style", "link", "meta", "title", "head", "noscript", "template", "object", "embed",
    "iframe", "audio", "video", "canvas", "input", "button", "select", "textarea",
];

/// `epub:type` и `role` сносок и разделов со сносками.
const NOTES_TYPES: [&str; 11] = [
    "footnotes",
    "endnotes",
    "rearnotes",
    "footnote",
    "endnote",
    "rearnote",
    "note",
    "doc-footnote",
    "doc-endnote",
    "doc-endnotes",
    "doc-footnotes",
];

#[derive(Debug, Default)]
struct Item {
    path: String,
    media_type: String,
    properties: String,
}

#[derive(Debug, Default)]
struct Opf {
    items: HashMap<String, Item>,
    /// (id пункта манифеста, linear).
    spine: Vec<(String, bool)>,
    toc_id: Option<String>,
    title: Option<String>,
    language: Option<String>,
    /// Страница обложки из `<guide>`.
    guide_cover: Option<String>,
}

fn parse_opf(text: &str, base: &str) -> Opf {
    let root = tree::parse(text);
    let mut opf = Opf::default();
    let Some(package) = root.find("package") else {
        return opf;
    };
    let first_text =
        |parent: &Element, name: &str| parent.find(name).and_then(|e| text::non_empty(&e.text()));
    if let Some(metadata) = package.find("metadata") {
        opf.title = first_text(metadata, "title");
        opf.language = first_text(metadata, "language");
    }
    if let Some(manifest) = package.find("manifest") {
        for item in manifest.elements().filter(|e| e.name == "item") {
            let (Some(id), Some(href)) = (item.attr("id"), item.attr("href")) else {
                continue;
            };
            opf.items.insert(
                id.to_string(),
                Item {
                    path: epub::resolve(base, href),
                    media_type: item.attr("media-type").unwrap_or("").to_ascii_lowercase(),
                    properties: item.attr("properties").unwrap_or("").to_string(),
                },
            );
        }
    }
    if let Some(spine) = package.find("spine") {
        opf.toc_id = spine.attr("toc").map(str::to_string);
        for itemref in spine.elements().filter(|e| e.name == "itemref") {
            if let Some(idref) = itemref.attr("idref") {
                let linear = itemref.attr("linear").map(str::trim) != Some("no");
                opf.spine.push((idref.to_string(), linear));
            }
        }
    }
    if let Some(guide) = package.find("guide") {
        opf.guide_cover = guide
            .elements()
            .find(|r| {
                r.name == "reference"
                    && r.attr("type")
                        .is_some_and(|t| t.eq_ignore_ascii_case("cover"))
            })
            .and_then(|r| r.attr("href"))
            .map(|href| epub::resolve(base, href));
    }
    opf
}

fn is_html(item: &Item) -> bool {
    let path = item.path.to_lowercase();
    item.media_type.contains("html")
        || path.ends_with(".xhtml")
        || path.ends_with(".html")
        || path.ends_with(".htm")
}

struct Doc {
    path: String,
    body: Element,
    linear: bool,
}

/// Чтение архива: картинки и стили собираются по мере разбора документов.
struct Reader<'z, R> {
    zip: &'z mut ZipArchive<R>,
    images: Images,
    css: String,
    css_loaded: HashSet<String>,
}

impl<R: Read + Seek> Reader<'_, R> {
    fn document(&mut self, path: &str) -> Option<Element> {
        let bytes = epub::read_entry(self.zip, path, MAX_DOC_BYTES).ok()??;
        let root = tree::parse_html(&xml::decode(&bytes));
        drop(bytes);
        let dir = epub::parent(path);
        if let Some(head) = root.find("head") {
            self.styles(head, dir);
        }
        let mut body = if root.find("body").is_some() {
            root.take("body")?
        } else {
            // Документ без body (так бывает у неряшливых книг): всё содержимое html.
            let mut html = root.take("html")?;
            html.name = "body".into();
            html.attrs.clear();
            html
        };
        self.clean(&mut body, dir);
        Some(body)
    }

    fn styles(&mut self, head: &Element, dir: &str) {
        for el in head.elements() {
            match el.name.as_str() {
                "link" if el.has_word("rel", "stylesheet") => {
                    let Some(href) = el.attr("href") else {
                        continue;
                    };
                    let path = epub::resolve(dir, href);
                    if self.css_loaded.insert(path.clone())
                        && let Ok(Some(bytes)) = epub::read_entry(self.zip, &path, MAX_XML_BYTES)
                    {
                        self.css.push_str(&String::from_utf8_lossy(&bytes));
                        self.css.push('\n');
                    }
                }
                "style" => {
                    self.css.push_str(&el.text());
                    self.css.push('\n');
                }
                _ => {}
            }
        }
    }

    /// Убирает ненужное, картинки (и картинки в обёртке SVG) — `<img src="имя">`.
    fn clean(&mut self, body: &mut Element, dir: &str) {
        tree::retain(body, &mut |el| {
            if DROP.contains(&el.name.as_str()) {
                return false;
            }
            match el.name.as_str() {
                "svg" => {
                    let href = el
                        .find("image")
                        .and_then(|i| i.attr("xlink:href").or(i.attr("href")))
                        .map(str::to_string);
                    let Some(name) = href.and_then(|h| self.image(&h, dir)) else {
                        return false;
                    };
                    let id = el.attr("id").map(str::to_string);
                    *el = Element::new("img");
                    el.set_attr("src", &name);
                    if let Some(id) = id {
                        el.set_attr("id", &id);
                    }
                    true
                }
                "img" => {
                    let Some(name) = el
                        .attr("src")
                        .map(str::to_string)
                        .and_then(|s| self.image(&s, dir))
                    else {
                        return false;
                    };
                    el.set_attr("src", &name);
                    el.attrs.retain(|(k, _)| {
                        matches!(k.as_str(), "src" | "alt" | "title" | "id" | "class")
                    });
                    true
                }
                _ => true,
            }
        });
    }

    /// Картинка по адресу из документа → имя в книге.
    fn image(&mut self, src: &str, dir: &str) -> Option<String> {
        let src = src.trim();
        if let Some(data) = src.strip_prefix("data:") {
            let (header, payload) = data.split_once(',')?;
            if !header.ends_with(";base64") {
                return None;
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(payload.trim())
                .ok()?;
            let key = format!("inline-{:016x}", fnv(payload.as_bytes()));
            return self.images.add(&key, || Some(bytes));
        }
        if src.contains("://") {
            return None;
        }
        let path = epub::resolve(dir, src);
        let zip = &mut *self.zip;
        self.images.add(&path, || {
            epub::read_entry(zip, &path, MAX_COVER_BYTES).ok().flatten()
        })
    }
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

pub fn read(path: &Path) -> Result<Book> {
    let mut zip = ZipArchive::new(BufReader::new(File::open(path)?))?;
    let container = epub::read_entry(&mut zip, "META-INF/container.xml", MAX_XML_BYTES)?
        .ok_or_else(|| Error::InvalidBook("META-INF/container.xml not found".into()))?;
    let opf_path = epub::rootfile(&container)?;
    let opf_bytes = epub::read_entry(&mut zip, &opf_path, MAX_XML_BYTES)?
        .ok_or_else(|| Error::InvalidBook(format!("{opf_path} not found")))?;
    let opf = parse_opf(&xml::decode(&opf_bytes), epub::parent(&opf_path));
    let nav_path = opf
        .items
        .values()
        .find(|i| i.properties.split_whitespace().any(|p| p == "nav"))
        .map(|i| i.path.clone());
    let ncx_path = opf
        .toc_id
        .as_ref()
        .and_then(|id| opf.items.get(id))
        .or_else(|| {
            opf.items
                .values()
                .find(|i| i.media_type == "application/x-dtbncx+xml")
        })
        .map(|i| i.path.clone());

    let mut reader = Reader {
        zip: &mut zip,
        images: Images::default(),
        css: String::new(),
        css_loaded: HashSet::new(),
    };
    // Страница оглавления nav в порядке чтения — список ссылок: у выходов своё оглавление
    // (если в книге есть что-то, кроме неё).
    let spine: Vec<(&Item, bool)> = opf
        .spine
        .iter()
        .filter_map(|(idref, linear)| opf.items.get(idref).map(|item| (item, *linear)))
        .filter(|(item, _)| is_html(item))
        .collect();
    let skip_nav = spine
        .iter()
        .any(|(item, _)| nav_path.as_ref() != Some(&item.path));
    let mut docs: Vec<Doc> = Vec::new();
    let mut seen = HashSet::new();
    for (item, linear) in spine {
        if (skip_nav && nav_path.as_ref() == Some(&item.path)) || !seen.insert(item.path.clone()) {
            continue;
        }
        if let Some(body) = reader.document(&item.path) {
            docs.push(Doc {
                path: item.path.clone(),
                body,
                linear,
            });
        }
    }
    if docs.is_empty() {
        return Err(Error::InvalidBook(
            "no readable documents in the spine".into(),
        ));
    }

    let links = Links::new(&mut docs);
    for (i, doc) in docs.iter_mut().enumerate() {
        let dir = epub::parent(&doc.path).to_string();
        tree::retain(&mut doc.body, &mut |el| {
            if el.name == "a"
                && let Some(href) = el.attr("href").map(str::to_string)
            {
                match links.resolve(&href, &dir, i) {
                    Target::Internal(id) => el.set_attr("href", &format!("#{id}")),
                    Target::External => {}
                    Target::None => {
                        el.remove_attr("href");
                    }
                }
            }
            true
        });
    }

    // Оглавление: nav (EPUB 3), иначе NCX.
    let mut toc = Vec::new();
    if let Some(path) = &nav_path
        && let Some(root) = xml_entry(reader.zip, path)
        && let Some(list) = nav_list(&root)
    {
        toc = nav_items(list, &|href| links.toc_target(href, epub::parent(path)));
    }
    if toc.is_empty()
        && let Some(path) = &ncx_path
        && let Some(root) = xml_entry(reader.zip, path)
        && let Some(map) = root.find("navmap")
    {
        toc = ncx_items(map, &|href| links.toc_target(href, epub::parent(path)));
    }

    let guide_cover = opf.guide_cover.as_deref().and_then(|p| links.doc(p));
    let sections = docs
        .into_iter()
        .enumerate()
        .map(|(i, doc)| {
            let kind = if (i == 0 || Some(i) == guide_cover) && is_cover_page(&doc.body) {
                Kind::Cover
            } else if is_notes(&doc.body) {
                Kind::Notes
            } else {
                Kind::Text
            };
            Section {
                body: doc.body,
                kind,
                linear: doc.linear,
            }
        })
        .collect();
    Ok(Book {
        title: opf.title,
        language: opf.language,
        sections,
        toc,
        images: reader.images.list,
        css: reader.css,
    })
}

fn xml_entry<R: Read + Seek>(zip: &mut ZipArchive<R>, path: &str) -> Option<Element> {
    let bytes = epub::read_entry(zip, path, MAX_XML_BYTES).ok()??;
    Some(tree::parse_html(&xml::decode(&bytes)))
}

enum Target {
    Internal(String),
    External,
    None,
}

/// Документы и id книги: id уникальны во всей книге, у каждого body — id начала документа.
struct Links {
    docs: HashMap<String, usize>,
    /// Пути в нижнем регистре (ссылки в книгах путают регистр).
    lower: HashMap<String, usize>,
    /// (документ, id в документе) → id в книге.
    ids: HashMap<(usize, String), String>,
    starts: Vec<String>,
}

impl Links {
    fn new(docs: &mut [Doc]) -> Self {
        let mut used: HashSet<String> = HashSet::new();
        let mut ids = HashMap::new();
        for (i, doc) in docs.iter_mut().enumerate() {
            doc.body.walk_mut(&mut |el| {
                let Some(id) = el.attr("id").map(str::to_string) else {
                    return;
                };
                let global = if used.contains(&id) {
                    (2..)
                        .map(|n| format!("{id}-{n}"))
                        .find(|c| !used.contains(c))
                        .expect("свободный id найдётся")
                } else {
                    id.clone()
                };
                used.insert(global.clone());
                if global != id {
                    el.set_attr("id", &global);
                }
                ids.entry((i, id)).or_insert(global);
            });
        }
        let mut starts = Vec::with_capacity(docs.len());
        for (i, doc) in docs.iter_mut().enumerate() {
            let id = match doc.body.attr("id") {
                Some(id) => id.to_string(),
                None => {
                    let id = (1..)
                        .map(|n| match n {
                            1 => format!("doc{}", i + 1),
                            n => format!("doc{}-{n}", i + 1),
                        })
                        .find(|c| !used.contains(c))
                        .expect("свободный id найдётся");
                    used.insert(id.clone());
                    doc.body.set_attr("id", &id);
                    id
                }
            };
            starts.push(id);
        }
        Self {
            docs: docs
                .iter()
                .enumerate()
                .map(|(i, d)| (d.path.clone(), i))
                .collect(),
            lower: docs
                .iter()
                .enumerate()
                .map(|(i, d)| (d.path.to_lowercase(), i))
                .collect(),
            ids,
            starts,
        }
    }

    fn doc(&self, path: &str) -> Option<usize> {
        self.docs
            .get(path)
            .or_else(|| self.lower.get(&path.to_lowercase()))
            .copied()
    }

    /// Ссылка из документа `current` (папка `dir`).
    fn resolve(&self, href: &str, dir: &str, current: usize) -> Target {
        let href = href.trim();
        if has_scheme(href) {
            return Target::External;
        }
        let (path, fragment) = match href.split_once('#') {
            Some((path, fragment)) => (path, Some(fragment)),
            None => (href, None),
        };
        let doc = if path.is_empty() {
            Some(current)
        } else {
            self.doc(&epub::resolve(dir, path))
        };
        let Some(doc) = doc else {
            return Target::None;
        };
        let id = fragment
            .filter(|f| !f.is_empty())
            .and_then(|f| self.ids.get(&(doc, epub::percent_decode(f))))
            .cloned()
            .unwrap_or_else(|| self.starts[doc].clone());
        Target::Internal(id)
    }

    /// Ссылка оглавления (от папки файла оглавления) → (раздел, id или начало).
    fn toc_target(&self, href: &str, dir: &str) -> Option<(usize, Option<String>)> {
        let href = href.trim();
        if href.is_empty() || has_scheme(href) {
            return None;
        }
        let (path, fragment) = match href.split_once('#') {
            Some((path, fragment)) => (path, Some(fragment)),
            None => (href, None),
        };
        let doc = self.doc(&epub::resolve(dir, path))?;
        let id = fragment
            .filter(|f| !f.is_empty())
            .and_then(|f| self.ids.get(&(doc, epub::percent_decode(f))))
            .cloned();
        Some((doc, id))
    }
}

/// `http:`, `mailto:` и т. п.
fn has_scheme(href: &str) -> bool {
    href.split_once(':').is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

/// Список оглавления в nav: `<nav epub:type="toc">` (иначе первый nav) → его `<ol>`.
fn nav_list(root: &Element) -> Option<&Element> {
    let mut navs = Vec::new();
    root.walk(&mut |el| {
        if el.name == "nav" {
            navs.push(el);
        }
    });
    let nav = navs
        .iter()
        .find(|n| n.has_word("epub:type", "toc"))
        .or(navs.first())?;
    nav.find("ol")
}

/// Ссылка оглавления → (раздел, место в разделе).
type TocTarget<'a> = &'a dyn Fn(&str) -> Option<(usize, Option<String>)>;

fn nav_items(list: &Element, target: TocTarget<'_>) -> Vec<TocItem> {
    let mut out = Vec::new();
    for li in list.elements().filter(|e| e.name == "li") {
        let link = li.elements().find(|e| e.name == "a" || e.name == "span");
        let children = li
            .elements()
            .find(|e| e.name == "ol")
            .map(|ol| nav_items(ol, target))
            .unwrap_or_default();
        let label = link.map(|a| text::clean(&a.text())).unwrap_or_default();
        match link.and_then(|a| a.attr("href")).and_then(target) {
            Some((section, id)) if !label.is_empty() => out.push(TocItem {
                label,
                section,
                id,
                children,
            }),
            _ => out.extend(children),
        }
    }
    out
}

fn ncx_items(parent: &Element, target: TocTarget<'_>) -> Vec<TocItem> {
    let mut out = Vec::new();
    for point in parent.elements().filter(|e| e.name == "navpoint") {
        let label = point
            .child("navlabel")
            .and_then(|l| l.child("text"))
            .map(|t| text::clean(&t.text()))
            .unwrap_or_default();
        let children = ncx_items(point, target);
        let place = point
            .child("content")
            .and_then(|c| c.attr("src"))
            .and_then(target);
        match place {
            Some((section, id)) if !label.is_empty() => out.push(TocItem {
                label,
                section,
                id,
                children,
            }),
            _ => out.extend(children),
        }
    }
    out
}

/// Страница обложки: одна картинка и никакого текста.
fn is_cover_page(body: &Element) -> bool {
    let mut images = 0;
    body.walk(&mut |el| {
        if el.name == "img" {
            images += 1;
        }
    });
    images == 1 && body.text().chars().all(char::is_whitespace)
}

/// Раздел сносок: так помечен body или всё его содержимое (кроме заголовков).
fn is_notes(body: &Element) -> bool {
    let notes = |el: &Element| {
        NOTES_TYPES
            .iter()
            .any(|t| el.has_word("epub:type", t) || el.has_word("role", t))
    };
    if body.has_class("notesBodyType") || notes(body) {
        return true;
    }
    let mut any = false;
    for el in body.elements() {
        if notes(el) {
            any = true;
        } else if !matches!(
            el.name.as_str(),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "hr"
        ) && !el.text().trim().is_empty()
        {
            return false;
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_schemes() {
        assert!(has_scheme("http://example.com"));
        assert!(has_scheme("mailto:a@b.c"));
        assert!(!has_scheme("text/ch1.xhtml#a:b"));
        assert!(!has_scheme("#id"));
    }

    #[test]
    fn detects_notes_and_cover_pages() {
        let body = |html: &str| tree::parse_html(html).take("body").unwrap();
        assert!(is_notes(&body(
            r#"<body><h1>Примечания</h1><section epub:type="endnotes" xmlns:epub="http://www.idpf.org/2007/ops"><p>1</p></section></body>"#
        )));
        assert!(!is_notes(&body(
            r#"<body><p>Глава</p><section epub:type="endnotes" xmlns:epub="http://www.idpf.org/2007/ops"><p>1</p></section></body>"#
        )));
        assert!(is_cover_page(&body(
            r#"<body><div><img src="c.jpg"/></div> </body>"#
        )));
        assert!(!is_cover_page(&body(
            r#"<body><img src="c.jpg"/><p>Текст</p></body>"#
        )));
    }
}

//! EPUB 2 и 3: метаданные из OPF и обложка.

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::xml::{attr, local_name, push_ref};
use super::{Author, BookMeta, MAX_COVER_BYTES, ParsedBook, parse_date, parse_isbn};
use crate::error::{Error, Result};
use crate::text;

const MAX_XML_BYTES: u64 = 8 << 20;
const MAX_PAGE_BYTES: u64 = 2 << 20;

pub fn parse(path: &Path) -> Result<ParsedBook> {
    let file = BufReader::new(File::open(path)?);
    let mut zip = ZipArchive::new(file)?;
    parse_archive(&mut zip)
}

pub fn parse_archive<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<ParsedBook> {
    let container = read_entry(zip, "META-INF/container.xml", MAX_XML_BYTES)?
        .ok_or_else(|| Error::InvalidBook("META-INF/container.xml not found".into()))?;
    let opf_path = rootfile(&container)?;
    let opf_bytes = read_entry(zip, &opf_path, MAX_XML_BYTES)?
        .ok_or_else(|| Error::InvalidBook(format!("{opf_path} not found")))?;
    let opf = parse_opf(&opf_bytes)?;
    let cover = find_cover(zip, &opf, parent(&opf_path));
    Ok(ParsedBook {
        meta: opf.meta,
        cover,
    })
}

/// Номер файла в архиве; имя ищется сначала точно, затем без учёта регистра.
pub(crate) fn entry_index<R: Read + Seek>(zip: &ZipArchive<R>, name: &str) -> Option<usize> {
    zip.index_for_name(name).or_else(|| {
        let lower = name.to_lowercase();
        (0..zip.len()).find(|&i| {
            zip.name_for_index(i)
                .and_then(Result::ok)
                .is_some_and(|n| n.to_lowercase() == lower)
        })
    })
}

/// Читает файл из архива; имя ищется сначала точно, затем без учёта регистра.
pub(crate) fn read_entry<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Result<Option<Vec<u8>>> {
    let Some(index) = entry_index(zip, name) else {
        return Ok(None);
    };
    let entry = zip.by_index(index)?;
    if entry.size() > limit {
        return Err(Error::InvalidBook(format!("{name} is too large")));
    }
    let capacity = usize::try_from(entry.size()).unwrap_or(0);
    let mut buf = Vec::with_capacity(capacity);
    entry.take(limit).read_to_end(&mut buf)?;
    Ok(Some(buf))
}

pub(crate) fn rootfile(container: &[u8]) -> Result<String> {
    let xml = super::xml::decode(container);
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().check_end_names = false;
    let mut fallback = None;
    loop {
        match reader.read_event()? {
            Event::Start(e) | Event::Empty(e) if local_name(&e) == "rootfile" => {
                let Some(path) = attr(&e, "full-path") else {
                    continue;
                };
                if attr(&e, "media-type").is_none_or(|m| m == "application/oebps-package+xml") {
                    return Ok(path);
                }
                fallback.get_or_insert(path);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    fallback.ok_or_else(|| Error::InvalidBook("no rootfile in container.xml".into()))
}

#[derive(Debug, Default)]
pub(super) struct Opf {
    pub(super) meta: BookMeta,
    items: Vec<Item>,
    /// EPUB 2: `<meta name="cover" content="id"/>`.
    cover_meta: Option<String>,
    /// `<guide><reference type="cover" href="…"/>` — страница обложки.
    guide_cover: Option<String>,
}

#[derive(Debug)]
struct Item {
    id: String,
    href: String,
    media_type: String,
    properties: String,
}

enum Field {
    Title,
    Creator {
        id: Option<String>,
        role: Option<String>,
        file_as: Option<String>,
    },
    Subject,
    Description,
    Publisher,
    Language,
    Date,
    Identifier {
        isbn_scheme: bool,
    },
    Meta {
        property: String,
        refines: Option<String>,
        id: Option<String>,
    },
}

struct Creator {
    id: Option<String>,
    name: String,
    role: Option<String>,
    file_as: Option<String>,
}

#[derive(Default)]
struct Collected {
    creators: Vec<Creator>,
    /// EPUB 3: `<meta refines="#id" property="…">значение</meta>`.
    refines: Vec<(String, String, String)>,
    /// EPUB 3: `<meta property="belongs-to-collection" id="…">имя</meta>`.
    collections: Vec<(Option<String>, String)>,
    calibre_series: Option<String>,
    calibre_series_index: Option<f64>,
    calibre_rating: Option<f64>,
}

impl Collected {
    fn refined(&self, id: Option<&str>, property: &str) -> Option<&str> {
        let id = id?;
        self.refines
            .iter()
            .find(|(target, prop, _)| target == id && prop == property)
            .map(|(_, _, v)| v.as_str())
    }
}

pub(super) fn parse_opf(bytes: &[u8]) -> Result<Opf> {
    let xml = super::xml::decode(bytes);
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().check_end_names = false;

    let mut opf = Opf::default();
    let mut c = Collected::default();
    let mut in_metadata = false;
    let mut field: Option<(String, Field)> = None;
    let mut buf = String::new();

    loop {
        let event = reader.read_event()?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let is_start = matches!(event, Event::Start(_));
                let name = local_name(e);
                match name.as_str() {
                    "metadata" => in_metadata = is_start,
                    "item" => opf.items.push(Item {
                        id: attr(e, "id").unwrap_or_default(),
                        href: attr(e, "href").unwrap_or_default(),
                        media_type: attr(e, "media-type").unwrap_or_default().to_lowercase(),
                        properties: attr(e, "properties").unwrap_or_default(),
                    }),
                    "reference"
                        if attr(e, "type").is_some_and(|t| t.eq_ignore_ascii_case("cover")) =>
                    {
                        opf.guide_cover = attr(e, "href");
                    }
                    "meta" if in_metadata => {
                        if let Some(meta_name) = attr(e, "name") {
                            let content = attr(e, "content").unwrap_or_default();
                            match meta_name.as_str() {
                                "cover" => opf.cover_meta = Some(content),
                                "calibre:series" => c.calibre_series = text::non_empty(&content),
                                "calibre:series_index" => {
                                    c.calibre_series_index = content.trim().parse().ok()
                                }
                                "calibre:rating" => c.calibre_rating = content.trim().parse().ok(),
                                _ => {}
                            }
                        } else if is_start && let Some(property) = attr(e, "property") {
                            let refines =
                                attr(e, "refines").map(|r| r.trim_start_matches('#').to_string());
                            field = Some((
                                name,
                                Field::Meta {
                                    property,
                                    refines,
                                    id: attr(e, "id"),
                                },
                            ));
                            buf.clear();
                        }
                    }
                    "title" | "creator" | "subject" | "description" | "publisher" | "language"
                    | "date" | "identifier"
                        if in_metadata && is_start =>
                    {
                        let f = match name.as_str() {
                            "title" => Field::Title,
                            "creator" => Field::Creator {
                                id: attr(e, "id"),
                                role: attr(e, "role"),
                                file_as: attr(e, "file-as"),
                            },
                            "subject" => Field::Subject,
                            "description" => Field::Description,
                            "publisher" => Field::Publisher,
                            "language" => Field::Language,
                            "date" => Field::Date,
                            _ => Field::Identifier {
                                isbn_scheme: attr(e, "scheme")
                                    .is_some_and(|s| s.eq_ignore_ascii_case("isbn")),
                            },
                        };
                        field = Some((name, f));
                        buf.clear();
                    }
                    _ => {}
                }
            }
            Event::Text(t) if field.is_some() => buf.push_str(&t.xml10_content()),
            Event::CData(t) if field.is_some() => buf.push_str(t),
            Event::GeneralRef(r) if field.is_some() => push_ref(&mut buf, r),
            Event::End(e) => {
                let name = e.local_name().as_ref().to_string();
                if name == "metadata" {
                    in_metadata = false;
                }
                if field.as_ref().is_some_and(|(n, _)| *n == name)
                    && let Some((_, f)) = field.take()
                {
                    apply_field(f, std::mem::take(&mut buf), &mut opf.meta, &mut c);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    finish_metadata(&mut opf.meta, c);
    Ok(opf)
}

fn apply_field(field: Field, value: String, meta: &mut BookMeta, c: &mut Collected) {
    match field {
        Field::Title => {
            if meta.title.is_none() {
                meta.title = text::non_empty(&value);
            }
        }
        Field::Creator { id, role, file_as } => {
            c.creators.push(Creator {
                id,
                name: text::clean(&value),
                role,
                file_as,
            });
        }
        Field::Subject => meta.tags.push(text::clean(&value)),
        Field::Description => {
            if meta.description.is_none() {
                meta.description = Some(text::html_to_text(&value));
            }
        }
        Field::Publisher => {
            meta.publisher.get_or_insert_with(|| text::clean(&value));
        }
        Field::Language => {
            meta.language.get_or_insert_with(|| text::clean(&value));
        }
        Field::Date => {
            if meta.published.is_none() {
                meta.published = parse_date(&value);
            }
        }
        Field::Identifier { isbn_scheme } => {
            if meta.isbn.is_none() {
                meta.isbn = parse_isbn(&value, isbn_scheme);
            }
        }
        Field::Meta {
            property,
            refines: Some(target),
            ..
        } => c.refines.push((target, property, text::clean(&value))),
        Field::Meta {
            property,
            refines: None,
            id,
        } => {
            if property == "belongs-to-collection" {
                c.collections.push((id, text::clean(&value)));
            }
        }
    }
}

fn finish_metadata(meta: &mut BookMeta, c: Collected) {
    let role_of = |cr: &Creator| {
        cr.role
            .clone()
            .or_else(|| c.refined(cr.id.as_deref(), "role").map(str::to_string))
    };
    let is_author = |cr: &Creator| role_of(cr).is_none_or(|r| r.eq_ignore_ascii_case("aut"));
    let any_author = c.creators.iter().any(is_author);
    meta.authors = c
        .creators
        .iter()
        .filter(|cr| !any_author || is_author(cr))
        .map(|cr| Author {
            name: cr.name.clone(),
            sort: cr
                .file_as
                .clone()
                .or_else(|| c.refined(cr.id.as_deref(), "file-as").map(str::to_string)),
        })
        .collect();

    if let Some(series) = c.calibre_series.clone() {
        meta.series = Some(series);
        meta.series_index = c.calibre_series_index;
    } else if let Some((id, name)) = c.collections.iter().find(|(id, _)| {
        c.refined(id.as_deref(), "collection-type")
            .is_none_or(|t| t.eq_ignore_ascii_case("series"))
    }) {
        meta.series = Some(name.clone());
        meta.series_index = c
            .refined(id.as_deref(), "group-position")
            .and_then(|p| p.trim().parse().ok());
    }

    // В Calibre оценка хранится от 0 до 10.
    meta.rating = c
        .calibre_rating
        .filter(|r| r.is_finite())
        .map(|r| (r / 2.0).round().clamp(0.0, 5.0) as u8);
}

fn find_cover<R: Read + Seek>(zip: &mut ZipArchive<R>, opf: &Opf, base: &str) -> Option<Vec<u8>> {
    cover_image(zip, opf, base).map(|(_, bytes)| bytes)
}

/// Картинка обложки: путь в архиве и байты.
pub(super) fn cover_image<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    opf: &Opf,
    base: &str,
) -> Option<(String, Vec<u8>)> {
    let is_image = |i: &Item| i.media_type.starts_with("image/");
    let mut candidates: Vec<&Item> = Vec::new();
    candidates.extend(
        opf.items
            .iter()
            .filter(|i| i.properties.split_whitespace().any(|p| p == "cover-image")),
    );
    if let Some(id) = &opf.cover_meta {
        // Иногда в meta cover указан не id, а путь к картинке.
        candidates.extend(opf.items.iter().filter(|i| &i.id == id || &i.href == id));
    }
    candidates.extend(opf.items.iter().filter(|i| {
        is_image(i)
            && (i.id.to_lowercase().contains("cover") || i.href.to_lowercase().contains("cover"))
    }));

    for item in candidates {
        let path = resolve(base, &item.href);
        if is_image(item) {
            if let Ok(Some(bytes)) = read_entry(zip, &path, MAX_COVER_BYTES) {
                return Some((path, bytes));
            }
        } else if item.media_type.contains("html")
            && let Some(found) = cover_from_page(zip, &path)
        {
            return Some(found);
        }
    }
    let page = resolve(base, opf.guide_cover.as_deref()?);
    cover_from_page(zip, &page)
}

/// Картинка с HTML-страницы обложки: первый `<img src>` или `<image href>` (SVG) — путь и байты.
fn cover_from_page<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    page: &str,
) -> Option<(String, Vec<u8>)> {
    let bytes = read_entry(zip, page, MAX_PAGE_BYTES).ok()??;
    let xml = super::xml::decode(&bytes);
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().check_end_names = false;
    let src = loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                let src = match local_name(&e).as_str() {
                    "img" => attr(&e, "src"),
                    "image" => attr(&e, "href"),
                    _ => None,
                };
                if src.is_some() {
                    break src;
                }
            }
            Ok(Event::Eof) | Err(_) => break None,
            _ => {}
        }
    }?;
    let path = resolve(parent(page), &src);
    let bytes = read_entry(zip, &path, MAX_COVER_BYTES).ok()??;
    Some((path, bytes))
}

/// Папка файла внутри архива с завершающим «/» (или пустая строка).
pub(crate) fn parent(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..=i])
}

/// Относительная ссылка из OPF/HTML → путь в архиве.
pub(crate) fn resolve(base: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or("");
    let decoded = percent_decode(href);
    let joined = match decoded.strip_prefix('/') {
        Some(absolute) => absolute.to_string(),
        None => format!("{base}{decoded}"),
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

pub(crate) fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(
                std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"),
                16,
            )
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_paths() {
        assert_eq!(
            resolve("OEBPS/", "images/cover%20big.jpg"),
            "OEBPS/images/cover big.jpg"
        );
        assert_eq!(resolve("OEBPS/text/", "../img/c.png#x"), "OEBPS/img/c.png");
        assert_eq!(resolve("", "cover.jpg"), "cover.jpg");
    }
}

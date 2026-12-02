//! CBZ (комикс в zip-архиве): страницы — картинки архива по порядку имён (числа в именах —
//! по значению), метаданные — из ComicInfo.xml, обложка — страница FrontCover или первая.

use std::cmp::Ordering;
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::xml::{attr, local_name, push_ref};
use super::{Author, BookMeta, MAX_COVER_BYTES, ParsedBook, parse_isbn};
use crate::error::{Error, Result};
use crate::library::sort::author_sort;
use crate::text;

const MAX_XML_BYTES: u64 = 4 << 20;
/// Картинки, которые показывает WebView2.
const PAGE_EXTENSIONS: [&str; 7] = ["jpg", "jpeg", "png", "gif", "webp", "bmp", "avif"];

pub fn parse(path: &Path) -> Result<ParsedBook> {
    let mut zip = ZipArchive::new(BufReader::new(File::open(path)?))?;
    let pages = pages(&zip);
    if pages.is_empty() {
        return Err(Error::InvalidBook("no images in the archive".into()));
    }
    let info = comic_info(&mut zip)?;
    let (meta, front) =
        info.map_or_else(|| (BookMeta::default(), None), |i| (i.meta, i.front_cover));
    let cover_page = front.and_then(|i| pages.get(i)).unwrap_or(&pages[0]);
    let cover = read(&mut zip, cover_page.index, MAX_COVER_BYTES).ok();
    Ok(ParsedBook { meta, cover })
}

/// Страница комикса: номер файла в архиве, путь и размер.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub index: usize,
    pub name: String,
    pub size: u64,
}

/// Картинки архива в порядке чтения.
pub fn pages<R: Read + Seek>(zip: &ZipArchive<R>) -> Vec<Page> {
    let mut pages: Vec<Page> = (0..zip.len())
        .filter_map(|index| {
            let entry = zip.by_index_data(index).ok()?;
            let name = entry.name().ok()?.into_owned();
            is_page(&name).then(|| Page {
                index,
                name,
                size: entry.size(),
            })
        })
        .collect();
    pages.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    pages
}

fn is_page(name: &str) -> bool {
    if name.ends_with('/') || name.starts_with("__MACOSX/") {
        return false;
    }
    // Скрытые файлы и папки (".DS_Store", "._1.jpg") — не страницы.
    if name.split('/').any(|part| part.starts_with('.')) {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    lower
        .rsplit_once('.')
        .is_some_and(|(_, ext)| PAGE_EXTENSIONS.contains(&ext))
}

/// Сравнение имён «как у людей»: «2.jpg» раньше «10.jpg», регистр букв не важен.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut digits = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        it.next();
                    }
                    digits
                };
                let (da, db) = (take(&mut a), take(&mut b));
                let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
                let order = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

fn read<R: Read + Seek>(zip: &mut ZipArchive<R>, index: usize, limit: u64) -> Result<Vec<u8>> {
    let entry = zip.by_index(index)?;
    if entry.size() > limit {
        return Err(Error::InvalidBook("image is too large".into()));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
    entry.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

struct ComicInfo {
    meta: BookMeta,
    /// Номер страницы-обложки (Pages/Page Type="FrontCover").
    front_cover: Option<usize>,
}

fn comic_info<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<Option<ComicInfo>> {
    let index = (0..zip.len()).find(|&i| {
        zip.name_for_index(i)
            .and_then(std::result::Result::ok)
            .is_some_and(|n| {
                let lower = n.to_lowercase();
                lower == "comicinfo.xml" || lower.ends_with("/comicinfo.xml")
            })
    });
    let Some(index) = index else {
        return Ok(None);
    };
    let bytes = read(zip, index, MAX_XML_BYTES)?;
    Ok(Some(parse_comic_info(&bytes)?))
}

fn parse_comic_info(bytes: &[u8]) -> Result<ComicInfo> {
    let xml = super::xml::decode(bytes);
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().check_end_names = false;
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut front_cover = None;
    let mut depth = 0usize;
    let mut current: Option<String> = None;
    let mut buf = String::new();
    loop {
        match reader.read_event()? {
            Event::Start(e) => {
                depth += 1;
                // Поля — прямые потомки корня ComicInfo.
                if depth == 2 {
                    current = Some(local_name(&e));
                    buf.clear();
                }
            }
            Event::Empty(e) => {
                if local_name(&e) == "Page"
                    && attr(&e, "Type").is_some_and(|t| t.eq_ignore_ascii_case("FrontCover"))
                {
                    front_cover = front_cover.or_else(|| attr(&e, "Image")?.trim().parse().ok());
                }
            }
            Event::Text(t) if current.is_some() => buf.push_str(&t.xml10_content()),
            Event::CData(t) if current.is_some() => buf.push_str(&t),
            Event::GeneralRef(r) if current.is_some() => push_ref(&mut buf, &r),
            Event::End(_) => {
                if depth == 2
                    && let Some(name) = current.take()
                {
                    fields.push((name, std::mem::take(&mut buf)));
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let field = |name: &str| {
        fields
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .and_then(|(_, v)| text::non_empty(v))
    };
    let list = |name: &str| -> Vec<String> {
        field(name)
            .map(|v| v.split([',', ';']).filter_map(text::non_empty).collect())
            .unwrap_or_default()
    };
    let series = field("Series");
    let number = field("Number").and_then(|n| n.replace(',', ".").parse::<f64>().ok());
    let title = field("Title").or_else(|| {
        let series = series.as_deref()?;
        Some(match field("Number") {
            Some(n) => format!("{series} #{n}"),
            None => series.to_string(),
        })
    });
    let mut authors = list("Writer");
    if authors.is_empty() {
        authors = list("Penciller");
    }
    let mut tags = list("Genre");
    for tag in list("Tags") {
        if !tags.iter().any(|t| t.to_lowercase() == tag.to_lowercase()) {
            tags.push(tag);
        }
    }
    let published = field("Year").and_then(|year| {
        let year: u32 = year.parse().ok().filter(|y| (1..=9999).contains(y))?;
        let month = field("Month")
            .and_then(|m| m.parse::<u32>().ok())
            .filter(|m| (1..=12).contains(m));
        let day = field("Day")
            .and_then(|d| d.parse::<u32>().ok())
            .filter(|d| (1..=31).contains(d));
        Some(match (month, day) {
            (Some(m), Some(d)) => format!("{year:04}-{m:02}-{d:02}"),
            (Some(m), None) => format!("{year:04}-{m:02}"),
            _ => format!("{year:04}"),
        })
    });
    let meta = BookMeta {
        title,
        authors: authors
            .into_iter()
            .map(|name| Author {
                sort: Some(author_sort(&name)),
                name,
            })
            .collect(),
        series_index: series.as_ref().and(number),
        series,
        tags,
        description: field("Summary"),
        publisher: field("Publisher"),
        language: field("LanguageISO"),
        published,
        isbn: field("GTIN").and_then(|g| parse_isbn(&g, false)),
        ..BookMeta::default()
    };
    Ok(ComicInfo { meta, front_cover })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_names_naturally() {
        let mut names = vec!["p10.jpg", "p2.jpg", "P1.jpg", "p02a.jpg", "a/p3.jpg"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            vec!["a/p3.jpg", "P1.jpg", "p2.jpg", "p02a.jpg", "p10.jpg"]
        );
    }

    #[test]
    fn skips_hidden_files() {
        assert!(is_page("01.JPG"));
        assert!(is_page("ch1/01.webp"));
        assert!(!is_page("__MACOSX/._01.jpg"));
        assert!(!is_page("ch1/.thumb.jpg"));
        assert!(!is_page("ComicInfo.xml"));
    }

    #[test]
    fn reads_comic_info() {
        let xml = r#"<?xml version="1.0"?>
<ComicInfo xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Title></Title>
  <Series>Хроники леса</Series>
  <Number>3</Number>
  <Summary>Ёжик ищет друга.</Summary>
  <Year>2021</Year><Month>4</Month>
  <Writer>Анна Белова, Пётр Серов</Writer>
  <Publisher>Комикс-Пресс</Publisher>
  <Genre>Приключения</Genre>
  <Tags>Дети; приключения</Tags>
  <LanguageISO>ru</LanguageISO>
  <Pages><Page Image="1" Type="FrontCover"/><Page Image="0"/></Pages>
</ComicInfo>"#;
        let info = parse_comic_info(xml.as_bytes()).unwrap();
        let m = info.meta;
        assert_eq!(m.title.as_deref(), Some("Хроники леса #3"));
        assert_eq!(m.series.as_deref(), Some("Хроники леса"));
        assert_eq!(m.series_index, Some(3.0));
        assert_eq!(m.authors.len(), 2);
        assert_eq!(m.authors[1].name, "Пётр Серов");
        assert_eq!(m.tags, vec!["Приключения", "Дети"]);
        assert_eq!(m.published.as_deref(), Some("2021-04"));
        assert_eq!(m.language.as_deref(), Some("ru"));
        assert_eq!(info.front_cover, Some(1));
    }
}

//! FB2 и FB2 в zip-архиве: метаданные из <description> и обложка из <binary>.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use base64::Engine;
use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::xml::{attr, local_name, push_ref};
use super::{Author, BookMeta, MAX_COVER_BYTES, ParsedBook, fb2_genres, parse_date, parse_isbn};
use crate::error::{Error, Result};
use crate::library::sort::author_sort;
use crate::text;

const MAX_FB2_BYTES: u64 = 256 << 20;

pub fn parse_file(path: &Path) -> Result<ParsedBook> {
    let file = File::open(path)?;
    let mut bytes = Vec::new();
    file.take(MAX_FB2_BYTES).read_to_end(&mut bytes)?;
    parse_bytes(&bytes)
}

pub fn parse_zip(path: &Path) -> Result<ParsedBook> {
    parse_bytes(&read_zip(path)?)
}

/// Байты книги из FB2.ZIP (первый файл .fb2 в архиве).
pub(crate) fn read_zip(path: &Path) -> Result<Vec<u8>> {
    let mut zip = ZipArchive::new(BufReader::new(File::open(path)?))?;
    let index = (0..zip.len())
        .find(|&i| {
            zip.name_for_index(i)
                .and_then(Result::ok)
                .is_some_and(|n| n.to_lowercase().ends_with(".fb2"))
        })
        .ok_or_else(|| Error::InvalidBook("no .fb2 file in the archive".into()))?;
    let entry = zip.by_index(index)?;
    let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
    entry.take(MAX_FB2_BYTES).read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[derive(Default)]
pub(super) struct AuthorParts {
    pub(super) first: String,
    pub(super) middle: String,
    pub(super) last: String,
    pub(super) nick: String,
}

impl AuthorParts {
    pub(super) fn into_author(self) -> Option<Author> {
        let given = text::clean(&format!("{} {}", self.first, self.middle));
        let last = text::clean(&self.last);
        let name = text::clean(&format!("{given} {last}"));
        if name.is_empty() {
            let nick = text::clean(&self.nick);
            return (!nick.is_empty()).then_some(Author {
                name: nick,
                sort: None,
            });
        }
        let sort = if last.is_empty() {
            None
        } else if given.is_empty() {
            Some(last)
        } else {
            Some(format!("{last}, {given}"))
        };
        Some(Author {
            sort: sort.or_else(|| Some(author_sort(&name))),
            name,
        })
    }
}

/// Куда сейчас пишется текст.
#[derive(Clone, Copy, PartialEq)]
enum Target {
    None,
    Genre,
    Title,
    AuthorFirst,
    AuthorMiddle,
    AuthorLast,
    AuthorNick,
    Annotation,
    Date,
    Lang,
    Publisher,
    Isbn,
    Year,
    Binary,
}

pub fn parse_bytes(bytes: &[u8]) -> Result<ParsedBook> {
    let xml = super::xml::decode(bytes);
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().check_end_names = false;

    let mut meta = BookMeta::default();
    let mut path: Vec<String> = Vec::new();
    let mut target = Target::None;
    let mut buf = String::new();
    let mut author: Option<AuthorParts> = None;
    let mut annotation_depth: Option<usize> = None;
    let mut cover_id: Option<String> = None;
    let mut cover: Option<Vec<u8>> = None;
    let mut publish_year: Option<String> = None;
    let mut seen_description = false;

    loop {
        let event = reader.read_event()?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let is_start = matches!(event, Event::Start(_));
                let name = local_name(e);
                let parent = path.last().map(String::as_str);
                let in_title_info = path.iter().any(|p| p == "title-info");
                let in_publish_info = path.iter().any(|p| p == "publish-info");

                if name == "description" {
                    seen_description = true;
                }
                if in_title_info && name == "sequence" && meta.series.is_none() {
                    meta.series = attr(e, "name").and_then(|s| text::non_empty(&s));
                    meta.series_index = attr(e, "number").and_then(|n| n.trim().parse().ok());
                }
                if name == "image" && parent == Some("coverpage") && cover_id.is_none() {
                    cover_id = attr(e, "href").map(|h| h.trim_start_matches('#').to_string());
                }
                if in_title_info && name == "date" && meta.published.is_none() {
                    meta.published = attr(e, "value").and_then(|v| parse_date(&v));
                }
                if name == "binary"
                    && is_start
                    && cover.is_none()
                    && cover_id.is_some()
                    && attr(e, "id").as_deref() == cover_id.as_deref()
                {
                    target = Target::Binary;
                    buf.clear();
                }

                if is_start {
                    if in_title_info && annotation_depth.is_none() {
                        let next = match (parent, name.as_str()) {
                            (Some("title-info"), "genre") => Target::Genre,
                            (Some("title-info"), "book-title") => Target::Title,
                            (Some("title-info"), "date") => Target::Date,
                            (Some("title-info"), "lang") => Target::Lang,
                            (Some("author"), "first-name") => Target::AuthorFirst,
                            (Some("author"), "middle-name") => Target::AuthorMiddle,
                            (Some("author"), "last-name") => Target::AuthorLast,
                            (Some("author"), "nickname") => Target::AuthorNick,
                            _ => Target::None,
                        };
                        if name == "author" && parent == Some("title-info") {
                            author = Some(AuthorParts::default());
                        }
                        if name == "annotation" && parent == Some("title-info") {
                            annotation_depth = Some(path.len());
                            target = Target::Annotation;
                            buf.clear();
                        } else if next != Target::None {
                            target = next;
                            buf.clear();
                        }
                    } else if in_publish_info && parent == Some("publish-info") {
                        let next = match name.as_str() {
                            "publisher" => Target::Publisher,
                            "isbn" => Target::Isbn,
                            "year" => Target::Year,
                            _ => Target::None,
                        };
                        if next != Target::None {
                            target = next;
                            buf.clear();
                        }
                    }
                    path.push(name);
                }
            }
            Event::Text(t) if target != Target::None => buf.push_str(&t.xml10_content()),
            Event::CData(t) if target != Target::None => buf.push_str(t),
            Event::GeneralRef(r) if target != Target::None => push_ref(&mut buf, r),
            Event::End(e) => {
                let name = e.local_name().as_ref().to_string();
                // Восстанавливаемся после несбалансированных тегов: снимаем всё до совпадающего.
                if let Some(pos) = path.iter().rposition(|p| *p == name) {
                    path.truncate(pos);
                }
                match target {
                    Target::Annotation => {
                        if annotation_depth == Some(path.len()) {
                            meta.description = text::non_empty(&buf).map(|_| paragraphs(&buf));
                            annotation_depth = None;
                            target = Target::None;
                        } else if matches!(name.as_str(), "p" | "v" | "subtitle" | "empty-line") {
                            buf.push('\n');
                        }
                    }
                    Target::Binary if name == "binary" => {
                        let compact: Vec<u8> =
                            buf.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
                        let decoded = base64::engine::general_purpose::STANDARD
                            .decode(&compact)
                            .ok();
                        cover =
                            decoded.filter(|d| !d.is_empty() && d.len() as u64 <= MAX_COVER_BYTES);
                        target = Target::None;
                        buf.clear();
                    }
                    Target::Binary | Target::None => {}
                    t => {
                        let value = std::mem::take(&mut buf);
                        store(t, &value, &mut meta, author.as_mut(), &mut publish_year);
                        target = Target::None;
                    }
                }
                if name == "author"
                    && let Some(parts) = author.take()
                    && let Some(a) = parts.into_author()
                {
                    meta.authors.push(a);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        if cover.is_some()
            && seen_description
            && !path.iter().any(|p| p == "description")
            && cover_id.is_some()
        {
            break;
        }
    }

    if !seen_description {
        return Err(Error::InvalidBook("no <description> in FB2".into()));
    }
    if meta.published.is_none() {
        meta.published = publish_year.and_then(|y| parse_date(&y));
    }
    Ok(ParsedBook { meta, cover })
}

fn store(
    target: Target,
    value: &str,
    meta: &mut BookMeta,
    author: Option<&mut AuthorParts>,
    year: &mut Option<String>,
) {
    let clean = text::clean(value);
    match target {
        Target::Genre => {
            if !clean.is_empty() {
                meta.tags
                    .push(fb2_genres::name(&clean).map_or(clean, str::to_string));
            }
        }
        Target::Title => {
            if meta.title.is_none() {
                meta.title = text::non_empty(&clean);
            }
        }
        Target::AuthorFirst | Target::AuthorMiddle | Target::AuthorLast | Target::AuthorNick => {
            if let Some(a) = author {
                let slot = match target {
                    Target::AuthorFirst => &mut a.first,
                    Target::AuthorMiddle => &mut a.middle,
                    Target::AuthorLast => &mut a.last,
                    _ => &mut a.nick,
                };
                *slot = clean;
            }
        }
        Target::Date => {
            if meta.published.is_none() {
                meta.published = parse_date(&clean);
            }
        }
        Target::Lang => {
            meta.language.get_or_insert(clean);
        }
        Target::Publisher => {
            meta.publisher.get_or_insert(clean);
        }
        Target::Isbn => {
            if meta.isbn.is_none() {
                meta.isbn = parse_isbn(&clean, true);
            }
        }
        Target::Year => *year = Some(clean),
        Target::None | Target::Annotation | Target::Binary => {}
    }
}

/// Текст аннотации: строки → абзацы, разделённые пустой строкой.
pub(super) fn paragraphs(raw: &str) -> String {
    raw.split('\n')
        .map(text::clean)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

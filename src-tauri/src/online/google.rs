//! Google Books: лента Atom прежнего Data API (books/feeds/volumes). JSON API без ключа отвечает
//! 429 (нулевая квота), а лента работает без ключа. В поиске описание обрезано: полное и издатель
//! есть в карточке тома — карточки запрашиваются параллельно.

use std::sync::atomic::{AtomicBool, Ordering};

use quick_xml::Reader;
use quick_xml::events::Event;

use super::{Candidate, Query, RemoteCover, clean, http, merge, parallel};
use crate::error::Result;
use crate::formats::xml::{attr, push_ref};
use crate::server::http::encode_param;
use crate::text::html_to_text;

const FEED: &str = "https://books.google.com/books/feeds/volumes";
const MAX: usize = 5;

pub fn search(query: &Query, cancel: &AtomicBool) -> Result<Vec<Candidate>> {
    // По ISBN и по названию — параллельно; найденное по ISBN — первым.
    let mut searches = Vec::new();
    if let Some(isbn) = query.isbn() {
        searches.push(format!("isbn:{isbn}"));
    }
    let terms = terms(query);
    if !terms.is_empty() {
        searches.push(terms);
    }
    let results = parallel(searches, |q| feed(&q));
    let mut found = merge(results, |e: &Entry| Some(e.id.clone()))?;
    found.truncate(MAX);
    Ok(parallel(found, |entry| {
        if cancel.load(Ordering::Relaxed) {
            return entry.into_candidate();
        }
        let full = http::get_xml(&format!("{FEED}/{}", entry.id), None)
            .ok()
            .and_then(|xml| parse(&xml).into_iter().next());
        match full {
            Some(mut full) => {
                // У карточки тома нет ссылки на миниатюру: есть ли обложка — видно из поиска.
                full.thumbnail |= entry.thumbnail;
                full.into_candidate()
            }
            None => entry.into_candidate(),
        }
    }))
}

fn feed(q: &str) -> Result<Vec<Entry>> {
    let url = format!(
        "{FEED}?q={}&max-results=10&min-viewability=none",
        encode_param(q)
    );
    Ok(parse(&http::get_xml(&url, None)?))
}

/// `intitle:слово … inauthor:фамилия`; без названия — пусто.
fn terms(query: &Query) -> String {
    let title = query.title();
    let mut parts: Vec<String> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 1)
        .map(|w| format!("intitle:{w}"))
        .collect();
    if parts.is_empty() {
        return String::new();
    }
    if let Some(surname) = query.surname() {
        parts.push(format!("inauthor:{surname}"));
    }
    parts.join(" ")
}

#[derive(Debug, Default)]
struct Entry {
    id: String,
    atom_title: Option<String>,
    title: Option<String>,
    authors: Vec<String>,
    date: Option<String>,
    description: Option<String>,
    identifiers: Vec<String>,
    language: Option<String>,
    publisher: Option<String>,
    subjects: Vec<String>,
    thumbnail: bool,
}

const FIELDS: &[&str] = &[
    "id",
    "title",
    "dc:title",
    "dc:creator",
    "dc:date",
    "dc:description",
    "dc:identifier",
    "dc:language",
    "dc:publisher",
    "dc:subject",
];

impl Entry {
    fn set(&mut self, name: &str, value: String) {
        let value = value.trim().to_string();
        if value.is_empty() {
            return;
        }
        match name {
            "id" => self.id = value.rsplit('/').next().unwrap_or_default().to_string(),
            "title" => self.atom_title = Some(value),
            // Второй dc:title — подзаголовок («[роман]»).
            "dc:title" => {
                self.title.get_or_insert(value);
            }
            "dc:creator" => self.authors.push(value),
            "dc:date" => self.date = Some(value),
            "dc:description" => self.description = Some(value),
            "dc:identifier" => self.identifiers.push(value),
            "dc:language" => self.language = Some(value),
            "dc:publisher" => self.publisher = Some(value),
            "dc:subject" => self.subjects.push(value),
            _ => {}
        }
    }

    fn into_candidate(self) -> Candidate {
        let mut isbns: Vec<String> = self
            .identifiers
            .iter()
            .filter_map(|i| i.strip_prefix("ISBN:"))
            .filter_map(clean::isbn)
            .collect();
        isbns.dedup();
        let id = &self.id;
        Candidate {
            title: self.title.or(self.atom_title).unwrap_or_default(),
            authors: clean::dedupe(self.authors),
            tags: clean::tags(&self.subjects),
            publisher: self.publisher,
            published: self.date.as_deref().and_then(clean::date),
            language: self.language.as_deref().and_then(clean::language),
            isbn: isbns.into_iter().next(),
            description: self
                .description
                .map(|d| html_to_text(&d))
                .filter(|d| !d.is_empty()),
            url: Some(format!("https://books.google.com/books?id={id}")),
            cover: self.thumbnail.then(|| RemoteCover {
                jpeg_only: true,
                ..RemoteCover::new(format!(
                    "https://books.google.com/books/content?id={id}&printsec=frontcover&img=1&zoom=1&fife=w800-h1200"
                ))
            }),
            ..Candidate::default()
        }
    }
}

/// Лента поиска или карточка тома (один `<entry>`).
fn parse(xml: &str) -> Vec<Entry> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    let mut entries = Vec::new();
    let mut entry: Option<Entry> = None;
    let mut field: Option<String> = None;
    let mut text = String::new();
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) => {
                let name = e.name();
                let name = name.as_ref();
                if name == "entry" {
                    entry = Some(Entry::default());
                } else if entry.is_some() && FIELDS.contains(&name) {
                    field = Some(name.to_string());
                    text.clear();
                }
            }
            Event::Empty(e) => {
                if let Some(entry) = entry.as_mut()
                    && e.name().as_ref() == "link"
                    && attr(&e, "rel").is_some_and(|r| r.ends_with("/thumbnail"))
                {
                    entry.thumbnail = true;
                }
            }
            Event::Text(t) if field.is_some() => text.push_str(&t.xml10_content()),
            Event::CData(t) if field.is_some() => text.push_str(&t),
            Event::GeneralRef(r) if field.is_some() => push_ref(&mut text, &r),
            Event::End(e) => {
                let name = e.name();
                let name = name.as_ref();
                if name == "entry" {
                    if let Some(done) = entry.take().filter(|d| !d.id.is_empty()) {
                        entries.push(done);
                    }
                } else if field.as_deref() == Some(name) {
                    field = None;
                    if let Some(entry) = entry.as_mut() {
                        entry.set(name, std::mem::take(&mut text));
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED_XML: &str = "<?xml version='1.0' encoding='UTF-8'?><feed xmlns='http://www.w3.org/2005/Atom' xmlns:dc='http://purl.org/dc/terms'>\
<id>http://www.google.com/books/feeds/volumes</id><title type='text'>Search results</title>\
<entry><id>http://www.google.com/books/feeds/volumes/AbC_12-x</id><title type='text'>Звёздный путь</title>\
<link rel='http://schemas.google.com/books/2008/thumbnail' type='image/x-unknown' href='http://books.google.com/books/content?id=AbC_12-x&amp;zoom=5'/>\
<dc:creator>Иван Петров</dc:creator><dc:creator>Мария Сидорова</dc:creator><dc:date>2011-03-15</dc:date>\
<dc:description>&amp;quot;Повесть&amp;quot; о звёздах ...</dc:description><dc:identifier>AbC_12-x</dc:identifier>\
<dc:identifier>ISBN:5170409605</dc:identifier><dc:identifier>ISBN:9785170409600</dc:identifier><dc:language>ru</dc:language>\
<dc:subject>Fiction / Science Fiction / General</dc:subject><dc:title>Звёздный путь</dc:title><dc:title>[роман]</dc:title></entry>\
<entry><id>http://www.google.com/books/feeds/volumes/NoCover1</id><title type='text'>Другая</title><dc:creator>Кто-то</dc:creator></entry></feed>";

    #[test]
    fn parses_feed() {
        let entries = parse(FEED_XML);
        assert_eq!(entries.len(), 2);
        let c = entries.into_iter().next().unwrap().into_candidate();
        assert_eq!(c.title, "Звёздный путь");
        assert_eq!(c.authors, ["Иван Петров", "Мария Сидорова"]);
        assert_eq!(c.published.as_deref(), Some("2011-03-15"));
        assert_eq!(c.description.as_deref(), Some("\"Повесть\" о звёздах ..."));
        assert_eq!(c.isbn.as_deref(), Some("9785170409600"));
        assert_eq!(c.language.as_deref(), Some("ru"));
        assert_eq!(c.tags, ["Fiction", "Science Fiction"]);
        assert_eq!(
            c.url.as_deref(),
            Some("https://books.google.com/books?id=AbC_12-x")
        );
        let cover = c.cover.unwrap();
        assert!(cover.jpeg_only);
        assert!(cover.url.contains("id=AbC_12-x&printsec=frontcover"));
    }

    #[test]
    fn parses_volume_card() {
        let xml = "<?xml version='1.0'?><entry xmlns='http://www.w3.org/2005/Atom' xmlns:dc='http://purl.org/dc/terms'>\
<id>http://www.google.com/books/feeds/volumes/NoCover1</id><dc:publisher>Издательство</dc:publisher>\
<dc:description>Полное &lt;b&gt;описание&lt;/b&gt;.</dc:description><dc:title>Другая</dc:title></entry>";
        let c = parse(xml).into_iter().next().unwrap().into_candidate();
        assert_eq!(c.publisher.as_deref(), Some("Издательство"));
        assert_eq!(c.description.as_deref(), Some("Полное описание."));
        assert!(c.cover.is_none());
    }

    #[test]
    fn builds_terms() {
        let query = Query {
            title: "Пикник на обочине".into(),
            authors: vec!["Аркадий Стругацкий".into()],
            isbn: None,
        };
        assert_eq!(
            terms(&query),
            "intitle:Пикник intitle:на intitle:обочине inauthor:Стругацкий"
        );
    }
}

//! Свой каталог OPDS: адрес задаёт пользователь (адреса сайтов в код не зашиты). Поиск — по
//! шаблону OpenSearch из корня каталога (ссылка rel="search": шаблон Atom или описание
//! OpenSearch); корень читается один раз за запуск. Логин и пароль можно указать в адресе.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use regex::Regex;

use super::http::{self, Auth};
use super::{Candidate, Query, RemoteCover, clean};
use crate::error::{Error, Result};
use crate::formats::xml::{attr, local_name, push_ref};
use crate::server::http::encode_param;
use crate::text::{self, html_to_text};

const MAX: usize = 10;

pub fn search(url: &str, query: &Query, cancel: &AtomicBool) -> Result<(String, Vec<Candidate>)> {
    let (root, auth) = http::split_auth(url);
    let catalog = catalog(&root, auth.as_ref())?;
    let terms = match query.terms() {
        t if t.is_empty() => query.isbn().unwrap_or_default(),
        t => t,
    };
    if terms.is_empty() {
        return Ok((catalog.name.clone(), Vec::new()));
    }
    let first = fill(&catalog.template, &terms);
    let mut feed = parse(&http::get_xml(&first, auth.as_ref())?, &first);
    // Поиск вернул разделы, а не книги (например, «Поиск книг» и «Поиск авторов»).
    if !feed.entries.iter().any(|e| e.acquisition)
        && !cancel.load(Ordering::Relaxed)
        && let Some(next) = books_link(&feed.entries)
    {
        feed = parse(&http::get_xml(&next, auth.as_ref())?, &next);
    }
    let candidates = feed
        .entries
        .into_iter()
        .filter(|e| e.acquisition)
        .take(MAX)
        .map(|e| e.into_candidate(auth.as_ref()))
        .collect();
    Ok((catalog.name.clone(), candidates))
}

/// Каталог: название и шаблон поиска.
#[derive(Debug)]
struct Catalog {
    name: String,
    template: String,
}

fn catalog(url: &str, auth: Option<&Auth>) -> Result<Arc<Catalog>> {
    static CACHE: Mutex<Option<(String, Arc<Catalog>)>> = Mutex::new(None);
    let cached = CACHE.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some((cached_url, catalog)) = cached
        && cached_url == url
    {
        return Ok(catalog);
    }
    let feed = parse(&http::get_xml(url, auth)?, url);
    let template = template(&feed, auth)?;
    let name = feed
        .title
        .filter(|t| !t.is_empty())
        .or_else(|| http::host_of(url))
        .unwrap_or_default();
    let catalog = Arc::new(Catalog { name, template });
    *CACHE.lock().unwrap_or_else(PoisonError::into_inner) =
        Some((url.to_string(), catalog.clone()));
    Ok(catalog)
}

/// Шаблон поиска: Atom прямо в корне, иначе из описания OpenSearch.
fn template(feed: &Feed, auth: Option<&Auth>) -> Result<String> {
    let terms = |href: &&String| href.contains("{searchTerms}");
    if let Some((_, href)) = feed
        .search
        .iter()
        .find(|(kind, href)| kind.contains("atom") && terms(&href))
    {
        return Ok(href.clone());
    }
    for (kind, href) in &feed.search {
        if kind.contains("opensearchdescription")
            && let Ok(xml) = http::get_xml(href, auth)
            && let Some(template) = opensearch_template(&xml, href)
        {
            return Ok(template);
        }
    }
    feed.search
        .iter()
        .map(|(_, href)| href)
        .find(terms)
        .cloned()
        .ok_or(Error::OpdsNoSearch)
}

/// `<Url type="application/atom+xml" template="…{searchTerms}…">` из описания OpenSearch.
fn opensearch_template(xml: &str, base: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    let mut found: Vec<(String, String)> = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if local_name(&e) == "Url" => {
                if let Some(template) = attr(&e, "template").filter(|t| t.contains("{searchTerms}"))
                {
                    found.push((attr(&e, "type").unwrap_or_default(), template));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let pick = found
        .iter()
        .find(|(kind, _)| kind.contains("atom"))
        .or(found.first())?;
    Some(http::resolve(base, &pick.1))
}

/// Подставляет запрос в шаблон OpenSearch; необязательные параметры (`{count?}`) — пустые.
fn fill(template: &str, terms: &str) -> String {
    static PARAM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([^}]*)\}").expect("regex"));
    PARAM
        .replace_all(template, |caps: &regex::Captures| {
            let param = &caps[1];
            let optional = param.ends_with('?');
            let name = param.trim_end_matches('?');
            let name = name.rsplit(':').next().unwrap_or(name);
            match name {
                "searchTerms" => encode_param(terms),
                "startPage" | "startIndex" if !optional => "1".to_string(),
                "count" if !optional => MAX.to_string(),
                _ => String::new(),
            }
        })
        .into_owned()
}

/// Ответ поиска — разделы: раздел книг (по названию или адресу), или единственный раздел.
fn books_link(entries: &[Entry]) -> Option<String> {
    let sections: Vec<&Entry> = entries.iter().filter(|e| e.navigation.is_some()).collect();
    let books = sections.iter().find(|e| {
        let title = e.title.to_lowercase();
        let href = e.navigation.as_deref().unwrap_or("").to_lowercase();
        title.contains("книг") || title.contains("book") || href.contains("book")
    });
    let only = (sections.len() == 1).then(|| &sections[0]);
    books.or(only).and_then(|e| e.navigation.clone())
}

/// Тип текста `content` и `summary` в Atom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    /// Экранированный HTML.
    Html,
    /// Разметка элементами.
    Xhtml,
}

impl Kind {
    fn of(kind: Option<&str>) -> Self {
        match kind.unwrap_or("text") {
            "xhtml" => Kind::Xhtml,
            k if k.contains("html") => Kind::Html,
            _ => Kind::Text,
        }
    }

    /// Простой текст: абзацы через пустую строку.
    fn to_text(self, value: &str) -> String {
        match self {
            Kind::Text => value
                .lines()
                .map(text::clean)
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n"),
            Kind::Html | Kind::Xhtml => html_to_text(value),
        }
    }
}

#[derive(Debug, Default)]
struct Feed {
    title: Option<String>,
    /// Ссылки поиска корня: тип и адрес.
    search: Vec<(String, String)>,
    entries: Vec<Entry>,
}

#[derive(Debug, Default)]
struct Entry {
    title: String,
    authors: Vec<String>,
    categories: Vec<String>,
    language: Option<String>,
    issued: Option<String>,
    publisher: Option<String>,
    identifiers: Vec<String>,
    content: Option<String>,
    summary: Option<String>,
    image: Option<String>,
    thumbnail: Option<String>,
    page: Option<String>,
    /// Есть ссылка на файл книги: это книга, а не раздел.
    acquisition: bool,
    /// Ссылка на раздел каталога.
    navigation: Option<String>,
}

impl Entry {
    fn into_candidate(self, auth: Option<&Auth>) -> Candidate {
        let isbn = self.identifiers.iter().find_map(|id| {
            let lower = id.to_ascii_lowercase();
            clean::isbn(lower.strip_prefix("urn:isbn:").unwrap_or(&lower))
        });
        let description = self.content.or(self.summary).filter(|t| !t.is_empty());
        let cover = self.image.or(self.thumbnail).map(|url| RemoteCover {
            auth: auth.cloned(),
            ..RemoteCover::new(url)
        });
        Candidate {
            title: text::clean(&self.title),
            authors: clean::dedupe(self.authors),
            tags: clean::tags(&self.categories),
            language: self.language.as_deref().and_then(clean::language),
            published: self.issued.as_deref().and_then(clean::date),
            publisher: self.publisher,
            isbn,
            description,
            url: self.page,
            cover,
            ..Candidate::default()
        }
    }
}

fn link(e: &BytesStart<'_>, base: &str, entry: Option<&mut Entry>, feed: &mut Feed) {
    let Some(href) = attr(e, "href") else {
        return;
    };
    let rel = attr(e, "rel").unwrap_or_default();
    let kind = attr(e, "type").unwrap_or_default();
    let href = http::resolve(base, &href);
    let Some(entry) = entry else {
        if rel == "search" {
            feed.search.push((kind, href));
        }
        return;
    };
    match rel.as_str() {
        "http://opds-spec.org/image" | "http://opds-spec.org/cover" | "x-stanza-cover-image" => {
            entry.image = Some(href);
        }
        "http://opds-spec.org/image/thumbnail"
        | "http://opds-spec.org/thumbnail"
        | "x-stanza-cover-image-thumbnail" => {
            entry.thumbnail.get_or_insert(href);
        }
        r if r.starts_with("http://opds-spec.org/acquisition") => entry.acquisition = true,
        "alternate" if kind.starts_with("text/html") => entry.page = Some(href),
        "" | "subsection" | "alternate" | "start" | "http://opds-spec.org/sort/new"
            if kind.contains("atom+xml") =>
        {
            entry.navigation.get_or_insert(href);
        }
        _ => {}
    }
}

/// Лента OPDS (Atom). Разметка внутри `content` и `summary` собирается текстом для
/// html_to_text: у типа xhtml она — элементы, у html — экранированный текст.
fn parse(xml: &str, base: &str) -> Feed {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    let mut feed = Feed::default();
    let mut entry: Option<Entry> = None;
    let mut path: Vec<String> = Vec::new();
    let mut text = String::new();
    // Глубина внутри content или summary и их тип.
    let mut markup = 0usize;
    let mut kind = Kind::Text;
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) => {
                let name = local_name(&e);
                if markup > 0 {
                    markup += 1;
                    text.push('<');
                    text.push_str(&name);
                    text.push('>');
                    continue;
                }
                if name == "entry" {
                    entry = Some(Entry::default());
                } else if entry.is_some() && (name == "content" || name == "summary") {
                    markup = 1;
                    kind = Kind::of(attr(&e, "type").as_deref());
                }
                text.clear();
                path.push(name);
            }
            Event::Empty(e) => {
                let name = local_name(&e);
                if markup > 0 {
                    text.push('<');
                    text.push_str(&name);
                    text.push('>');
                } else if name == "link" {
                    link(&e, base, entry.as_mut(), &mut feed);
                } else if name == "category"
                    && let Some(entry) = entry.as_mut()
                    && let Some(label) = attr(&e, "label")
                        .or_else(|| attr(&e, "term"))
                        .filter(|l| !l.contains("://"))
                {
                    entry.categories.push(label);
                }
            }
            Event::Text(t) => text.push_str(&t.xml10_content()),
            Event::CData(t) => text.push_str(&t),
            Event::GeneralRef(r) => {
                if markup > 0 && kind == Kind::Xhtml {
                    // Внутри разметки сущность остаётся сущностью: её раскроет html_to_text.
                    text.push('&');
                    text.push_str(&r);
                    text.push(';');
                } else {
                    push_ref(&mut text, &r);
                }
            }
            Event::End(e) => {
                let local = e.local_name();
                let name = local.as_ref();
                if markup > 1 {
                    markup -= 1;
                    text.push_str("</");
                    text.push_str(name);
                    text.push('>');
                    continue;
                }
                let value = std::mem::take(&mut text);
                if markup == 1 {
                    markup = 0;
                    if let Some(entry) = entry.as_mut() {
                        let value = kind.to_text(&value);
                        if name == "content" {
                            entry.content = Some(value);
                        } else {
                            entry.summary = Some(value);
                        }
                    }
                    path.pop();
                    continue;
                }
                let parent = path.len().checked_sub(2).map(|i| path[i].as_str());
                let value = text::clean(&value);
                match (entry.as_mut(), name) {
                    (Some(_), "entry") => {
                        if let Some(done) = entry.take() {
                            feed.entries.push(done);
                        }
                    }
                    (Some(entry), "title") if parent == Some("entry") => entry.title = value,
                    (Some(entry), "name") if parent == Some("author") => entry.authors.push(value),
                    (Some(entry), "language") => entry.language = Some(value),
                    (Some(entry), "issued") => entry.issued = Some(value),
                    (Some(entry), "publisher") => entry.publisher = Some(value),
                    (Some(entry), "identifier") => entry.identifiers.push(value),
                    (None, "title") if parent == Some("feed") => feed.title = Some(value),
                    _ => {}
                }
                path.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    feed
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Домашний каталог</title>
  <link rel="search" type="application/opensearchdescription+xml" href="/opds/opensearch.xml"/>
  <link rel="search" type="application/atom+xml" href="/opds/search?q={searchTerms}&amp;page={startPage?}"/>
  <entry><title>Новые</title><link type="application/atom+xml;profile=opds-catalog" href="new"/></entry>
</feed>"#;

    const RESULTS: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:dc="http://purl.org/dc/terms/">
  <entry>
    <title>Звёздный  путь</title>
    <author><name>Иван Петров</name><uri>/a/1</uri></author>
    <category term="sf" label="Научная фантастика"/>
    <dc:language>ru</dc:language><dc:issued>1998</dc:issued><dc:publisher>Мир</dc:publisher>
    <dc:identifier>urn:isbn:978-5-17-088647-0</dc:identifier>
    <content type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml"><p>Первый &amp; абзац.</p><p>Второй<br/>абзац.</p></div></content>
    <link rel="http://opds-spec.org/image/thumbnail" href="/i/1-small.jpg"/>
    <link rel="http://opds-spec.org/image" href="/i/1.jpg"/>
    <link rel="http://opds-spec.org/acquisition/open-access" type="application/epub+zip" href="/b/1.epub"/>
  </entry>
  <entry>
    <title>Без файла</title>
    <summary type="html">&lt;b&gt;Описание&lt;/b&gt;</summary>
    <link type="application/atom+xml;profile=opds-catalog" href="/opds/author/1"/>
  </entry>
</feed>"#;

    #[test]
    fn finds_search_template() {
        let feed = parse(ROOT, "http://host:8080/opds");
        assert_eq!(feed.title.as_deref(), Some("Домашний каталог"));
        let template = template(&feed, None).unwrap();
        assert_eq!(
            template,
            "http://host:8080/opds/search?q={searchTerms}&page={startPage?}"
        );
        assert_eq!(
            fill(&template, "Пикник Стругацкий"),
            "http://host:8080/opds/search?q=%D0%9F%D0%B8%D0%BA%D0%BD%D0%B8%D0%BA%20%D0%A1%D1%82%D1%80%D1%83%D0%B3%D0%B0%D1%86%D0%BA%D0%B8%D0%B9&page="
        );
        let osd = r#"<OpenSearchDescription xmlns="http://a9.com/-/spec/opensearch/1.1/">
            <Url type="text/html" template="/web?q={searchTerms}"/>
            <Url type="application/atom+xml;profile=opds-catalog" template="/opds/find/{searchTerms}"/></OpenSearchDescription>"#;
        assert_eq!(
            opensearch_template(osd, "http://host/opds/osd.xml").as_deref(),
            Some("http://host/opds/find/{searchTerms}")
        );
    }

    #[test]
    fn parses_books() {
        let feed = parse(RESULTS, "http://host/opds/search?q=x");
        assert_eq!(feed.entries.len(), 2);
        assert!(feed.entries[0].acquisition && !feed.entries[1].acquisition);
        assert_eq!(
            feed.entries[1].navigation.as_deref(),
            Some("http://host/opds/author/1")
        );
        assert_eq!(feed.entries[1].summary.as_deref(), Some("Описание"));
        let c = feed
            .entries
            .into_iter()
            .next()
            .unwrap()
            .into_candidate(None);
        assert_eq!(c.title, "Звёздный путь");
        assert_eq!(c.authors, ["Иван Петров"]);
        assert_eq!(c.tags, ["Научная фантастика"]);
        assert_eq!(c.language.as_deref(), Some("ru"));
        assert_eq!(c.published.as_deref(), Some("1998"));
        assert_eq!(c.publisher.as_deref(), Some("Мир"));
        assert_eq!(c.isbn.as_deref(), Some("9785170886470"));
        assert_eq!(
            c.description.as_deref(),
            Some("Первый & абзац.\n\nВторой\n\nабзац.")
        );
        assert_eq!(c.cover.unwrap().url, "http://host/i/1.jpg");
    }

    #[test]
    fn follows_books_section() {
        let entries = vec![
            Entry {
                title: "Поиск авторов".into(),
                navigation: Some("http://h/opds/search?searchType=authors&q=x".into()),
                ..Entry::default()
            },
            Entry {
                title: "Поиск книг".into(),
                navigation: Some("http://h/opds/search?searchType=books&q=x".into()),
                ..Entry::default()
            },
        ];
        assert_eq!(
            books_link(&entries).as_deref(),
            Some("http://h/opds/search?searchType=books&q=x")
        );
        assert_eq!(
            books_link(&entries[..1]).as_deref(),
            Some("http://h/opds/search?searchType=authors&q=x")
        );
    }
}

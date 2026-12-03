//! Каталог OPDS 1.2 (Atom) для MoonReader и других читалок: новые книги, «Читаю», все книги,
//! авторы, серии, теги, полки и поиск (синтаксис строки поиска программы). Запись книги —
//! описание, обложка и ссылки на файлы всех её форматов (files.rs). Ссылки — пути от корня
//! сервера: адрес и порт читалка подставляет сама.

use std::fmt::Write as _;

use rusqlite::{Connection, OptionalExtension, params};

use super::files::{book_href, book_mime, image_mime};
use super::http::{Request, Response, decode_component, encode_param};
use super::{Context, Labels, esc, fill};
use crate::error::Result;
use crate::formats::Format;
use crate::library::queries::{self, Sort, SortColumn};
use crate::library::shelves::ReadStatus;
use crate::library::{Library, now};
use crate::text::html_to_text;
use crate::time::iso_date;

const NAVIGATION: &str = "application/atom+xml;profile=opds-catalog;kind=navigation";
const ACQUISITION: &str = "application/atom+xml;profile=opds-catalog;kind=acquisition";
const OPENSEARCH: &str = "application/opensearchdescription+xml";
/// Книг на странице каталога.
const BOOKS_PAGE: u32 = 50;
/// Пунктов на странице списка; если авторов (серий, тегов) больше — сначала первые буквы.
const ITEMS_PAGE: usize = 100;

const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:dc="http://purl.org/dc/terms/" xmlns:opds="http://opds-spec.org/2010/catalog" xmlns:opensearch="http://a9.com/-/spec/opensearch/1.1/">
"#;

/// Номер страницы из ?page= (с 1).
pub(super) fn page_param(req: &Request) -> u32 {
    req.param("page")
        .and_then(|p| p.parse().ok())
        .filter(|p| *p >= 1)
        .unwrap_or(1)
        .min(100_000)
}

/// Адрес страницы списка.
fn page_href(href: &str, page: u32) -> String {
    if page <= 1 {
        return href.to_string();
    }
    let sep = if href.contains('?') { '&' } else { '?' };
    format!("{href}{sep}page={page}")
}

fn link(xml: &mut String, rel: &str, href: &str, kind: &str) {
    let _ = writeln!(
        xml,
        "<link rel=\"{}\" href=\"{}\" type=\"{}\"/>",
        esc(rel),
        esc(href),
        esc(kind)
    );
}

struct Feed {
    xml: String,
    urn: String,
    updated: String,
}

impl Feed {
    fn new(lib_id: &str, href: &str, title: &str, kind: &str) -> Self {
        let urn = format!("urn:burmareader:{lib_id}");
        let updated = iso_date(now());
        let mut xml = String::with_capacity(32 * 1024);
        xml.push_str(HEAD);
        let _ = writeln!(
            xml,
            "<id>{}:{}</id>\n<title>{}</title>\n<updated>{updated}</updated>\n<author><name>BurmaReader</name></author>",
            esc(&urn),
            esc(href),
            esc(title)
        );
        link(&mut xml, "self", href, kind);
        link(&mut xml, "start", "/opds", NAVIGATION);
        link(&mut xml, "search", "/opds/opensearch.xml", OPENSEARCH);
        link(
            &mut xml,
            "search",
            "/opds/search?q={searchTerms}",
            ACQUISITION,
        );
        Self { xml, urn, updated }
    }

    /// Ссылки на соседние страницы и число результатов.
    fn pages(
        &mut self,
        href: &str,
        kind: &str,
        page: u32,
        per_page: usize,
        shown: usize,
        total: usize,
    ) {
        if page > 1 {
            link(&mut self.xml, "first", href, kind);
            link(&mut self.xml, "previous", &page_href(href, page - 1), kind);
        }
        let start = (page as usize - 1) * per_page;
        if start + shown < total {
            link(&mut self.xml, "next", &page_href(href, page + 1), kind);
        }
        let _ = writeln!(
            self.xml,
            "<opensearch:totalResults>{total}</opensearch:totalResults>\n<opensearch:itemsPerPage>{per_page}</opensearch:itemsPerPage>\n<opensearch:startIndex>{}</opensearch:startIndex>",
            start + 1
        );
    }

    /// Пункт навигации: ссылка на другой список.
    fn entry(&mut self, href: &str, title: &str, content: Option<&str>, kind: &str) {
        let _ = writeln!(
            self.xml,
            "<entry>\n<title>{}</title>\n<id>{}:{}</id>\n<updated>{}</updated>",
            esc(title),
            esc(&self.urn),
            esc(href),
            self.updated
        );
        if let Some(content) = content {
            let _ = writeln!(
                self.xml,
                "<content type=\"text\">{}</content>",
                esc(content)
            );
        }
        link(&mut self.xml, "subsection", href, kind);
        self.xml.push_str("</entry>\n");
    }

    fn book(&mut self, b: &BookEntry) {
        let x = &mut self.xml;
        let _ = writeln!(
            x,
            "<entry>\n<title>{}</title>\n<id>{}:book:{}</id>\n<updated>{}</updated>",
            esc(&b.title),
            esc(&self.urn),
            b.id,
            iso_date(b.modified_at)
        );
        for (id, name) in &b.authors {
            let _ = writeln!(
                x,
                "<author><name>{}</name><uri>/opds/author/{id}</uri></author>",
                esc(name)
            );
        }
        for (tag, value) in [
            ("dc:language", &b.language),
            ("dc:publisher", &b.publisher),
            ("dc:issued", &b.published),
        ] {
            if let Some(value) = value {
                let _ = writeln!(x, "<{tag}>{}</{tag}>", esc(value));
            }
        }
        for tag in &b.tags {
            let _ = writeln!(x, "<category term=\"{0}\" label=\"{0}\"/>", esc(tag));
        }
        let mut content = b.series_line().unwrap_or_default();
        if let Some(text) = b
            .description
            .as_deref()
            .map(html_to_text)
            .filter(|t| !t.is_empty())
        {
            if !content.is_empty() {
                content.push_str("\n\n");
            }
            content.push_str(&text);
        }
        if !content.is_empty() {
            let _ = writeln!(x, "<content type=\"text\">{}</content>", esc(&content));
        }
        if let Some((version, file)) = &b.cover {
            link(
                x,
                "http://opds-spec.org/image",
                &format!("/cover/{}?v={version}", b.id),
                image_mime(file),
            );
            link(
                x,
                "http://opds-spec.org/image/thumbnail",
                &format!("/thumb/{}?v={version}", b.id),
                "image/webp",
            );
        }
        for (format, file, size) in &b.formats {
            let _ = writeln!(
                x,
                "<link rel=\"http://opds-spec.org/acquisition\" href=\"{}\" type=\"{}\" length=\"{size}\" title=\"{}\"/>",
                esc(&book_href(b.id, *format, file)),
                book_mime(*format),
                format.code()
            );
        }
        x.push_str("</entry>\n");
    }

    fn finish(mut self, kind: &str) -> Response {
        self.xml.push_str("</feed>\n");
        Response::bytes(200, &format!("{kind};charset=utf-8"), self.xml.into_bytes())
    }
}

/// Книга в каталоге и на странице.
pub(super) struct BookEntry {
    pub id: i64,
    pub title: String,
    pub authors: Vec<(i64, String)>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub tags: Vec<String>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub published: Option<String>,
    pub description: Option<String>,
    pub modified_at: i64,
    /// Версия и имя файла обложки.
    pub cover: Option<(i64, String)>,
    /// Форматы в порядке Format::ALL: формат, имя файла, размер.
    pub formats: Vec<(Format, String, i64)>,
}

impl BookEntry {
    /// «Серия [номер]».
    pub fn series_line(&self) -> Option<String> {
        let series = self.series.as_ref()?;
        Some(match self.series_index {
            Some(i) if i.fract() == 0.0 && i.abs() < 1e15 => format!("{series} [{}]", i as i64),
            Some(i) => format!("{series} [{i}]"),
            None => series.clone(),
        })
    }
}

/// Книги по id (в том же порядке; удалённые пропускаются).
pub(super) fn load_books(
    conn: &Connection,
    ids: &[i64],
    with_description: bool,
) -> Result<Vec<BookEntry>> {
    let mut books = Vec::with_capacity(ids.len());
    for &id in ids {
        let found = conn
            .prepare_cached(
                "SELECT b.title, s.name, b.series_index, b.language, b.publisher, b.published,
                        CASE WHEN ?2 THEN b.description END, b.modified_at, c.version, c.file_name
                 FROM books b
                 LEFT JOIN series s ON s.id = b.series_id
                 LEFT JOIN covers c ON c.book_id = b.id
                 WHERE b.id = ?1",
            )?
            .query_row(params![id, with_description], |r| {
                let cover = match (r.get::<_, Option<i64>>(8)?, r.get::<_, Option<String>>(9)?) {
                    (Some(version), Some(file)) => Some((version, file)),
                    _ => None,
                };
                Ok(BookEntry {
                    id,
                    title: r.get(0)?,
                    authors: Vec::new(),
                    series: r.get(1)?,
                    series_index: r.get(2)?,
                    tags: Vec::new(),
                    language: r.get(3)?,
                    publisher: r.get(4)?,
                    published: r.get(5)?,
                    description: r.get(6)?,
                    modified_at: r.get(7)?,
                    cover,
                    formats: Vec::new(),
                })
            })
            .optional()?;
        let Some(mut book) = found else {
            continue;
        };
        let mut stmt = conn.prepare_cached(
            "SELECT a.id, a.name FROM book_authors ba JOIN authors a ON a.id = ba.author_id
             WHERE ba.book_id = ?1 ORDER BY ba.position",
        )?;
        book.authors = stmt
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut stmt = conn.prepare_cached(
            "SELECT t.name FROM book_tags bt JOIN tags t ON t.id = bt.tag_id WHERE bt.book_id = ?1 ORDER BY t.sort",
        )?;
        book.tags = stmt
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut stmt =
            conn.prepare_cached("SELECT format, file_name, size FROM formats WHERE book_id = ?1")?;
        let mut formats: Vec<(Format, String, i64)> = stmt
            .query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?)))?
            .filter_map(|row| {
                let (code, file, size) = row.ok()?;
                Some((Format::from_code(&code)?, file, size))
            })
            .collect();
        formats.sort_by_key(|(f, _, _)| Format::ALL.iter().position(|a| a == f));
        book.formats = formats;
        books.push(book);
    }
    Ok(books)
}

/// Список книг каталога.
enum Listing {
    New,
    Reading,
    All,
    Author(i64),
    Series(i64),
    Tag(i64),
    Shelf(i64),
    Search(String),
}

impl Listing {
    fn href(&self) -> String {
        match self {
            Self::New => "/opds/new".into(),
            Self::Reading => "/opds/reading".into(),
            Self::All => "/opds/all".into(),
            Self::Author(id) => format!("/opds/author/{id}"),
            Self::Series(id) => format!("/opds/series/{id}"),
            Self::Tag(id) => format!("/opds/tag/{id}"),
            Self::Shelf(id) => format!("/opds/shelf/{id}"),
            Self::Search(q) => format!("/opds/search?q={}", encode_param(q)),
        }
    }

    /// Название, сколько всего книг и id книг страницы; None — нет такого автора (серии…).
    fn books(
        &self,
        conn: &Connection,
        labels: &Labels,
        offset: u32,
        limit: u32,
    ) -> Result<Option<(String, i64, Vec<i64>)>> {
        let page = |sql: &str, id: i64| -> Result<Vec<i64>> {
            let mut stmt = conn.prepare_cached(sql)?;
            let ids = stmt.query_map(params![id, limit, offset], |r| r.get(0))?;
            Ok(ids.collect::<rusqlite::Result<_>>()?)
        };
        let count = |sql: &str, id: i64| -> Result<i64> {
            Ok(conn.prepare_cached(sql)?.query_row([id], |r| r.get(0))?)
        };
        let name = |sql: &str, id: i64| -> Result<Option<String>> {
            Ok(conn
                .prepare_cached(sql)?
                .query_row([id], |r| r.get(0))
                .optional()?)
        };
        let newest = Sort {
            column: SortColumn::Added,
            descending: true,
        };
        Ok(Some(match self {
            Self::New => (
                labels.new_books.clone(),
                queries::count_books(conn)?,
                queries::book_ids(conn, newest, "", offset, limit)?,
            ),
            Self::All => (
                labels.all_books.clone(),
                queries::count_books(conn)?,
                queries::book_ids(conn, Sort::default(), "", offset, limit)?,
            ),
            Self::Reading => {
                let reading = ReadStatus::Reading.code();
                (
                    labels.reading.clone(),
                    count("SELECT count(*) FROM books WHERE read_status = ?1", reading)?,
                    // Сначала те, что читали последними.
                    page(
                        "SELECT b.id FROM books b WHERE b.read_status = ?1
                         ORDER BY (SELECT max(p.updated_at) FROM reading_progress p WHERE p.book_id = b.id) DESC,
                                  b.sort_title
                         LIMIT ?2 OFFSET ?3",
                        reading,
                    )?,
                )
            }
            Self::Author(id) => {
                let Some(title) = name("SELECT name FROM authors WHERE id = ?1", *id)? else {
                    return Ok(None);
                };
                (
                    title,
                    count("SELECT count(*) FROM book_authors WHERE author_id = ?1", *id)?,
                    // Книги серий по порядку, затем остальные.
                    page(
                        "SELECT b.id FROM book_authors ba JOIN books b ON b.id = ba.book_id WHERE ba.author_id = ?1
                         ORDER BY b.series_sort, b.series_index, b.sort_title LIMIT ?2 OFFSET ?3",
                        *id,
                    )?,
                )
            }
            Self::Series(id) => {
                let Some(title) = name("SELECT name FROM series WHERE id = ?1", *id)? else {
                    return Ok(None);
                };
                (
                    title,
                    count("SELECT count(*) FROM books WHERE series_id = ?1", *id)?,
                    page(
                        "SELECT id FROM books WHERE series_id = ?1
                         ORDER BY series_index IS NULL, series_index, sort_title LIMIT ?2 OFFSET ?3",
                        *id,
                    )?,
                )
            }
            Self::Tag(id) => {
                let Some(title) = name("SELECT name FROM tags WHERE id = ?1", *id)? else {
                    return Ok(None);
                };
                (
                    title,
                    count("SELECT count(*) FROM book_tags WHERE tag_id = ?1", *id)?,
                    page(
                        "SELECT b.id FROM book_tags bt JOIN books b ON b.id = bt.book_id WHERE bt.tag_id = ?1
                         ORDER BY b.sort_title LIMIT ?2 OFFSET ?3",
                        *id,
                    )?,
                )
            }
            Self::Shelf(id) => {
                let Some(title) = name("SELECT name FROM shelves WHERE id = ?1", *id)? else {
                    return Ok(None);
                };
                (
                    title,
                    count("SELECT count(*) FROM book_shelves WHERE shelf_id = ?1", *id)?,
                    page(
                        "SELECT b.id FROM book_shelves bs JOIN books b ON b.id = bs.book_id WHERE bs.shelf_id = ?1
                         ORDER BY b.sort_title LIMIT ?2 OFFSET ?3",
                        *id,
                    )?,
                )
            }
            Self::Search(q) => (
                fill(&labels.search_results, &[("query", q)]),
                queries::count_matching(conn, q)?,
                queries::book_ids(conn, Sort::default(), q, offset, limit)?,
            ),
        }))
    }
}

fn books_feed(
    conn: &Connection,
    lib_id: &str,
    labels: &Labels,
    listing: &Listing,
    page: u32,
) -> Result<Option<Response>> {
    let offset = (page - 1) * BOOKS_PAGE;
    let Some((title, total, ids)) = listing.books(conn, labels, offset, BOOKS_PAGE)? else {
        return Ok(None);
    };
    let href = listing.href();
    let mut feed = Feed::new(lib_id, &page_href(&href, page), &title, ACQUISITION);
    let total = usize::try_from(total).unwrap_or(0);
    feed.pages(
        &href,
        ACQUISITION,
        page,
        BOOKS_PAGE as usize,
        ids.len(),
        total,
    );
    for book in load_books(conn, &ids, true)? {
        feed.book(&book);
    }
    Ok(Some(feed.finish(ACQUISITION)))
}

/// Авторы, серии, теги, полки.
#[derive(Clone, Copy)]
enum Kind {
    Authors,
    Series,
    Tags,
    Shelves,
}

impl Kind {
    fn href(self) -> &'static str {
        match self {
            Self::Authors => "/opds/authors",
            Self::Series => "/opds/series",
            Self::Tags => "/opds/tags",
            Self::Shelves => "/opds/shelves",
        }
    }

    fn item_href(self, id: i64) -> String {
        match self {
            Self::Authors => format!("/opds/author/{id}"),
            Self::Series => format!("/opds/series/{id}"),
            Self::Tags => format!("/opds/tag/{id}"),
            Self::Shelves => format!("/opds/shelf/{id}"),
        }
    }

    fn title(self, labels: &Labels) -> &str {
        match self {
            Self::Authors => &labels.authors,
            Self::Series => &labels.series,
            Self::Tags => &labels.tags,
            Self::Shelves => &labels.shelves,
        }
    }

    /// id, имя, ключ сортировки и число книг — только с книгами, в порядке списка программы.
    fn sql(self) -> &'static str {
        match self {
            Self::Authors => {
                "SELECT a.id, a.name, a.sort, count(*) FROM authors a JOIN book_authors ba ON ba.author_id = a.id
                 GROUP BY a.id ORDER BY a.sort, a.name"
            }
            Self::Series => {
                "SELECT s.id, s.name, s.sort, count(*) FROM series s JOIN books b ON b.series_id = s.id
                 GROUP BY s.id ORDER BY s.sort"
            }
            Self::Tags => {
                "SELECT t.id, t.name, t.sort, count(*) FROM tags t JOIN book_tags bt ON bt.tag_id = t.id
                 GROUP BY t.id ORDER BY t.sort"
            }
            Self::Shelves => {
                "SELECT s.id, s.name, s.sort, count(*) FROM shelves s JOIN book_shelves bs ON bs.shelf_id = s.id
                 GROUP BY s.id ORDER BY s.sort"
            }
        }
    }
}

struct Item {
    id: i64,
    name: String,
    sort: String,
    count: i64,
}

impl Item {
    /// Первая буква (Ё — с Е); не буква — «#».
    fn initial(&self) -> String {
        let key = if self.sort.trim().is_empty() {
            &self.name
        } else {
            &self.sort
        };
        match key.chars().find(|c| c.is_alphanumeric()) {
            Some(c) if c.is_alphabetic() => {
                let upper: String = c.to_uppercase().collect();
                if upper == "Ё" { "Е".into() } else { upper }
            }
            _ => "#".into(),
        }
    }
}

fn items_feed(
    conn: &Connection,
    lib_id: &str,
    labels: &Labels,
    kind: Kind,
    letter: Option<&str>,
    page: u32,
) -> Result<Response> {
    let mut stmt = conn.prepare_cached(kind.sql())?;
    let items: Vec<Item> = stmt
        .query_map([], |r| {
            Ok(Item {
                id: r.get(0)?,
                name: r.get(1)?,
                sort: r.get(2)?,
                count: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let (href, title, selected): (String, String, Vec<&Item>) = match letter {
        Some(letter) => (
            format!("{}?letter={}", kind.href(), encode_param(letter)),
            format!("{}: {letter}", kind.title(labels)),
            items.iter().filter(|i| i.initial() == letter).collect(),
        ),
        None if items.len() > ITEMS_PAGE => return Ok(letters_feed(lib_id, labels, kind, &items)),
        None => (
            kind.href().to_string(),
            kind.title(labels).to_string(),
            items.iter().collect(),
        ),
    };
    let mut feed = Feed::new(lib_id, &page_href(&href, page), &title, NAVIGATION);
    let start = (page as usize - 1) * ITEMS_PAGE;
    let shown = selected.len().saturating_sub(start).min(ITEMS_PAGE);
    feed.pages(&href, NAVIGATION, page, ITEMS_PAGE, shown, selected.len());
    for item in selected.iter().skip(start).take(ITEMS_PAGE) {
        let count = fill(&labels.books_count, &[("count", &item.count.to_string())]);
        feed.entry(
            &kind.item_href(item.id),
            &item.name,
            Some(&count),
            ACQUISITION,
        );
    }
    Ok(feed.finish(NAVIGATION))
}

/// Первые буквы списка: у каждой — первый и последний пункт.
fn letters_feed(lib_id: &str, labels: &Labels, kind: Kind, items: &[Item]) -> Response {
    let mut groups: Vec<(String, &str, &str)> = Vec::new();
    for item in items {
        let letter = item.initial();
        match groups.iter_mut().find(|(l, _, _)| *l == letter) {
            Some(group) => group.2 = &item.name,
            None => groups.push((letter, &item.name, &item.name)),
        }
    }
    let mut feed = Feed::new(lib_id, kind.href(), kind.title(labels), NAVIGATION);
    for (letter, first, last) in &groups {
        let range = if first == last {
            (*first).to_string()
        } else {
            format!("{first} — {last}")
        };
        let href = format!("{}?letter={}", kind.href(), encode_param(letter));
        feed.entry(&href, letter, Some(&range), NAVIGATION);
    }
    feed.finish(NAVIGATION)
}

fn root(conn: &Connection, lib_id: &str, labels: &Labels) -> Result<Response> {
    let scalar =
        |sql: &str| -> Result<i64> { Ok(conn.prepare_cached(sql)?.query_row([], |r| r.get(0))?) };
    let books_count = |n: i64| fill(&labels.books_count, &[("count", &n.to_string())]);
    let total = queries::count_books(conn)?;
    let reading: i64 = conn
        .prepare_cached("SELECT count(*) FROM books WHERE read_status = ?1")?
        .query_row([ReadStatus::Reading.code()], |r| r.get(0))?;
    let mut feed = Feed::new(lib_id, "/opds", &labels.catalog, NAVIGATION);
    feed.entry(
        "/opds/new",
        &labels.new_books,
        Some(&books_count(total)),
        ACQUISITION,
    );
    if reading > 0 {
        feed.entry(
            "/opds/reading",
            &labels.reading,
            Some(&books_count(reading)),
            ACQUISITION,
        );
    }
    feed.entry(
        "/opds/all",
        &labels.all_books,
        Some(&books_count(total)),
        ACQUISITION,
    );
    feed.entry(Kind::Authors.href(), &labels.authors, None, NAVIGATION);
    if scalar("SELECT EXISTS (SELECT 1 FROM books WHERE series_id IS NOT NULL)")? != 0 {
        feed.entry(Kind::Series.href(), &labels.series, None, NAVIGATION);
    }
    if scalar("SELECT EXISTS (SELECT 1 FROM book_tags)")? != 0 {
        feed.entry(Kind::Tags.href(), &labels.tags, None, NAVIGATION);
    }
    if scalar("SELECT EXISTS (SELECT 1 FROM book_shelves)")? != 0 {
        feed.entry(Kind::Shelves.href(), &labels.shelves, None, NAVIGATION);
    }
    Ok(feed.finish(NAVIGATION))
}

/// Описание поиска OpenSearch: адрес — полный (некоторые читалки не дополняют путь от корня).
fn opensearch(labels: &Labels, req: &Request) -> Response {
    let base = req
        .header("Host")
        .map(|h| format!("http://{h}"))
        .unwrap_or_default();
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<OpenSearchDescription xmlns="http://a9.com/-/spec/opensearch/1.1/">
<ShortName>BurmaReader</ShortName>
<Description>{}</Description>
<InputEncoding>UTF-8</InputEncoding>
<OutputEncoding>UTF-8</OutputEncoding>
<Url type="{ACQUISITION}" template="{}/opds/search?q={{searchTerms}}"/>
</OpenSearchDescription>
"#,
        esc(&labels.search_description),
        esc(&base)
    );
    Response::bytes(
        200,
        &format!("{OPENSEARCH};charset=utf-8"),
        xml.into_bytes(),
    )
}

pub(super) fn handle(
    ctx: &Context,
    lib: &Library,
    labels: &Labels,
    req: &Request,
    rest: &[&str],
) -> Result<Option<Response>> {
    if rest == ["opensearch.xml"] {
        return Ok(Some(opensearch(labels, req)));
    }
    let page = page_param(req);
    let letter = req.param("letter");
    let search = match rest {
        ["search"] => req.param("q"),
        ["search", terms] => decode_component(terms, false),
        _ => None,
    }
    .map(|q| q.trim().to_string())
    .filter(|q| !q.is_empty());
    ctx.with_conn(lib, |conn| {
        let conn: &Connection = conn;
        let lib_id = lib.id();
        let books = |listing: Listing| books_feed(conn, lib_id, labels, &listing, page);
        let items =
            |kind: Kind| items_feed(conn, lib_id, labels, kind, letter.as_deref(), page).map(Some);
        let id = |s: &str| s.parse::<i64>().ok();
        match rest {
            [] | [""] => root(conn, lib_id, labels).map(Some),
            ["new"] => books(Listing::New),
            ["reading"] => books(Listing::Reading),
            ["all"] => books(Listing::All),
            ["search"] | ["search", _] => match search {
                Some(q) => books(Listing::Search(q)),
                None => root(conn, lib_id, labels).map(Some),
            },
            ["authors"] => items(Kind::Authors),
            ["series"] => items(Kind::Series),
            ["tags"] => items(Kind::Tags),
            ["shelves"] => items(Kind::Shelves),
            ["author", n] => id(n).map_or(Ok(None), |id| books(Listing::Author(id))),
            ["series", n] => id(n).map_or(Ok(None), |id| books(Listing::Series(id))),
            ["tag", n] => id(n).map_or(Ok(None), |id| books(Listing::Tag(id))),
            ["shelf", n] => id(n).map_or(Ok(None), |id| books(Listing::Shelf(id))),
            _ => Ok(None),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_by_first_letter() {
        let item = |name: &str, sort: &str| Item {
            id: 1,
            name: name.into(),
            sort: sort.into(),
            count: 1,
        };
        assert_eq!(item("Ёлкин", "ёлкин").initial(), "Е");
        assert_eq!(item("«Аргонавты»", "").initial(), "А");
        assert_eq!(item("1984", "1984").initial(), "#");
        assert_eq!(item("tolkien", "tolkien").initial(), "T");
        assert_eq!(
            page_href("/opds/authors?letter=%D0%90", 2),
            "/opds/authors?letter=%D0%90&page=2"
        );
        assert_eq!(page_href("/opds/new", 1), "/opds/new");
    }
}

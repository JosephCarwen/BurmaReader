//! Чтение из базы для интерфейса.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SortColumn {
    #[default]
    Title,
    Added,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sort {
    pub column: SortColumn,
    pub descending: bool,
}

impl Sort {
    /// ORDER BY по индексу; id в конце делает порядок однозначным.
    fn order_by(self) -> &'static str {
        match (self.column, self.descending) {
            (SortColumn::Title, false) => "b.sort_title ASC, b.id ASC",
            (SortColumn::Title, true) => "b.sort_title DESC, b.id DESC",
            (SortColumn::Added, false) => "b.added_at ASC, b.id ASC",
            (SortColumn::Added, true) => "b.added_at DESC, b.id DESC",
        }
    }
}

/// Строка таблицы книг.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookRow {
    pub id: i64,
    pub title: String,
    pub authors: String,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub rating: u8,
    pub tags: String,
    pub formats: String,
    pub size: i64,
    pub added_at: i64,
    /// Версия обложки или null, если обложки нет.
    pub cover: Option<i64>,
}

pub fn count_books(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("SELECT count(*) FROM books", [], |r| r.get(0))?)
}

pub fn list_books(conn: &Connection, sort: Sort, offset: u32, limit: u32) -> Result<Vec<BookRow>> {
    let sql = format!(
        "SELECT b.id, b.title,
            (SELECT group_concat(a.name, ' & ' ORDER BY ba.position)
               FROM book_authors ba JOIN authors a ON a.id = ba.author_id WHERE ba.book_id = b.id),
            s.name, b.series_index, b.rating,
            (SELECT group_concat(t.name, ', ' ORDER BY t.sort)
               FROM book_tags bt JOIN tags t ON t.id = bt.tag_id WHERE bt.book_id = b.id),
            (SELECT group_concat(f.format, ', ' ORDER BY f.format) FROM formats f WHERE f.book_id = b.id),
            (SELECT max(f.size) FROM formats f WHERE f.book_id = b.id),
            b.added_at, c.version
         FROM books b
         LEFT JOIN series s ON s.id = b.series_id
         LEFT JOIN covers c ON c.book_id = b.id
         ORDER BY {} LIMIT ?1 OFFSET ?2",
        sort.order_by()
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(params![limit, offset], |r| {
        Ok(BookRow {
            id: r.get(0)?,
            title: r.get(1)?,
            authors: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            series: r.get(3)?,
            series_index: r.get(4)?,
            rating: r.get(5)?,
            tags: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
            formats: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
            size: r.get::<_, Option<i64>>(8)?.unwrap_or(0),
            added_at: r.get(9)?,
            cover: r.get(10)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// id книг диапазона строк (для выделения с Shift и «выделить всё»).
pub fn book_ids(conn: &Connection, sort: Sort, offset: u32, limit: u32) -> Result<Vec<i64>> {
    let sql = format!(
        "SELECT b.id FROM books b ORDER BY {} LIMIT ?1 OFFSET ?2",
        sort.order_by()
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let ids = stmt.query_map(params![limit, offset], |r| r.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatInfo {
    pub format: String,
    pub size: i64,
    pub file_name: String,
}

/// Всё о книге для панели подробностей.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookDetails {
    pub id: i64,
    pub title: String,
    pub authors: Vec<String>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub rating: u8,
    pub tags: Vec<String>,
    pub formats: Vec<FormatInfo>,
    pub description: Option<String>,
    pub publisher: Option<String>,
    pub language: Option<String>,
    pub published: Option<String>,
    pub isbn: Option<String>,
    pub added_at: i64,
    pub cover: Option<i64>,
    pub path: String,
}

pub fn book_details(conn: &Connection, id: i64) -> Result<BookDetails> {
    let mut details = conn
        .query_row(
            "SELECT b.id, b.title, s.name, b.series_index, b.rating, b.description, b.publisher, b.language,
                    b.published, b.isbn, b.added_at, c.version, b.path
             FROM books b
             LEFT JOIN series s ON s.id = b.series_id
             LEFT JOIN covers c ON c.book_id = b.id
             WHERE b.id = ?1",
            [id],
            |r| {
                Ok(BookDetails {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    authors: Vec::new(),
                    series: r.get(2)?,
                    series_index: r.get(3)?,
                    rating: r.get(4)?,
                    tags: Vec::new(),
                    formats: Vec::new(),
                    description: r.get(5)?,
                    publisher: r.get(6)?,
                    language: r.get(7)?,
                    published: r.get(8)?,
                    isbn: r.get(9)?,
                    added_at: r.get(10)?,
                    cover: r.get(11)?,
                    path: r.get(12)?,
                })
            },
        )
        .optional()?
        .ok_or(Error::NotFound)?;
    details.authors = strings(
        conn,
        "SELECT a.name FROM book_authors ba JOIN authors a ON a.id = ba.author_id WHERE ba.book_id = ?1 ORDER BY ba.position",
        id,
    )?;
    details.tags = strings(
        conn,
        "SELECT t.name FROM book_tags bt JOIN tags t ON t.id = bt.tag_id WHERE bt.book_id = ?1 ORDER BY t.sort",
        id,
    )?;
    let mut stmt = conn.prepare_cached(
        "SELECT format, size, file_name FROM formats WHERE book_id = ?1 ORDER BY format",
    )?;
    details.formats = stmt
        .query_map([id], |r| {
            Ok(FormatInfo {
                format: r.get(0)?,
                size: r.get(1)?,
                file_name: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(details)
}

fn strings(conn: &Connection, sql: &str, id: i64) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let values = stmt.query_map([id], |r| r.get(0))?;
    Ok(values.collect::<rusqlite::Result<_>>()?)
}

#[derive(Debug, Serialize)]
pub struct FilterItem {
    pub name: String,
    pub count: i64,
}

#[derive(Debug, Serialize)]
pub struct FilterCategory {
    pub key: &'static str,
    pub items: Vec<FilterItem>,
}

/// Дерево фильтров: значения категорий и число книг у каждого.
pub fn filter_tree(conn: &Connection) -> Result<Vec<FilterCategory>> {
    let queries: [(&'static str, &str); 5] = [
        (
            "authors",
            "SELECT a.name, count(*) FROM authors a JOIN book_authors ba ON ba.author_id = a.id
             GROUP BY a.id ORDER BY a.sort, a.name",
        ),
        (
            "series",
            "SELECT s.name, count(*) FROM series s JOIN books b ON b.series_id = s.id GROUP BY s.id ORDER BY s.sort",
        ),
        (
            "tags",
            "SELECT t.name, count(*) FROM tags t JOIN book_tags bt ON bt.tag_id = t.id GROUP BY t.id ORDER BY t.sort",
        ),
        (
            "formats",
            "SELECT format, count(*) FROM formats GROUP BY format ORDER BY format",
        ),
        (
            "rating",
            "SELECT CAST(rating AS TEXT), count(*) FROM books GROUP BY rating ORDER BY rating DESC",
        ),
    ];
    queries
        .into_iter()
        .map(|(key, sql)| {
            let mut stmt = conn.prepare_cached(sql)?;
            let items = stmt
                .query_map([], |r| {
                    Ok(FilterItem {
                        name: r.get(0)?,
                        count: r.get(1)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            Ok(FilterCategory { key, items })
        })
        .collect()
}

/// Папка книги и имя файла оригинала обложки.
pub fn cover_file(conn: &Connection, book_id: i64) -> Result<Option<(String, String)>> {
    Ok(conn
        .query_row(
            "SELECT b.path, c.file_name FROM covers c JOIN books b ON b.id = c.book_id WHERE c.book_id = ?1",
            [book_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

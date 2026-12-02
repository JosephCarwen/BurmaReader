//! Чтение из базы для интерфейса.

use std::collections::HashMap;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params_from_iter};
use serde::{Deserialize, Serialize};

use super::custom;
use super::search::{self, Filter};
use super::searches::{self, SearchKind};
use super::shelves::{self, ReadStatus};
use crate::error::{Error, Result};

/// Столбец сортировки: из интерфейса приходит имя (`"title"`) или `{ "custom": id }`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortColumn {
    #[default]
    Title,
    Authors,
    Series,
    Rating,
    Tags,
    Formats,
    Size,
    Added,
    Publisher,
    Published,
    Language,
    Status,
    Shelves,
    /// Свой столбец (id).
    Custom(i64),
}

impl<'de> Deserialize<'de> for SortColumn {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        enum Named {
            Title,
            Authors,
            Series,
            Rating,
            Tags,
            Formats,
            Size,
            Added,
            Publisher,
            Published,
            Language,
            Status,
            Shelves,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Named(Named),
            Custom { custom: i64 },
        }
        Ok(match Repr::deserialize(d)? {
            Repr::Custom { custom } => Self::Custom(custom),
            Repr::Named(n) => match n {
                Named::Title => Self::Title,
                Named::Authors => Self::Authors,
                Named::Series => Self::Series,
                Named::Rating => Self::Rating,
                Named::Tags => Self::Tags,
                Named::Formats => Self::Formats,
                Named::Size => Self::Size,
                Named::Added => Self::Added,
                Named::Publisher => Self::Publisher,
                Named::Published => Self::Published,
                Named::Language => Self::Language,
                Named::Status => Self::Status,
                Named::Shelves => Self::Shelves,
            },
        })
    }
}

impl SortColumn {
    /// Выражения ключа сортировки (у каждого есть индекс) и можно ли листать keyset-курсором:
    /// для столбцов с NULL сравнение кортежей не работает, там остаётся OFFSET.
    fn keys(self) -> (&'static [&'static str], bool) {
        match self {
            Self::Title => (&["b.sort_title"], true),
            Self::Authors => (&["b.author_sort", "b.sort_title"], true),
            Self::Series => (&["b.series_sort"], true),
            Self::Rating => (&["b.rating"], true),
            Self::Tags => (&["b.tags_sort"], true),
            Self::Formats => (&["b.formats_sort"], true),
            Self::Size => (&["b.size"], true),
            Self::Added => (&["b.added_at"], true),
            Self::Publisher => (&["b.publisher"], false),
            Self::Published => (&["b.published"], false),
            Self::Language => (&["b.language"], false),
            // Внутри статуса — по названию (индекс books_read_status).
            Self::Status => (&["b.read_status", "b.sort_title"], true),
            Self::Shelves => (&["b.shelves_sort"], true),
            // Ключ custom_values: у пустых значений тоже есть (EMPTY_SORT).
            Self::Custom(_) => (&["b.sort"], true),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sort {
    pub column: SortColumn,
    pub descending: bool,
}

/// Позиция после последней строки страницы: следующая страница начинается сразу за ней
/// (keyset-пагинация, без OFFSET). Действительна, пока не изменились данные, сортировка и поиск.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cursor {
    keys: Vec<serde_json::Value>,
    id: i64,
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
    pub publisher: Option<String>,
    pub published: Option<String>,
    pub language: Option<String>,
    /// Версия обложки или null, если обложки нет.
    pub cover: Option<i64>,
    pub status: ReadStatus,
    /// Полки через запятую.
    pub shelves: String,
    /// Свои столбцы: имя для поиска → значение (пустые не передаются).
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub custom: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookPage {
    pub rows: Vec<BookRow>,
    /// Курсор для следующей страницы (если сортировка его поддерживает).
    pub next: Option<Cursor>,
    /// Сколько книг подходит под поиск (если просили).
    pub total: Option<i64>,
}

/// Число книг в библиотеке.
pub fn count_books(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("SELECT count(*) FROM books", [], |r| r.get(0))?)
}

/// Условие для строки поиска; сохранённые поиски (`search:имя`) берутся из базы.
fn filter(conn: &Connection, query: &str) -> Filter {
    let columns = custom::list(conn).unwrap_or_default();
    search::filter_with(
        query,
        &|name| {
            searches::get(conn, SearchKind::Saved, name)
                .ok()
                .flatten()
                .map(|s| s.query)
        },
        &columns,
    )
}

/// Число книг, подходящих под строку поиска.
pub fn count_matching(conn: &Connection, query: &str) -> Result<i64> {
    count(conn, &filter(conn, query))
}

fn count(conn: &Connection, filter: &Filter) -> Result<i64> {
    let sql = format!("SELECT count(*) FROM books b{}", filter.where_clause());
    Ok(conn
        .prepare_cached(&sql)?
        .query_row(params_from_iter(&filter.params), |r| r.get(0))?)
}

/// Страница книг: строки по поиску и сортировке, начиная с `offset` или сразу после `after`.
pub fn list_books(
    conn: &Connection,
    sort: Sort,
    query: &str,
    offset: u32,
    limit: u32,
    after: Option<&Cursor>,
    with_total: bool,
) -> Result<BookPage> {
    let filter = filter(conn, query);
    let (ids, next) = page_ids(conn, sort, &filter, offset, limit, after)?;
    let rows = rows_by_ids(conn, &ids)?;
    let total = if with_total {
        Some(count(conn, &filter)?)
    } else {
        None
    };
    Ok(BookPage { rows, next, total })
}

/// id книг диапазона строк (для выделения с Shift и «выделить всё»).
pub fn book_ids(
    conn: &Connection,
    sort: Sort,
    query: &str,
    offset: u32,
    limit: u32,
) -> Result<Vec<i64>> {
    Ok(page_ids(conn, sort, &filter(conn, query), offset, limit, None)?.0)
}

/// Первый шаг выдачи: только id и ключи сортировки (по индексу, без тяжёлых подзапросов).
fn page_ids(
    conn: &Connection,
    sort: Sort,
    filter: &Filter,
    offset: u32,
    limit: u32,
    after: Option<&Cursor>,
) -> Result<(Vec<i64>, Option<Cursor>)> {
    let (keys, keyset) = sort.column.keys();
    let dir = if sort.descending { "DESC" } else { "ASC" };
    let order: Vec<String> = keys
        .iter()
        .chain(&["b.id"])
        .map(|k| format!("{k} {dir}"))
        .collect();

    let mut filter = filter.clone();
    let cursor = after.filter(|c| keyset && c.keys.len() == keys.len());
    if let Some(cursor) = cursor {
        let columns = keys
            .iter()
            .chain(&["b.id"])
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        let placeholders = vec!["?"; keys.len() + 1].join(", ");
        let cmp = if sort.descending { "<" } else { ">" };
        filter
            .conditions
            .push(format!("({columns}) {cmp} ({placeholders})"));
        filter.params.extend(cursor.keys.iter().map(json_to_sql));
        filter.params.push(Value::Integer(cursor.id));
    }
    let from = match sort.column {
        // Свой столбец: его строки под именем b (id и sort) — по индексу (column_id, sort, book_id),
        // без чтения таблицы книг. Условия поиска обращаются только к b.id.
        SortColumn::Custom(column) => format!(
            "(SELECT cv.book_id AS id, cv.sort AS sort FROM custom_values cv WHERE cv.column_id = {column}) b"
        ),
        _ => "books b".to_string(),
    };
    let sql = format!(
        "SELECT b.id, {} FROM {from}{} ORDER BY {} LIMIT ? OFFSET ?",
        keys.join(", "),
        filter.where_clause(),
        order.join(", ")
    );
    let mut params = filter.params;
    params.push(Value::Integer(i64::from(limit)));
    params.push(Value::Integer(if cursor.is_some() {
        0
    } else {
        i64::from(offset)
    }));

    let mut stmt = conn.prepare_cached(&sql)?;
    let mut rows = stmt.query(params_from_iter(&params))?;
    let mut ids = Vec::with_capacity(limit.min(1024) as usize);
    let mut last_keys = Vec::new();
    while let Some(row) = rows.next()? {
        ids.push(row.get::<_, i64>(0)?);
        last_keys = (1..=keys.len())
            .map(|i| row.get::<_, Value>(i))
            .collect::<rusqlite::Result<_>>()?;
    }
    let next = match ids.last() {
        Some(&id) if keyset && ids.len() == limit as usize => Some(Cursor {
            keys: last_keys.iter().map(sql_to_json).collect(),
            id,
        }),
        _ => None,
    };
    Ok((ids, next))
}

/// Второй шаг выдачи: полные строки для id страницы в том же порядке.
fn rows_by_ids(conn: &Connection, ids: &[i64]) -> Result<Vec<BookRow>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT b.id, b.title,
            (SELECT group_concat(a.name, ' & ' ORDER BY ba.position)
               FROM book_authors ba JOIN authors a ON a.id = ba.author_id WHERE ba.book_id = b.id),
            s.name, b.series_index, b.rating,
            (SELECT group_concat(t.name, ', ' ORDER BY t.sort)
               FROM book_tags bt JOIN tags t ON t.id = bt.tag_id WHERE bt.book_id = b.id),
            (SELECT group_concat(f.format, ', ' ORDER BY f.format) FROM formats f WHERE f.book_id = b.id),
            b.size, b.added_at, b.publisher, b.published, b.language, c.version, b.read_status,
            (SELECT group_concat(sh.name, ', ' ORDER BY sh.sort)
               FROM book_shelves bs JOIN shelves sh ON sh.id = bs.shelf_id WHERE bs.book_id = b.id)
         FROM books b
         LEFT JOIN series s ON s.id = b.series_id
         LEFT JOIN covers c ON c.book_id = b.id
         WHERE b.id IN ({})",
        vec!["?"; ids.len()].join(",")
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let mut by_id: HashMap<i64, BookRow> = stmt
        .query_map(params_from_iter(ids), |r| {
            Ok(BookRow {
                id: r.get(0)?,
                title: r.get(1)?,
                authors: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                series: r.get(3)?,
                series_index: r.get(4)?,
                rating: r.get(5)?,
                tags: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                formats: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                size: r.get(8)?,
                added_at: r.get(9)?,
                publisher: r.get(10)?,
                published: r.get(11)?,
                language: r.get(12)?,
                cover: r.get(13)?,
                status: r.get(14)?,
                shelves: r.get::<_, Option<String>>(15)?.unwrap_or_default(),
                custom: HashMap::new(),
            })
        })?
        .map(|row| row.map(|r| (r.id, r)))
        .collect::<rusqlite::Result<_>>()?;
    let mut custom = custom::row_values(conn, ids)?;
    Ok(ids
        .iter()
        .filter_map(|id| {
            let mut row = by_id.remove(id)?;
            row.custom = custom.remove(id).unwrap_or_default();
            Some(row)
        })
        .collect())
}

fn sql_to_json(value: &Value) -> serde_json::Value {
    match value {
        Value::Integer(i) => (*i).into(),
        Value::Real(f) => serde_json::Number::from_f64(*f)
            .map_or(serde_json::Value::Null, serde_json::Value::Number),
        Value::Text(s) => s.clone().into(),
        Value::Null | Value::Blob(_) => serde_json::Value::Null,
    }
}

fn json_to_sql(value: &serde_json::Value) -> Value {
    match value {
        serde_json::Value::Number(n) => n
            .as_i64()
            .map_or_else(|| Value::Real(n.as_f64().unwrap_or(0.0)), Value::Integer),
        serde_json::Value::String(s) => Value::Text(s.clone()),
        _ => Value::Null,
    }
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
    pub status: ReadStatus,
    /// Когда поставлен статус (секунды Unix).
    pub status_at: Option<i64>,
    pub shelves: Vec<String>,
    /// Свои столбцы: имя для поиска → значение (у тегов — список).
    pub custom: HashMap<String, serde_json::Value>,
    /// Чтение книги (None — не читали).
    pub reading: Option<super::reading::BookReading>,
}

pub fn book_details(conn: &Connection, id: i64) -> Result<BookDetails> {
    let mut details = conn
        .query_row(
            "SELECT b.id, b.title, s.name, b.series_index, b.rating, b.description, b.publisher, b.language,
                    b.published, b.isbn, b.added_at, c.version, b.path, b.read_status, b.read_status_at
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
                    status: r.get(13)?,
                    status_at: r.get(14)?,
                    shelves: Vec::new(),
                    custom: HashMap::new(),
                    reading: None,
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
    details.shelves = strings(conn, shelves::BOOK_SHELVES, id)?;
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
    details.custom = custom::book_values(conn, id)?;
    details.reading = super::reading::book_reading(conn, id)?;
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
    /// Категория (`authors`, …) или свой столбец (`#имя`).
    pub key: String,
    pub items: Vec<FilterItem>,
}

/// Дерево фильтров: значения категорий и число книг у каждого — среди книг, подходящих
/// под `scope` (поиск текущей виртуальной библиотеки; пустой — вся библиотека).
pub fn filter_tree(conn: &Connection, scope: &str) -> Result<Vec<FilterCategory>> {
    let scope = filter(conn, scope);
    let scoped = !scope.conditions.is_empty();
    if scoped {
        // Книги виртуальной библиотеки — один раз во временную таблицу соединения, а не
        // подзапросом в каждой из шести категорий.
        conn.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS scope_books (id INTEGER PRIMARY KEY);
             DELETE FROM temp.scope_books;",
        )?;
        conn.prepare_cached(&format!(
            "INSERT INTO temp.scope_books SELECT b.id FROM books b{}",
            scope.where_clause()
        ))?
        .execute(params_from_iter(&scope.params))?;
    }
    // `+`: SQLite идёт по индексу категории и сверяет книгу с таблицей, а не перебирает книги
    // по одной (чтение строк книг вразброс в разы медленнее).
    let within = |column: &str, joiner: &str| {
        if scoped {
            format!(" {joiner} +{column} IN temp.scope_books")
        } else {
            String::new()
        }
    };
    let mut queries: Vec<(String, String)> = vec![
        (
            "authors".to_string(),
            format!(
                "SELECT a.name, count(*) FROM authors a JOIN book_authors ba ON ba.author_id = a.id{}
                 GROUP BY a.id ORDER BY a.sort, a.name",
                within("ba.book_id", "WHERE")
            ),
        ),
        (
            "series".to_string(),
            format!(
                "SELECT s.name, count(*) FROM series s JOIN books b ON b.series_id = s.id{}
                 GROUP BY s.id ORDER BY s.sort",
                within("b.id", "WHERE")
            ),
        ),
        (
            "tags".to_string(),
            format!(
                "SELECT t.name, count(*) FROM tags t JOIN book_tags bt ON bt.tag_id = t.id{}
                 GROUP BY t.id ORDER BY t.sort",
                within("bt.book_id", "WHERE")
            ),
        ),
        // Издатели — без учёта регистра и «ё», как в поиске: одно написание на ключ.
        (
            "publishers".to_string(),
            format!(
                "SELECT min(b.publisher), count(*) FROM books b WHERE b.publisher_key IS NOT NULL{}
                 GROUP BY b.publisher_key ORDER BY b.publisher_key",
                within("b.id", "AND")
            ),
        ),
        (
            "formats".to_string(),
            format!(
                "SELECT f.format, count(*) FROM formats f{} GROUP BY f.format ORDER BY f.format",
                within("f.book_id", "WHERE")
            ),
        ),
        (
            "rating".to_string(),
            format!(
                "SELECT CAST(b.rating AS TEXT), count(*) FROM books b{} GROUP BY b.rating ORDER BY b.rating DESC",
                within("b.id", "WHERE")
            ),
        ),
        // Статусы — именами для поиска (status:read), книги без статуса не показываются.
        (
            "status".to_string(),
            format!(
                "SELECT CASE b.read_status WHEN 1 THEN 'want' WHEN 2 THEN 'reading' ELSE 'read' END, count(*)
                 FROM books b WHERE b.read_status > 0{} GROUP BY b.read_status ORDER BY b.read_status",
                within("b.id", "AND")
            ),
        ),
        // Полки — все, и пустые: их заводит читатель.
        (
            "shelves".to_string(),
            format!(
                "SELECT sh.name, count(bs.book_id) FROM shelves sh
                 LEFT JOIN book_shelves bs ON bs.shelf_id = sh.id{}
                 GROUP BY sh.id ORDER BY sh.sort",
                within("bs.book_id", "AND")
            ),
        ),
    ];
    // Свои столбцы со справочником значений (текст, теги, перечисление).
    for column in custom::list(conn)?
        .into_iter()
        .filter(|c| c.kind.has_items())
    {
        queries.push((
            format!("#{}", column.label),
            format!(
                "SELECT ci.name, count(*) FROM custom_items ci JOIN custom_links cl ON cl.item_id = ci.id
                 WHERE ci.column_id = {}{} GROUP BY ci.id ORDER BY ci.sort",
                column.id,
                within("cl.book_id", "AND")
            ),
        ));
    }
    queries
        .into_iter()
        .map(|(key, sql)| {
            let mut stmt = conn.prepare_cached(&sql)?;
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

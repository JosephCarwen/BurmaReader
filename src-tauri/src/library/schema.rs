//! Схема базы и миграции. Версия схемы хранится в PRAGMA user_version.

use rusqlite::{Connection, OptionalExtension};

use crate::error::{Error, Result};

/// Миграции по порядку; индекс + 1 = версия схемы после применения. Существующие не менять.
const MIGRATIONS: &[&str] = &[MIGRATION_1];

const MIGRATION_1: &str = r"
CREATE TABLE meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE authors (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    sort TEXT NOT NULL
);
CREATE INDEX authors_sort ON authors(sort);

-- Серии и теги уникальны без учёта регистра и «ё»: sort = fold(name).
CREATE TABLE series (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    sort TEXT NOT NULL UNIQUE
);

CREATE TABLE tags (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    sort TEXT NOT NULL UNIQUE
);

-- AUTOINCREMENT: id удалённых книг не переиспользуются (на id завязаны папки и кэш обложек).
CREATE TABLE books (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    sort_title TEXT NOT NULL,
    author_sort TEXT NOT NULL,
    series_id INTEGER REFERENCES series(id) ON DELETE SET NULL,
    series_index REAL,
    rating INTEGER NOT NULL DEFAULT 0 CHECK (rating BETWEEN 0 AND 5),
    description TEXT,
    publisher TEXT,
    language TEXT,
    published TEXT,
    isbn TEXT,
    path TEXT NOT NULL,
    dedup_key TEXT NOT NULL,
    added_at INTEGER NOT NULL,
    modified_at INTEGER NOT NULL
);
CREATE INDEX books_sort_title ON books(sort_title, id);
CREATE INDEX books_author_sort ON books(author_sort, id);
CREATE INDEX books_added ON books(added_at, id);
CREATE INDEX books_series ON books(series_id, series_index);
CREATE INDEX books_rating ON books(rating);
CREATE INDEX books_dedup ON books(dedup_key);

CREATE TABLE book_authors (
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    author_id INTEGER NOT NULL REFERENCES authors(id),
    position INTEGER NOT NULL,
    PRIMARY KEY (book_id, author_id)
) WITHOUT ROWID;
CREATE INDEX book_authors_author ON book_authors(author_id);

CREATE TABLE book_tags (
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    tag_id INTEGER NOT NULL REFERENCES tags(id),
    PRIMARY KEY (book_id, tag_id)
) WITHOUT ROWID;
CREATE INDEX book_tags_tag ON book_tags(tag_id);

CREATE TABLE formats (
    id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    format TEXT NOT NULL,
    file_name TEXT NOT NULL,
    size INTEGER NOT NULL,
    UNIQUE (book_id, format)
);
CREATE INDEX formats_format ON formats(format);

-- Оригинал обложки лежит в папке книги; version входит в URL миниатюры и меняется при замене.
CREATE TABLE covers (
    book_id INTEGER PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
    file_name TEXT NOT NULL,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    version INTEGER NOT NULL
);

-- Позиция чтения: CFI для EPUB/FB2, номер страницы для PDF.
CREATE TABLE reading_progress (
    book_id INTEGER PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
    format TEXT NOT NULL,
    position TEXT NOT NULL,
    percent REAL NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);

CREATE TABLE bookmarks (
    id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    format TEXT NOT NULL,
    position TEXT NOT NULL,
    label TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX bookmarks_book ON bookmarks(book_id);
";

/// Приводит схему к последней версии.
pub fn migrate(conn: &mut Connection) -> Result<()> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let version = usize::try_from(version).map_err(|_| Error::LibraryTooNew)?;
    if version > MIGRATIONS.len() {
        return Err(Error::LibraryTooNew);
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(version) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(
            None,
            "user_version",
            i64::try_from(index + 1).unwrap_or(i64::MAX),
        )?;
        tx.commit()?;
    }
    Ok(())
}

/// Постоянный идентификатор библиотеки (создаётся при первом открытии).
pub fn library_id(conn: &Connection) -> Result<String> {
    let existing: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = 'library_id'", [], |r| {
            r.get(0)
        })
        .optional()?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let id = uuid::Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO meta(key, value) VALUES('library_id', ?1)",
        [&id],
    )?;
    Ok(id)
}

/// Текущая версия схемы.
pub fn current_version() -> usize {
    MIGRATIONS.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_empty_database_and_is_idempotent() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        migrate(&mut conn).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(usize::try_from(version).unwrap(), current_version());
        let id = library_id(&conn).unwrap();
        assert_eq!(library_id(&conn).unwrap(), id);
    }

    #[test]
    fn refuses_newer_schema() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", 999).unwrap();
        assert!(matches!(migrate(&mut conn), Err(Error::LibraryTooNew)));
    }
}

//! Схема базы и миграции. Версия схемы хранится в PRAGMA user_version.

use rusqlite::{Connection, OptionalExtension, Transaction};

use crate::error::{Error, Result};

type Migration = fn(&Transaction<'_>) -> Result<()>;

/// Миграции по порядку; индекс + 1 = версия схемы после применения.
/// Выпущенные миграции не менять: только добавлять новые.
const MIGRATIONS: &[Migration] = &[
    migration_1,
    migration_2,
    migration_3,
    migration_4,
    migration_5,
    migration_6,
    migration_7,
    migration_8,
    migration_9,
    migration_10,
    migration_11,
    migration_12,
    migration_13,
    migration_14,
];

fn migration_1(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_1)?;
    Ok(())
}

fn migration_2(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_2)?;
    Ok(())
}

fn migration_3(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_3)?;
    Ok(())
}

fn migration_4(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_4)?;
    Ok(())
}

fn migration_5(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_5)?;
    Ok(())
}

fn migration_6(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_6)?;
    Ok(())
}

fn migration_7(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_7)?;
    Ok(())
}

fn migration_8(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_8)?;
    Ok(())
}

fn migration_9(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_9)?;
    Ok(())
}

fn migration_10(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_10)?;
    Ok(())
}

fn migration_11(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_11)?;
    Ok(())
}

fn migration_12(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_12)?;
    Ok(())
}

fn migration_13(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_13)?;
    Ok(())
}

fn migration_14(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(MIGRATION_14)?;
    Ok(())
}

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

/// Этап 3: поиск и сортировка по всем столбцам.
/// - authors.key — имя в нижнем регистре с «ё» → «е» (поиск author:);
/// - ключи сортировки в books, чтобы любая сортировка шла по индексу;
///   пустые серия и теги — символ U+10FFFF, чтобы при сортировке по возрастанию уходить в конец;
/// - books_fts — полнотекстовый индекс без копии текста (content=''), rowid = books.id.
const MIGRATION_2: &str = r"
ALTER TABLE authors ADD COLUMN key TEXT NOT NULL DEFAULT '';
UPDATE authors SET key = burma_fold(name);
CREATE INDEX authors_key ON authors(key);

ALTER TABLE books ADD COLUMN series_sort TEXT NOT NULL DEFAULT '';
ALTER TABLE books ADD COLUMN tags_sort TEXT NOT NULL DEFAULT '';
ALTER TABLE books ADD COLUMN formats_sort TEXT NOT NULL DEFAULT '';
ALTER TABLE books ADD COLUMN size INTEGER NOT NULL DEFAULT 0;
UPDATE books SET
    series_sort = coalesce(
        (SELECT s.sort || char(1) || printf('%012.4f', coalesce(books.series_index, 0))
           FROM series s WHERE s.id = books.series_id),
        char(1114111)),
    tags_sort = coalesce(
        (SELECT group_concat(t.sort, ', ' ORDER BY t.sort)
           FROM book_tags bt JOIN tags t ON t.id = bt.tag_id WHERE bt.book_id = books.id),
        char(1114111)),
    formats_sort = coalesce(
        (SELECT group_concat(f.format, ', ' ORDER BY f.format) FROM formats f WHERE f.book_id = books.id), ''),
    size = coalesce((SELECT max(f.size) FROM formats f WHERE f.book_id = books.id), 0);

DROP INDEX books_author_sort;
CREATE INDEX books_author_title ON books(author_sort, sort_title);
CREATE INDEX books_series_sort ON books(series_sort);
CREATE INDEX books_tags_sort ON books(tags_sort);
CREATE INDEX books_formats_sort ON books(formats_sort);
CREATE INDEX books_size ON books(size);
CREATE INDEX books_published ON books(published);
CREATE INDEX books_publisher ON books(publisher);
CREATE INDEX books_language ON books(language);

CREATE VIRTUAL TABLE books_fts USING fts5(
    title, authors, series, tags, publisher, description,
    content = '', contentless_delete = 1,
    tokenize = 'unicode61 remove_diacritics 2',
    prefix = '1 2 3'
);
INSERT INTO books_fts (rowid, title, authors, series, tags, publisher, description)
SELECT b.id, b.title,
    (SELECT group_concat(a.name, ' ') FROM book_authors ba JOIN authors a ON a.id = ba.author_id
      WHERE ba.book_id = b.id),
    (SELECT s.name FROM series s WHERE s.id = b.series_id),
    (SELECT group_concat(t.name, ' ') FROM book_tags bt JOIN tags t ON t.id = bt.tag_id WHERE bt.book_id = b.id),
    b.publisher, b.description
FROM books b;
";

/// Этап 4: читалка.
/// - позиция чтения своя у каждого формата книги (CFI из EPUB не подходит к PDF);
/// - у закладок — доля прочитанного (для сортировки и показа) и начало текста страницы.
const MIGRATION_3: &str = r"
CREATE TABLE reading_progress_v3 (
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    format TEXT NOT NULL,
    position TEXT NOT NULL,
    percent REAL NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (book_id, format)
) WITHOUT ROWID;
INSERT INTO reading_progress_v3 (book_id, format, position, percent, updated_at)
SELECT book_id, format, position, percent, updated_at FROM reading_progress;
DROP TABLE reading_progress;
ALTER TABLE reading_progress_v3 RENAME TO reading_progress;

ALTER TABLE bookmarks ADD COLUMN percent REAL NOT NULL DEFAULT 0;
ALTER TABLE bookmarks ADD COLUMN excerpt TEXT;
DROP INDEX bookmarks_book;
CREATE INDEX bookmarks_book ON bookmarks(book_id, format, percent);
";

/// Этап 5: сохранённые поиски и виртуальные библиотеки (имена без учёта регистра: key = fold(name)).
const MIGRATION_4: &str = r"
CREATE TABLE saved_searches (
    key TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    query TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE virtual_libraries (
    key TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    query TEXT NOT NULL
) WITHOUT ROWID;
";

/// Ключ издателя (fold, как у серий и тегов): поиск `publisher:` и справочник издателей
/// без учёта регистра и «ё». Индекс покрывает и группировку с написанием.
const MIGRATION_5: &str = r"
ALTER TABLE books ADD COLUMN publisher_key TEXT;
UPDATE books SET publisher_key = burma_fold(publisher) WHERE publisher IS NOT NULL;
CREATE INDEX books_publisher_key ON books(publisher_key, publisher);
";

/// Свои столбцы (library/custom.rs). У каждой книги в каждом столбце есть строка custom_values
/// (value NULL — пусто); у value и sort нет объявленного типа: числа хранятся числами.
const MIGRATION_6: &str = r"
CREATE TABLE custom_columns (
    id INTEGER PRIMARY KEY,
    label TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    options TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE custom_values (
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    column_id INTEGER NOT NULL REFERENCES custom_columns(id) ON DELETE CASCADE,
    value,
    sort NOT NULL,
    PRIMARY KEY (book_id, column_id)
) WITHOUT ROWID;
CREATE INDEX custom_values_sort ON custom_values(column_id, sort, book_id);

CREATE TABLE custom_items (
    id INTEGER PRIMARY KEY,
    column_id INTEGER NOT NULL REFERENCES custom_columns(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    sort TEXT NOT NULL,
    UNIQUE (column_id, sort)
);

CREATE TABLE custom_links (
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    item_id INTEGER NOT NULL REFERENCES custom_items(id) ON DELETE CASCADE,
    PRIMARY KEY (book_id, item_id)
) WITHOUT ROWID;
CREATE INDEX custom_links_item ON custom_links(item_id);
";

/// Книги, чей metadata.opf надо переписать (library/opf.rs); stamp растёт при каждом изменении,
/// чтобы не снять отметку, поставленную во время записи. Сначала отмечены все книги.
const MIGRATION_7: &str = r"
CREATE TABLE dirty_books (
    book_id INTEGER PRIMARY KEY,
    stamp INTEGER NOT NULL DEFAULT 1
);
INSERT INTO dirty_books (book_id) SELECT id FROM books;
";

/// Этап 6: сессии чтения (library/reading.rs) — время чтения без пауз и пройденный объём: скорость,
/// оставшееся время и статистика. Время — секунды Unix; bytes — пройдено листанием вперёд в единицах
/// размера разделов книги (как у foliate-js; у PDF 1000 на страницу), chars — знаков на пролистанных
/// страницах, book_bytes — размер книги в тех же единицах.
const MIGRATION_8: &str = r"
CREATE TABLE reading_sessions (
    id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    format TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    ended_at INTEGER NOT NULL,
    active_ms INTEGER NOT NULL,
    start_percent REAL NOT NULL,
    end_percent REAL NOT NULL,
    bytes INTEGER NOT NULL DEFAULT 0,
    chars INTEGER NOT NULL DEFAULT 0,
    pages INTEGER NOT NULL DEFAULT 0,
    book_bytes INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX reading_sessions_book ON reading_sessions(book_id, format, started_at);
CREATE INDEX reading_sessions_started ON reading_sessions(started_at);
";

/// Выделения и заметки читалки: свои у каждого формата книги, как закладки. position — CFI
/// диапазона, percent — начало выделения в книге; color и style — имена (цвета задаёт читалка).
const MIGRATION_9: &str = r"
CREATE TABLE highlights (
    id INTEGER PRIMARY KEY,
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    format TEXT NOT NULL,
    position TEXT NOT NULL,
    percent REAL NOT NULL,
    color TEXT NOT NULL,
    style TEXT NOT NULL,
    text TEXT NOT NULL,
    note TEXT,
    chapter TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX highlights_book ON highlights(book_id, format, percent);
";

/// Этап 7: статус чтения и полки (library/shelves.rs). read_status: 0 — нет, 1 — «Хочу»,
/// 2 — «Читаю», 3 — «Прочитано»; read_status_at — когда поставлен. Полки без книг не удаляются.
/// shelves_sort — ключ сортировки по полкам (пустой — U+10FFFF, как у тегов).
const MIGRATION_10: &str = r"
ALTER TABLE books ADD COLUMN read_status INTEGER NOT NULL DEFAULT 0 CHECK (read_status BETWEEN 0 AND 3);
ALTER TABLE books ADD COLUMN read_status_at INTEGER;
ALTER TABLE books ADD COLUMN shelves_sort TEXT NOT NULL DEFAULT '';
UPDATE books SET shelves_sort = char(1114111);
CREATE INDEX books_read_status ON books(read_status, sort_title);
CREATE INDEX books_shelves_sort ON books(shelves_sort);

CREATE TABLE shelves (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    sort TEXT NOT NULL UNIQUE
);

CREATE TABLE book_shelves (
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    shelf_id INTEGER NOT NULL REFERENCES shelves(id) ON DELETE CASCADE,
    added_at INTEGER NOT NULL,
    PRIMARY KEY (book_id, shelf_id)
) WITHOUT ROWID;
CREATE INDEX book_shelves_shelf ON book_shelves(shelf_id);
";

/// Этап 7: слежение за папками (library/watch.rs). Файлы, которые уже брали из отслеживаемых папок:
/// путь, размер и время изменения (мс) — изменившийся файл берётся снова.
const MIGRATION_11: &str = r"
CREATE TABLE watch_files (
    path TEXT PRIMARY KEY,
    size INTEGER NOT NULL,
    modified INTEGER NOT NULL,
    seen_at INTEGER NOT NULL
) WITHOUT ROWID;
";

/// Этап 7: перенос из MoonReader (library/moon.rs). formats.source_key — имя исходного файла книги
/// (sort::fold), по нему находятся книги с телефона; у книг, добавленных раньше, его нет.
/// reading_sessions.source: NULL — свои сессии, 'moon' — дни статистики MoonReader (без пройденного
/// объёма в единицах читалки: по ним не считается скорость в этой книге).
const MIGRATION_12: &str = r"
ALTER TABLE formats ADD COLUMN source_key TEXT;
CREATE INDEX formats_source_key ON formats(source_key);
ALTER TABLE reading_sessions ADD COLUMN source TEXT;
";

/// Этап 7: сервер для телефона (crate::server). dav_files — папка WebDAV для синхронизации с
/// MoonReader (library/dav.rs): файлы как есть; path — путь от корня папки («Apps/Books/x.po»),
/// parent — путь папки ('' — корень), data NULL — папка, modified — мс, etag — метка версии.
/// У файлов позиций .po (library/moon_sync.rs) book_id и format — книга и её формат, с которыми
/// синхронизируется позиция; origin: 'moon' — записал телефон, 'burma' — BurmaReader.
/// reading_progress.moon — позиция в координатах MoonReader (`глава@часть#смещение`, у PDF —
/// страница с нуля): её считает читалка, из неё пишется файл .po.
const MIGRATION_13: &str = r"
CREATE TABLE dav_files (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    parent TEXT NOT NULL,
    data BLOB,
    size INTEGER NOT NULL DEFAULT 0,
    modified INTEGER NOT NULL,
    etag TEXT NOT NULL,
    book_id INTEGER REFERENCES books(id) ON DELETE SET NULL,
    format TEXT,
    origin TEXT
);
CREATE INDEX dav_files_parent ON dav_files(parent);
CREATE INDEX dav_files_book ON dav_files(book_id);
ALTER TABLE reading_progress ADD COLUMN moon TEXT;
";

/// Этап 7: отправка на устройство (device::send). Копии EPUB и FB2 с метаданными библиотеки,
/// записанные на устройства: device — id устройства, storage — хранилище MTP (у диска пусто),
/// folder и name — папка и имя файла в нижнем регистре; size — размер копии, stamp — отпечаток
/// метаданных, файла книги и обложки. Копия на устройстве та же, если размер файла тот же,
/// а отпечаток не изменился.
const MIGRATION_14: &str = r"
CREATE TABLE device_files (
    device TEXT NOT NULL,
    storage TEXT NOT NULL,
    folder TEXT NOT NULL,
    name TEXT NOT NULL,
    size INTEGER NOT NULL,
    stamp INTEGER NOT NULL,
    PRIMARY KEY (device, storage, folder, name)
) WITHOUT ROWID;
";

/// Приводит схему к последней версии.
pub fn migrate(conn: &mut Connection) -> Result<()> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let version = usize::try_from(version).map_err(|_| Error::LibraryTooNew)?;
    if version > MIGRATIONS.len() {
        return Err(Error::LibraryTooNew);
    }
    migrate_to(conn, version, MIGRATIONS.len())
}

/// Применяет миграции с версии `from` до `to` (в тестах — чтобы получить старую схему).
fn migrate_to(conn: &mut Connection, from: usize, to: usize) -> Result<()> {
    for (index, migration) in MIGRATIONS.iter().enumerate().take(to).skip(from) {
        let tx = conn.transaction()?;
        migration(&tx)?;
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
    use crate::library::register_functions;

    fn memory() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        register_functions(&conn).unwrap();
        conn
    }

    #[test]
    fn migrates_empty_database_and_is_idempotent() {
        let mut conn = memory();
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
        let mut conn = memory();
        conn.pragma_update(None, "user_version", 999).unwrap();
        assert!(matches!(migrate(&mut conn), Err(Error::LibraryTooNew)));
    }

    /// Библиотека, созданная на этапе 2 (схема 1), после миграции 2 ищется и сортируется.
    #[test]
    fn migration_2_backfills_existing_books() {
        let mut conn = memory();
        migrate_to(&mut conn, 0, 1).unwrap();
        conn.execute_batch(
            "INSERT INTO authors (id, name, sort) VALUES (1, 'Лев Толстой', 'толстой, лев');
             INSERT INTO series (id, name, sort) VALUES (1, 'Эпопеи', 'эпопеи');
             INSERT INTO tags (id, name, sort) VALUES (1, 'Роман', 'роман'), (2, 'Классика', 'классика');
             INSERT INTO books (id, title, sort_title, author_sort, series_id, series_index, path, dedup_key,
                                added_at, modified_at, description)
                 VALUES (1, 'Война и мир', 'война и мир', 'толстой, лев', 1, 2.5, 'x', 'k', 0, 0, 'Про Наполеона'),
                        (2, 'Без серии', 'без серии', 'толстой, лев', NULL, NULL, 'y', 'k2', 0, 0, NULL);
             INSERT INTO book_authors VALUES (1, 1, 0), (2, 1, 0);
             INSERT INTO book_tags VALUES (1, 1), (1, 2);
             INSERT INTO formats (book_id, format, file_name, size) VALUES (1, 'EPUB', 'a.epub', 10), (1, 'FB2', 'a.fb2', 30);",
        )
        .unwrap();
        migrate(&mut conn).unwrap();

        let (series_sort, tags_sort, formats_sort, size): (String, String, String, i64) = conn
            .query_row(
                "SELECT series_sort, tags_sort, formats_sort, size FROM books WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(series_sort, "эпопеи\u{1}0000002.5000");
        assert_eq!(tags_sort, "классика, роман");
        assert_eq!(formats_sort, "EPUB, FB2");
        assert_eq!(size, 30);
        let empty: (String, String) = conn
            .query_row(
                "SELECT series_sort, tags_sort FROM books WHERE id = 2",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(empty, ("\u{10FFFF}".to_string(), "\u{10FFFF}".to_string()));

        let key: String = conn
            .query_row("SELECT key FROM authors WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(key, "лев толстой");
        let found: Vec<i64> = conn
            .prepare("SELECT rowid FROM books_fts WHERE books_fts MATCH ? ORDER BY rowid")
            .unwrap()
            .query_map(["наполеон*"], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(found, vec![1]);
    }

    /// Книги, созданные до миграции 10, — без статуса и полок, ключ сортировки полок — «пусто».
    #[test]
    fn migration_10_adds_status_and_shelves() {
        let mut conn = memory();
        migrate_to(&mut conn, 0, 9).unwrap();
        conn.execute_batch(
            "INSERT INTO books (id, title, sort_title, author_sort, path, dedup_key, added_at, modified_at)
                 VALUES (1, 'Книга', 'книга', 'автор', 'x', 'k', 0, 0);",
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        let row: (i64, Option<i64>, String) = conn
            .query_row(
                "SELECT read_status, read_status_at, shelves_sort FROM books WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, (0, None, "\u{10FFFF}".to_string()));
        assert!(
            conn.execute("UPDATE books SET read_status = 4 WHERE id = 1", [])
                .is_err()
        );
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        conn.execute_batch(
            "INSERT INTO shelves (id, name, sort) VALUES (1, 'Отпуск', 'отпуск');
             INSERT INTO book_shelves (book_id, shelf_id, added_at) VALUES (1, 1, 0);
             DELETE FROM books WHERE id = 1;",
        )
        .unwrap();
        let left: (i64, i64) = conn
            .query_row(
                "SELECT (SELECT count(*) FROM book_shelves), (SELECT count(*) FROM shelves)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(left, (0, 1), "полка без книг остаётся");
    }

    /// Позиция и закладки, записанные по схеме 2, переживают миграцию 3.
    #[test]
    fn migration_3_keeps_progress_and_bookmarks() {
        let mut conn = memory();
        migrate_to(&mut conn, 0, 2).unwrap();
        conn.execute_batch(
            "INSERT INTO books (id, title, sort_title, author_sort, path, dedup_key, added_at, modified_at)
                 VALUES (1, 'Книга', 'книга', 'автор', 'x', 'k', 0, 0);
             INSERT INTO reading_progress (book_id, format, position, percent, updated_at)
                 VALUES (1, 'EPUB', 'epubcfi(/6/4!/4)', 0.25, 10);
             INSERT INTO bookmarks (book_id, format, position, label, created_at)
                 VALUES (1, 'EPUB', 'epubcfi(/6/8!/2)', 'Глава 3', 20);",
        )
        .unwrap();
        migrate(&mut conn).unwrap();

        let progress: (String, f64) = conn
            .query_row(
                "SELECT position, percent FROM reading_progress WHERE book_id = 1 AND format = 'EPUB'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(progress, ("epubcfi(/6/4!/4)".to_string(), 0.25));
        // Теперь у каждого формата своя позиция.
        conn.execute(
            "INSERT INTO reading_progress (book_id, format, position, percent, updated_at)
             VALUES (1, 'PDF', 'epubcfi(/6/2)', 0.5, 11)",
            [],
        )
        .unwrap();
        let bookmark: (String, f64, Option<String>) = conn
            .query_row(
                "SELECT label, percent, excerpt FROM bookmarks WHERE book_id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(bookmark, ("Глава 3".to_string(), 0.0, None));
        // Удаление книги удаляет и позиции (внешние ключи включены, как в Library).
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        conn.execute("DELETE FROM books WHERE id = 1", []).unwrap();
        let left: i64 = conn
            .query_row("SELECT count(*) FROM reading_progress", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }
}

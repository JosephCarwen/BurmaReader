//! Производные данные книги: ключи сортировки и строка полнотекстового индекса.
//! Пересчитываются после любого изменения книги, её авторов, тегов, серии или форматов.

use rusqlite::Connection;

use crate::error::Result;

/// Ключи сортировки. Пустые серия и теги — U+10FFFF: при сортировке по возрастанию они в конце.
const UPDATE_SORT_KEYS: &str = r"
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
    size = coalesce((SELECT max(f.size) FROM formats f WHERE f.book_id = books.id), 0),
    publisher_key = burma_fold(publisher),
    shelves_sort = coalesce(
        (SELECT group_concat(sh.sort, ', ' ORDER BY sh.sort)
           FROM book_shelves bs JOIN shelves sh ON sh.id = bs.shelf_id WHERE bs.book_id = books.id),
        char(1114111))
WHERE id = ?1";

const INSERT_FTS: &str = r"
INSERT INTO books_fts (rowid, title, authors, series, tags, publisher, description)
SELECT b.id, b.title,
    (SELECT group_concat(a.name, ' ') FROM book_authors ba JOIN authors a ON a.id = ba.author_id
      WHERE ba.book_id = b.id),
    (SELECT s.name FROM series s WHERE s.id = b.series_id),
    (SELECT group_concat(t.name, ' ') FROM book_tags bt JOIN tags t ON t.id = bt.tag_id WHERE bt.book_id = b.id),
    b.publisher, b.description
FROM books b WHERE b.id = ?1";

/// Строки своих столбцов, которых у книги ещё нет (новая книга): пустые значения.
const ENSURE_CUSTOM: &str = "INSERT OR IGNORE INTO custom_values (book_id, column_id, value, sort)
     SELECT ?1, id, NULL, char(1114111) FROM custom_columns";

/// Пересчитывает ключи сортировки и строку поиска книги.
pub fn refresh(conn: &Connection, book_id: i64) -> Result<()> {
    conn.prepare_cached(UPDATE_SORT_KEYS)?.execute([book_id])?;
    conn.prepare_cached(ENSURE_CUSTOM)?.execute([book_id])?;
    super::opf::mark(conn, book_id)?;
    forget(conn, book_id)?;
    conn.prepare_cached(INSERT_FTS)?.execute([book_id])?;
    Ok(())
}

/// Убирает книгу из полнотекстового индекса (при удалении).
pub fn forget(conn: &Connection, book_id: i64) -> Result<()> {
    conn.prepare_cached("DELETE FROM books_fts WHERE rowid = ?1")?
        .execute([book_id])?;
    Ok(())
}

/// Отмечает, что полнотекстовый индекс пора сжать: после массовых правок и импорта он разбит на
/// много мелких сегментов с метками удалённых строк, и поиск по нему медленнее на 15–20 %.
pub fn mark_fragmented(conn: &Connection) -> Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES ('fts_optimize', '1')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [],
    )?;
    Ok(())
}

/// Сжимает полнотекстовый индекс, если он отмечен (на 10 000 книг ~0,2 с); возвращает, было ли
/// что сжимать.
pub fn optimize_if_marked(conn: &Connection) -> Result<bool> {
    let marked: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM meta WHERE key = 'fts_optimize')",
        [],
        |r| r.get(0),
    )?;
    if !marked {
        return Ok(false);
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute("INSERT INTO books_fts (books_fts) VALUES ('optimize')", [])?;
    tx.execute("DELETE FROM meta WHERE key = 'fts_optimize'", [])?;
    tx.commit()?;
    Ok(true)
}

//! Справочники: авторы, серии, теги и издатели — переименование (с объединением, если такое
//! имя уже есть), удаление из всех книг и ключ сортировки автора.

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::edit::{self, Tick};
use super::{Library, sort};
use crate::error::{Error, Result};
use crate::text;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Authors,
    Series,
    Tags,
    Publishers,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogItem {
    pub name: String,
    /// Ключ сортировки (у авторов).
    pub sort: Option<String>,
    pub count: i64,
}

/// Все значения справочника с числом книг.
pub fn items(conn: &Connection, category: Category) -> Result<Vec<CatalogItem>> {
    let sql = match category {
        Category::Authors => {
            "SELECT a.name, a.sort, count(ba.book_id) FROM authors a
             LEFT JOIN book_authors ba ON ba.author_id = a.id GROUP BY a.id ORDER BY a.sort, a.name"
        }
        Category::Series => {
            "SELECT s.name, NULL, count(b.id) FROM series s
             LEFT JOIN books b ON b.series_id = s.id GROUP BY s.id ORDER BY s.sort"
        }
        Category::Tags => {
            "SELECT t.name, NULL, count(bt.book_id) FROM tags t
             LEFT JOIN book_tags bt ON bt.tag_id = t.id GROUP BY t.id ORDER BY t.sort"
        }
        // Издатели, как серии и теги, — без учёта регистра и «ё» (одно написание на ключ).
        Category::Publishers => {
            "SELECT min(publisher), NULL, count(*) FROM books WHERE publisher_key IS NOT NULL
             GROUP BY publisher_key ORDER BY publisher_key"
        }
    };
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map([], |r| {
        Ok(CatalogItem {
            name: r.get(0)?,
            sort: r.get(1)?,
            count: r.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameResult {
    /// Сколько книг затронуто.
    pub books: usize,
    /// Такое имя уже было: значения объединены.
    pub merged: bool,
    /// Сколько книг не удалось перенести в папку с новым именем автора.
    pub not_moved: usize,
}

fn ids(tx: &Transaction<'_>, sql: &str, value: impl rusqlite::ToSql) -> Result<Vec<i64>> {
    let mut stmt = tx.prepare_cached(sql)?;
    let rows = stmt.query_map([value], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn id_of(tx: &Transaction<'_>, sql: &str, value: &str) -> Result<i64> {
    tx.prepare_cached(sql)?
        .query_row([value], |r| r.get(0))
        .optional()?
        .ok_or(Error::NotFound)
}

/// Переименовывает значение во всех книгах; если новое имя уже есть — объединяет с ним.
/// Папки книг переименованного автора переносятся пачками (`tick` — ход работы).
pub fn rename(
    conn: &mut Connection,
    lib: &Library,
    category: Category,
    from: &str,
    to: &str,
    now: i64,
    tick: Tick<'_>,
) -> Result<RenameResult> {
    let to = text::clean(to);
    if to.is_empty() {
        return Err(Error::InvalidInput("name".into()));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (books, merged) = match category {
        Category::Authors => rename_author(&tx, from, &to)?,
        Category::Series => rename_series(&tx, from, &to)?,
        Category::Tags => rename_tag(&tx, from, &to)?,
        Category::Publishers => rename_publisher(&tx, from, &to)?,
    };
    for &id in &books {
        edit::refresh_keys(&tx, id, now)?;
    }
    edit::remove_orphans(&tx)?;
    tx.commit()?;
    let mut result = RenameResult {
        books: books.len(),
        merged,
        not_moved: 0,
    };
    if category == Category::Authors {
        // Имя автора — в пути папки книги.
        result.not_moved = edit::relocate_books(conn, lib, &books, tick)?;
    } else {
        let n = books.len() as u64;
        tick(n, n)?;
    }
    Ok(result)
}

fn rename_author(tx: &Transaction<'_>, from: &str, to: &str) -> Result<(Vec<i64>, bool)> {
    let source = id_of(tx, "SELECT id FROM authors WHERE name = ?1", from)?;
    let books = ids(
        tx,
        "SELECT book_id FROM book_authors WHERE author_id = ?1",
        source,
    )?;
    let target: Option<i64> = tx
        .prepare_cached("SELECT id FROM authors WHERE name = ?1 AND id <> ?2")?
        .query_row(params![to, source], |r| r.get(0))
        .optional()?;
    if let Some(target) = target {
        // У книги уже есть оба автора — остаётся один.
        tx.execute(
            "DELETE FROM book_authors WHERE author_id = ?1
               AND book_id IN (SELECT book_id FROM book_authors WHERE author_id = ?2)",
            params![source, target],
        )?;
        tx.execute(
            "UPDATE book_authors SET author_id = ?1 WHERE author_id = ?2",
            params![target, source],
        )?;
        tx.execute("DELETE FROM authors WHERE id = ?1", [source])?;
        return Ok((books, true));
    }
    // Ключ сортировки, заданный вручную, сохраняется; вычисленный — пересчитывается.
    let old_sort: String =
        tx.query_row("SELECT sort FROM authors WHERE id = ?1", [source], |r| {
            r.get(0)
        })?;
    let sort_key = if old_sort == sort::fold(&sort::author_sort(from)) {
        sort::fold(&sort::author_sort(to))
    } else {
        old_sort
    };
    tx.execute(
        "UPDATE authors SET name = ?1, key = ?2, sort = ?3 WHERE id = ?4",
        params![to, sort::fold(to), sort_key, source],
    )?;
    Ok((books, false))
}

fn rename_series(tx: &Transaction<'_>, from: &str, to: &str) -> Result<(Vec<i64>, bool)> {
    let source = id_of(
        tx,
        "SELECT id FROM series WHERE sort = ?1",
        &sort::fold(from),
    )?;
    let books = ids(tx, "SELECT id FROM books WHERE series_id = ?1", source)?;
    let target: Option<i64> = tx
        .prepare_cached("SELECT id FROM series WHERE sort = ?1 AND id <> ?2")?
        .query_row(params![sort::fold(to), source], |r| r.get(0))
        .optional()?;
    if let Some(target) = target {
        tx.execute(
            "UPDATE books SET series_id = ?1 WHERE series_id = ?2",
            params![target, source],
        )?;
        tx.execute("DELETE FROM series WHERE id = ?1", [source])?;
        return Ok((books, true));
    }
    tx.execute(
        "UPDATE series SET name = ?1, sort = ?2 WHERE id = ?3",
        params![to, sort::fold(to), source],
    )?;
    Ok((books, false))
}

fn rename_tag(tx: &Transaction<'_>, from: &str, to: &str) -> Result<(Vec<i64>, bool)> {
    let source = id_of(tx, "SELECT id FROM tags WHERE sort = ?1", &sort::fold(from))?;
    let books = ids(
        tx,
        "SELECT book_id FROM book_tags WHERE tag_id = ?1",
        source,
    )?;
    let target: Option<i64> = tx
        .prepare_cached("SELECT id FROM tags WHERE sort = ?1 AND id <> ?2")?
        .query_row(params![sort::fold(to), source], |r| r.get(0))
        .optional()?;
    if let Some(target) = target {
        tx.execute(
            "DELETE FROM book_tags WHERE tag_id = ?1
               AND book_id IN (SELECT book_id FROM book_tags WHERE tag_id = ?2)",
            params![source, target],
        )?;
        tx.execute(
            "UPDATE book_tags SET tag_id = ?1 WHERE tag_id = ?2",
            params![target, source],
        )?;
        tx.execute("DELETE FROM tags WHERE id = ?1", [source])?;
        return Ok((books, true));
    }
    tx.execute(
        "UPDATE tags SET name = ?1, sort = ?2 WHERE id = ?3",
        params![to, sort::fold(to), source],
    )?;
    Ok((books, false))
}

fn rename_publisher(tx: &Transaction<'_>, from: &str, to: &str) -> Result<(Vec<i64>, bool)> {
    let from_key = sort::fold(from);
    let books = ids(
        tx,
        "SELECT id FROM books WHERE publisher_key = ?1",
        &from_key,
    )?;
    if books.is_empty() {
        return Err(Error::NotFound);
    }
    // Такой издатель уже есть — книги переходят к нему, с его написанием.
    let existing: Option<String> = if sort::fold(to) == from_key {
        None
    } else {
        tx.prepare_cached("SELECT min(publisher) FROM books WHERE publisher_key = ?1")?
            .query_row([sort::fold(to)], |r| r.get(0))?
    };
    // Ключ обновит refresh_keys.
    tx.execute(
        "UPDATE books SET publisher = ?1 WHERE publisher_key = ?2",
        params![existing.as_deref().unwrap_or(to), from_key],
    )?;
    Ok((books, existing.is_some()))
}

/// Убирает значение из всех книг (авторов убрать нельзя: у книги должен быть автор).
/// Возвращает, сколько книг затронуто.
pub fn remove(conn: &mut Connection, category: Category, name: &str, now: i64) -> Result<usize> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let books = match category {
        Category::Authors => return Err(Error::InvalidInput("category".into())),
        Category::Series => {
            let id = id_of(
                &tx,
                "SELECT id FROM series WHERE sort = ?1",
                &sort::fold(name),
            )?;
            let books = ids(&tx, "SELECT id FROM books WHERE series_id = ?1", id)?;
            tx.execute(
                "UPDATE books SET series_id = NULL, series_index = NULL WHERE series_id = ?1",
                [id],
            )?;
            books
        }
        Category::Tags => {
            let id = id_of(
                &tx,
                "SELECT id FROM tags WHERE sort = ?1",
                &sort::fold(name),
            )?;
            let books = ids(&tx, "SELECT book_id FROM book_tags WHERE tag_id = ?1", id)?;
            tx.execute("DELETE FROM book_tags WHERE tag_id = ?1", [id])?;
            books
        }
        Category::Publishers => {
            let key = sort::fold(name);
            let books = ids(&tx, "SELECT id FROM books WHERE publisher_key = ?1", &key)?;
            tx.execute(
                "UPDATE books SET publisher = NULL WHERE publisher_key = ?1",
                [&key],
            )?;
            books
        }
    };
    for &id in &books {
        edit::refresh_keys(&tx, id, now)?;
    }
    edit::remove_orphans(&tx)?;
    tx.commit()?;
    Ok(books.len())
}

/// Меняет ключ сортировки автора («Толстой, Лев»); книги, где он первый, сортируются по нему.
pub fn set_author_sort(conn: &mut Connection, name: &str, sort_value: &str) -> Result<usize> {
    let value = sort::fold(sort_value);
    if value.is_empty() {
        return Err(Error::InvalidInput("sort".into()));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id = id_of(&tx, "SELECT id FROM authors WHERE name = ?1", name)?;
    tx.execute(
        "UPDATE authors SET sort = ?1 WHERE id = ?2",
        params![value, id],
    )?;
    let changed = tx.execute(
        "UPDATE books SET author_sort = coalesce((SELECT a.sort FROM book_authors ba
             JOIN authors a ON a.id = ba.author_id WHERE ba.book_id = books.id ORDER BY ba.position LIMIT 1), '')
         WHERE id IN (SELECT book_id FROM book_authors WHERE author_id = ?1)",
        [id],
    )?;
    tx.commit()?;
    Ok(changed)
}

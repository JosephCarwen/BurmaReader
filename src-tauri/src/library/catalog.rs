//! Справочники: авторы, серии, теги, издатели и полки — переименование (с объединением, если такое
//! имя уже есть), удаление из всех книг (полка удаляется совсем) и ключ сортировки автора.

use rusqlite::{
    Connection, OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter,
};
use serde::{Deserialize, Serialize};

use super::edit::{self, Tick};
use super::{Library, custom, sort};
use crate::error::{Error, Result};
use crate::text;

/// Справочник: из интерфейса приходит имя (`"authors"`) или `{ "custom": id }` — свой столбец
/// со справочником значений (текст, теги, перечисление).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Authors,
    Series,
    Tags,
    Publishers,
    Shelves,
    Custom(i64),
}

impl<'de> Deserialize<'de> for Category {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        enum Named {
            Authors,
            Series,
            Tags,
            Publishers,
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
            Repr::Named(Named::Authors) => Self::Authors,
            Repr::Named(Named::Series) => Self::Series,
            Repr::Named(Named::Tags) => Self::Tags,
            Repr::Named(Named::Publishers) => Self::Publishers,
            Repr::Named(Named::Shelves) => Self::Shelves,
        })
    }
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
    let (sql, column) = match category {
        Category::Authors => (
            "SELECT a.name, a.sort, count(ba.book_id) FROM authors a
             LEFT JOIN book_authors ba ON ba.author_id = a.id GROUP BY a.id ORDER BY a.sort, a.name",
            None,
        ),
        Category::Series => (
            "SELECT s.name, NULL, count(b.id) FROM series s
             LEFT JOIN books b ON b.series_id = s.id GROUP BY s.id ORDER BY s.sort",
            None,
        ),
        Category::Tags => (
            "SELECT t.name, NULL, count(bt.book_id) FROM tags t
             LEFT JOIN book_tags bt ON bt.tag_id = t.id GROUP BY t.id ORDER BY t.sort",
            None,
        ),
        // Издатели, как серии и теги, — без учёта регистра и «ё» (одно написание на ключ).
        Category::Publishers => (
            "SELECT min(publisher), NULL, count(*) FROM books WHERE publisher_key IS NOT NULL
             GROUP BY publisher_key ORDER BY publisher_key",
            None,
        ),
        Category::Shelves => (
            "SELECT sh.name, NULL, count(bs.book_id) FROM shelves sh
             LEFT JOIN book_shelves bs ON bs.shelf_id = sh.id GROUP BY sh.id ORDER BY sh.sort",
            None,
        ),
        Category::Custom(id) => (
            "SELECT ci.name, NULL, count(cl.book_id) FROM custom_items ci
             LEFT JOIN custom_links cl ON cl.item_id = ci.id
             WHERE ci.column_id = ?1 GROUP BY ci.id ORDER BY ci.sort",
            Some(id),
        ),
    };
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map(params_from_iter(column), |r| {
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
        Category::Shelves => rename_shelf(&tx, from, &to)?,
        Category::Custom(id) => rename_custom(&tx, id, from, &to)?,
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
    if moves_folders(lib, category) {
        result.not_moved = edit::relocate_books(conn, lib, &books, tick)?;
    } else {
        let n = books.len() as u64;
        tick(n, n)?;
    }
    Ok(result)
}

/// Меняет ли значение справочника папки книг: имя автора есть и в именах файлов, серия и
/// издатель — если они есть в шаблоне папок.
fn moves_folders(lib: &Library, category: Category) -> bool {
    let template = lib.folder_template();
    match category {
        Category::Authors => true,
        Category::Series => template.uses("series") || template.uses("series_index"),
        Category::Publishers => template.uses("publisher"),
        Category::Tags | Category::Shelves | Category::Custom(_) => false,
    }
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

fn rename_shelf(tx: &Transaction<'_>, from: &str, to: &str) -> Result<(Vec<i64>, bool)> {
    let source = id_of(
        tx,
        "SELECT id FROM shelves WHERE sort = ?1",
        &sort::fold(from),
    )?;
    let books = ids(
        tx,
        "SELECT book_id FROM book_shelves WHERE shelf_id = ?1",
        source,
    )?;
    let target: Option<i64> = tx
        .prepare_cached("SELECT id FROM shelves WHERE sort = ?1 AND id <> ?2")?
        .query_row(params![sort::fold(to), source], |r| r.get(0))
        .optional()?;
    if let Some(target) = target {
        // Книга уже на обеих полках — остаётся одна (с более ранним временем).
        tx.execute(
            "UPDATE book_shelves SET added_at = min(added_at,
                 (SELECT o.added_at FROM book_shelves o WHERE o.book_id = book_shelves.book_id AND o.shelf_id = ?1))
             WHERE shelf_id = ?2 AND book_id IN (SELECT book_id FROM book_shelves WHERE shelf_id = ?1)",
            params![source, target],
        )?;
        tx.execute(
            "DELETE FROM book_shelves WHERE shelf_id = ?1
               AND book_id IN (SELECT book_id FROM book_shelves WHERE shelf_id = ?2)",
            params![source, target],
        )?;
        tx.execute(
            "UPDATE book_shelves SET shelf_id = ?1 WHERE shelf_id = ?2",
            params![target, source],
        )?;
        tx.execute("DELETE FROM shelves WHERE id = ?1", [source])?;
        return Ok((books, true));
    }
    tx.execute(
        "UPDATE shelves SET name = ?1, sort = ?2 WHERE id = ?3",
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

/// Значение своего столбца; у перечисления меняется и список допустимых значений.
fn rename_custom(
    tx: &Transaction<'_>,
    column_id: i64,
    from: &str,
    to: &str,
) -> Result<(Vec<i64>, bool)> {
    let column = custom::get(tx, column_id)?;
    if !column.kind.has_items() {
        return Err(Error::InvalidInput("category".into()));
    }
    let source: i64 = tx
        .prepare_cached("SELECT id FROM custom_items WHERE column_id = ?1 AND sort = ?2")?
        .query_row(params![column_id, sort::fold(from)], |r| r.get(0))
        .optional()?
        .ok_or(Error::NotFound)?;
    let books = ids(
        tx,
        "SELECT book_id FROM custom_links WHERE item_id = ?1",
        source,
    )?;
    let target: Option<(i64, String)> = tx
        .prepare_cached(
            "SELECT id, name FROM custom_items WHERE column_id = ?1 AND sort = ?2 AND id <> ?3",
        )?
        .query_row(params![column_id, sort::fold(to), source], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    let merged = target.is_some();
    let name = match target {
        Some((target, name)) => {
            tx.execute(
                "DELETE FROM custom_links WHERE item_id = ?1
                   AND book_id IN (SELECT book_id FROM custom_links WHERE item_id = ?2)",
                params![source, target],
            )?;
            tx.execute(
                "UPDATE custom_links SET item_id = ?1 WHERE item_id = ?2",
                params![target, source],
            )?;
            tx.execute("DELETE FROM custom_items WHERE id = ?1", [source])?;
            name
        }
        None => {
            tx.execute(
                "UPDATE custom_items SET name = ?1, sort = ?2 WHERE id = ?3",
                params![to, sort::fold(to), source],
            )?;
            to.to_string()
        }
    };
    if column.kind == custom::ColumnKind::Enum {
        let mut values: Vec<String> = column
            .values
            .iter()
            .filter(|v| sort::fold(v) != sort::fold(from) && sort::fold(v) != sort::fold(&name))
            .cloned()
            .collect();
        values.push(name);
        custom::update(tx, column_id, &column.name, &values)?;
    }
    for &book in &books {
        custom::refresh_items_value(tx, column_id, book)?;
    }
    Ok((books, merged))
}

/// Убирает значение из всех книг (авторов убрать нельзя: у книги должен быть автор).
/// Возвращает, сколько книг затронуто.
pub fn remove(
    conn: &mut Connection,
    lib: &Library,
    category: Category,
    name: &str,
    now: i64,
) -> Result<usize> {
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
        // Полка удаляется совсем (книги остаются).
        Category::Shelves => {
            let id = id_of(
                &tx,
                "SELECT id FROM shelves WHERE sort = ?1",
                &sort::fold(name),
            )?;
            let books = ids(
                &tx,
                "SELECT book_id FROM book_shelves WHERE shelf_id = ?1",
                id,
            )?;
            tx.execute("DELETE FROM shelves WHERE id = ?1", [id])?;
            books
        }
        Category::Custom(column_id) => {
            let item: i64 = tx
                .prepare_cached("SELECT id FROM custom_items WHERE column_id = ?1 AND sort = ?2")?
                .query_row(params![column_id, sort::fold(name)], |r| r.get(0))
                .optional()?
                .ok_or(Error::NotFound)?;
            let books = ids(
                &tx,
                "SELECT book_id FROM custom_links WHERE item_id = ?1",
                item,
            )?;
            tx.execute("DELETE FROM custom_items WHERE id = ?1", [item])?;
            for &book in &books {
                custom::refresh_items_value(&tx, column_id, book)?;
            }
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
    if moves_folders(lib, category) {
        edit::relocate_books(conn, lib, &books, &mut |_, _| Ok(()))?;
    }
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

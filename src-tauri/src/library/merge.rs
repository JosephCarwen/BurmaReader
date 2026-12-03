//! Объединение книг, как «Объединить записи» в Calibre: форматы, обложка и недостающие
//! метаданные переходят в первую книгу, остальные удаляются (их папки — в корзину).

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::Value as Json;

use super::custom::{self, ColumnKind};
use super::edit::{self, BOOK_AUTHORS, BOOK_TAGS, BookChanges};
use super::queries::{self, BookDetails};
use super::sort::fold;
use super::write::{Cleanup, unique_name};
use super::{Library, derived, paths};
use crate::error::{Error, Result};
use crate::formats::Format;

/// Итог объединения: сколько форматов перешло в книгу и папки удалённых книг (их уносят в
/// корзину после записи в базу).
#[derive(Debug, Default)]
pub struct Merged {
    pub formats: usize,
    pub removed: Vec<PathBuf>,
}

/// Объединяет `others` в `target`. Метаданные книги `target` остаются, пустые поля берутся у
/// остальных по порядку; теги и полки объединяются, статус чтения — самый дальний («Прочитано»).
pub fn merge_books(
    conn: &mut Connection,
    lib: &Library,
    target: i64,
    others: &[i64],
    now: i64,
    cover_version: i64,
) -> Result<Merged> {
    let mut seen = HashSet::from([target]);
    let others: Vec<i64> = others
        .iter()
        .copied()
        .filter(|id| seen.insert(*id))
        .collect();
    if others.is_empty() {
        return Err(Error::InvalidInput("books".into()));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let book = queries::book_details(&tx, target)?;
    let author = edit::book_strings(&tx, BOOK_AUTHORS, target)?.join(" & ");
    let dir = lib.book_dir(&book.path);
    let mut cleanup = Cleanup::armed();
    cleanup.create_dir(&dir)?;
    let mut formats: HashSet<String> = book.formats.iter().map(|f| f.format.clone()).collect();
    let mut has_cover = book.cover.is_some();
    let mut changes = BookChanges::default();
    let mut tags = edit::book_strings(&tx, BOOK_TAGS, target)?;
    let mut shelves = book.shelves.clone();
    let mut status = book.status;
    let columns = custom::list(&tx)?;
    let mut merged = Merged::default();
    for &other in &others {
        let Some(o) = queries::book_details(&tx, other)
            .map(Some)
            .or_else(|e| match e {
                Error::NotFound => Ok(None),
                e => Err(e),
            })?
        else {
            continue;
        };
        let other_dir = lib.book_dir(&o.path);
        // Форматы, которых у книги нет: копия под её именем (папка другой книги уйдёт в корзину).
        for f in &o.formats {
            let Some(format) = Format::from_code(&f.format) else {
                continue;
            };
            if !formats.insert(f.format.clone()) {
                continue;
            }
            let name = unique_name(
                &dir,
                &paths::book_file_name(&book.title, &author, format.extension()),
            );
            cleanup.copy(&other_dir.join(&f.file_name), dir.join(&name))?;
            tx.execute(
                "INSERT INTO formats (book_id, format, file_name, size, source_key)
                 VALUES (?1, ?2, ?3, ?4, (SELECT source_key FROM formats WHERE book_id = ?5 AND format = ?2))",
                params![target, f.format, name, f.size, other],
            )?;
            // Позиция, закладки и выделения этого формата — к оставшейся книге: файл тот же.
            for table in ["reading_progress", "bookmarks", "highlights"] {
                tx.execute(
                    &format!(
                        "UPDATE OR REPLACE {table} SET book_id = ?1 WHERE book_id = ?2 AND format = ?3"
                    ),
                    params![target, other, f.format],
                )?;
            }
            merged.formats += 1;
        }
        if !has_cover && let Some((path, file_name)) = queries::cover_file(&tx, other)? {
            let bytes = fs::read(lib.book_dir(&path).join(file_name))?;
            edit::set_cover(&tx, lib, target, bytes, cover_version)?;
            has_cover = true;
        }
        fill_missing(&book, &o, &mut changes);
        for tag in &o.tags {
            if !tags.iter().any(|t| fold(t) == fold(tag)) {
                tags.push(tag.clone());
            }
        }
        for shelf in &o.shelves {
            if !shelves.iter().any(|s| fold(s) == fold(shelf)) {
                shelves.push(shelf.clone());
            }
        }
        status = status.max(o.status);
        for column in &columns {
            if book.custom.contains_key(&column.label) || changes.custom.contains_key(&column.id) {
                continue;
            }
            if let Some(value) = o.custom.get(&column.label) {
                // В подробностях «да/нет» — число 0/1, записывается — true/false.
                let value = match (column.kind, value) {
                    (ColumnKind::Bool, Json::Number(n)) => Json::Bool(n.as_i64() != Some(0)),
                    (_, v) => v.clone(),
                };
                changes.custom.insert(column.id, value);
            }
        }
    }
    if tags.len() != book.tags.len() {
        changes.tags = Some(tags);
    }
    if shelves.len() != book.shelves.len() {
        changes.shelves = Some(shelves);
    }
    if status != book.status {
        changes.status = Some(status);
    }
    edit::apply(&tx, target, &changes.cleaned()?, now)?;
    for &other in &others {
        let path: Option<String> = tx
            .query_row("SELECT path FROM books WHERE id = ?1", [other], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(path) = path {
            // Сессии чтения — к оставшейся книге: статистика чтения не пропадает.
            tx.execute(
                "UPDATE reading_sessions SET book_id = ?1 WHERE book_id = ?2",
                [target, other],
            )?;
            derived::forget(&tx, other)?;
            tx.execute("DELETE FROM books WHERE id = ?1", [other])?;
            merged.removed.push(lib.book_dir(&path));
        }
    }
    edit::remove_orphans(&tx)?;
    tx.execute(
        "UPDATE books SET modified_at = ?1 WHERE id = ?2",
        params![now, target],
    )?;
    tx.commit()?;
    cleanup.armed = false;
    for &other in &others {
        let _ = fs::remove_file(lib.thumb_path(other));
    }
    Ok(merged)
}

/// Пустые поля книги — из другой (если там есть), не перезаписывая уже взятое.
fn fill_missing(book: &BookDetails, other: &BookDetails, c: &mut BookChanges) {
    if book.series.is_none() && c.series.is_none() && other.series.is_some() {
        c.series = Some(other.series.clone());
        c.series_index = Some(other.series_index);
    }
    let take =
        |mine: &Option<String>, theirs: &Option<String>, slot: &mut Option<Option<String>>| {
            if mine.is_none() && slot.is_none() && theirs.is_some() {
                *slot = Some(theirs.clone());
            }
        };
    take(&book.publisher, &other.publisher, &mut c.publisher);
    take(&book.language, &other.language, &mut c.language);
    take(&book.published, &other.published, &mut c.published);
    take(&book.isbn, &other.isbn, &mut c.isbn);
    take(&book.description, &other.description, &mut c.description);
    if book.rating == 0 && c.rating.is_none() && other.rating > 0 {
        c.rating = Some(other.rating);
    }
}

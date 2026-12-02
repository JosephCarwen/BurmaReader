//! Изменение метаданных из редактора: одна книга, несколько книг, обложка.
//!
//! Если меняются название или авторы, папка книги и файлы переименовываются по схеме
//! «Автор/Название (id)/Название - Автор.ext». Переименование делается до фиксации транзакции
//! и откатывается вместе с ней. Если файлы заняты другой программой, метаданные всё равно
//! сохраняются, а книга остаётся в прежней папке (её переименует следующее изменение).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Deserializer, Serialize};

use super::shelves::{self, ReadStatus};
use super::write::{Named, upsert_author, upsert_named};
use super::{Library, custom, derived, paths, sort};
use crate::covers;
use crate::error::{Error, Result};
use crate::formats::{Author, Format};
use crate::text;

/// Наибольший номер в серии (защита от опечаток вроде 1e300).
const MAX_SERIES_INDEX: f64 = 1_000_000.0;

/// Отсутствующее поле — `None` (не менять), `null` — `Some(None)` (очистить).
fn double_option<'de, T, D>(de: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(de).map(Some)
}

/// Изменения одной книги: отсутствующие поля не меняются, `null` очищает поле.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BookChanges {
    pub title: Option<String>,
    pub authors: Option<Vec<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub series: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub series_index: Option<Option<f64>>,
    pub rating: Option<u8>,
    pub tags: Option<Vec<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub publisher: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub language: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub published: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub isbn: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub description: Option<Option<String>>,
    /// Статус чтения (`none` — снять).
    pub status: Option<ReadStatus>,
    /// Полки книги — ровно эти (пустой список — ни одной).
    pub shelves: Option<Vec<String>>,
    /// Свои столбцы: id → значение (null — очистить); остальные не меняются.
    #[serde(default)]
    pub custom: HashMap<i64, serde_json::Value>,
}

/// Изменения нескольких книг сразу.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BulkChanges {
    pub authors: Option<Vec<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub series: Option<Option<String>>,
    /// Пронумеровать книги в новой серии с этого номера — в порядке переданных id.
    pub series_start: Option<f64>,
    pub rating: Option<u8>,
    #[serde(default)]
    pub add_tags: Vec<String>,
    #[serde(default)]
    pub remove_tags: Vec<String>,
    #[serde(default, deserialize_with = "double_option")]
    pub publisher: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub language: Option<Option<String>>,
    pub status: Option<ReadStatus>,
    #[serde(default)]
    pub add_shelves: Vec<String>,
    #[serde(default)]
    pub remove_shelves: Vec<String>,
    /// Свои столбцы: id → значение для всех книг (null — очистить).
    #[serde(default)]
    pub custom: HashMap<i64, serde_json::Value>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditResult {
    /// Сколько книг изменено.
    pub changed: usize,
    /// Сколько книг не удалось переименовать на диске (файлы заняты другой программой).
    pub not_moved: usize,
}

/// Книг в одной транзакции массового изменения: между пачками может писать и интерфейс,
/// а отмена оставляет уже записанное. Пачки по 100 на HDD снова и снова дописывали в журнал
/// одни и те же страницы индексов.
pub const BATCH: usize = 1000;

/// Ход массовой операции: `tick(done, total)` после каждой пачки; ошибка (отмена) её останавливает.
pub type Tick<'a> = &'a mut dyn FnMut(u64, u64) -> Result<()>;

fn invalid(field: &str) -> Error {
    Error::InvalidInput(field.to_string())
}

/// Имена без лишних пробелов, пустых и повторов (без учёта регистра и «ё»).
fn clean_names(list: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    list.iter()
        .map(|name| text::clean(name))
        .filter(|name| !name.is_empty() && seen.insert(sort::fold(name)))
        .collect()
}

/// Однострочное значение: лишние пробелы убираются, пустое — очистить поле.
fn clean_line(value: &mut Option<Option<String>>) {
    if let Some(v) = value {
        *v = v.as_deref().and_then(text::non_empty);
    }
}

fn check_rating(rating: Option<u8>) -> Result<()> {
    match rating {
        Some(r) if r > 5 => Err(invalid("rating")),
        _ => Ok(()),
    }
}

fn check_index(index: f64) -> Result<()> {
    if index.is_finite() && (0.0..=MAX_SERIES_INDEX).contains(&index) {
        Ok(())
    } else {
        Err(invalid("seriesIndex"))
    }
}

impl BookChanges {
    /// Проверяет значения и приводит их к виду, в котором они хранятся.
    pub(crate) fn cleaned(mut self) -> Result<Self> {
        if let Some(title) = &mut self.title {
            *title = text::clean(title);
            if title.is_empty() {
                return Err(invalid("title"));
            }
        }
        if let Some(authors) = &mut self.authors {
            *authors = clean_names(authors);
            if authors.is_empty() {
                return Err(invalid("authors"));
            }
        }
        if let Some(tags) = &mut self.tags {
            *tags = clean_names(tags);
        }
        if let Some(shelves) = &mut self.shelves {
            *shelves = clean_names(shelves);
        }
        for value in [
            &mut self.series,
            &mut self.publisher,
            &mut self.language,
            &mut self.published,
            &mut self.isbn,
        ] {
            clean_line(value);
        }
        if let Some(description) = &mut self.description {
            *description = description
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .map(str::to_string);
        }
        check_rating(self.rating)?;
        if let Some(Some(index)) = self.series_index {
            check_index(index)?;
        }
        Ok(self)
    }

    /// Меняет ли изменение папку книги (по полям, что есть в шаблоне папок).
    fn touches_path(&self, template: &paths::FolderTemplate) -> bool {
        self.title.is_some()
            || self.authors.is_some()
            || (self.series.is_some() && template.uses("series"))
            || (self.series_index.is_some() && template.uses("series_index"))
            || (self.publisher.is_some() && template.uses("publisher"))
            || (self.language.is_some() && template.uses("language"))
            || (self.published.is_some() && template.uses("year"))
    }
}

impl BulkChanges {
    fn cleaned(mut self) -> Result<Self> {
        if let Some(authors) = &mut self.authors {
            *authors = clean_names(authors);
            if authors.is_empty() {
                return Err(invalid("authors"));
            }
        }
        self.add_tags = clean_names(&self.add_tags);
        self.remove_tags = clean_names(&self.remove_tags);
        self.add_shelves = clean_names(&self.add_shelves);
        self.remove_shelves = clean_names(&self.remove_shelves);
        clean_line(&mut self.series);
        clean_line(&mut self.publisher);
        clean_line(&mut self.language);
        check_rating(self.rating)?;
        if let Some(start) = self.series_start {
            check_index(start)?;
        }
        Ok(self)
    }

    /// Меняются ли полки (нужны текущие полки книги).
    fn touches_shelves(&self) -> bool {
        !self.add_shelves.is_empty() || !self.remove_shelves.is_empty()
    }

    /// Изменения для книги с номером `position` в списке; `tags` и `shelves` — её текущие теги
    /// и полки.
    fn for_book(&self, position: usize, tags: Vec<String>, shelves: Vec<String>) -> BookChanges {
        let tags = (!self.add_tags.is_empty() || !self.remove_tags.is_empty())
            .then(|| merge_names(tags, &self.add_tags, &self.remove_tags));
        let shelves = self
            .touches_shelves()
            .then(|| merge_names(shelves, &self.add_shelves, &self.remove_shelves));
        let numbered = matches!(self.series, Some(Some(_)));
        let series_index = match self.series_start {
            #[allow(clippy::cast_precision_loss)]
            Some(start) if numbered => Some(Some(start + position as f64)),
            _ => None,
        };
        BookChanges {
            authors: self.authors.clone(),
            series: self.series.clone(),
            series_index,
            rating: self.rating,
            tags,
            publisher: self.publisher.clone(),
            language: self.language.clone(),
            status: self.status,
            shelves,
            custom: self.custom.clone(),
            ..BookChanges::default()
        }
    }
}

/// Имена после правки: без убранных (без учёта регистра и «ё»), с добавленными.
fn merge_names(current: Vec<String>, add: &[String], remove: &[String]) -> Vec<String> {
    let remove: HashSet<String> = remove.iter().map(|t| sort::fold(t)).collect();
    let mut out: Vec<String> = current
        .into_iter()
        .filter(|t| !remove.contains(&sort::fold(t)))
        .collect();
    out.extend(add.iter().cloned());
    clean_names(&out)
}

/// Изменяет одну книгу.
pub fn update_book(
    conn: &mut Connection,
    lib: &Library,
    id: i64,
    changes: BookChanges,
    now: i64,
) -> Result<EditResult> {
    let changes = changes.cleaned()?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    apply(&tx, id, &changes, now)?;
    let mut result = EditResult {
        changed: 1,
        ..EditResult::default()
    };
    let mut moves = Vec::new();
    if changes.touches_path(&lib.folder_template()) {
        relocate(&tx, lib, id, &mut moves, &mut result)?;
    }
    remove_orphans(&tx)?;
    finish(tx, lib, &moves)?;
    Ok(result)
}

/// Изменяет несколько книг одинаково, пачками по BATCH; номера в серии идут в порядке `ids`.
pub fn update_books(
    conn: &mut Connection,
    lib: &Library,
    ids: &[i64],
    changes: BulkChanges,
    now: i64,
    tick: Tick<'_>,
) -> Result<EditResult> {
    let changes = changes.cleaned()?;
    update_each(conn, lib, ids, now, tick, &mut |tx, id, position| {
        let tags = book_strings(tx, BOOK_TAGS, id)?;
        let shelves = if changes.touches_shelves() {
            book_strings(tx, shelves::BOOK_SHELVES, id)?
        } else {
            Vec::new()
        };
        Ok(Some(changes.for_book(position, tags, shelves)))
    })
}

/// Изменения книги `id` (`position` — её номер в списке); None — книгу не трогать.
pub(crate) type EachChange<'a> =
    &'a mut dyn FnMut(&Connection, i64, usize) -> Result<Option<BookChanges>>;

/// Изменяет книги по одной (у каждой — свои изменения) пачками по BATCH: одна транзакция на
/// пачку, ход работы — `tick`. Удалённые за это время книги пропускаются.
pub(crate) fn update_each(
    conn: &mut Connection,
    lib: &Library,
    ids: &[i64],
    now: i64,
    tick: Tick<'_>,
    changes: EachChange<'_>,
) -> Result<EditResult> {
    let mut result = EditResult::default();
    let total = ids.len() as u64;
    let template = lib.folder_template();
    let mut stopped = Ok(());
    for (batch, chunk) in ids.chunks(BATCH).enumerate() {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut moves = Vec::new();
        for (offset, &id) in chunk.iter().enumerate() {
            let Some(book) = changes(&tx, id, batch * BATCH + offset)? else {
                continue;
            };
            match apply(&tx, id, &book, now) {
                // Книгу успели удалить — пропускаем.
                Err(Error::NotFound) => continue,
                other => other?,
            }
            result.changed += 1;
            if book.touches_path(&template) {
                relocate(&tx, lib, id, &mut moves, &mut result)?;
            }
        }
        finish(tx, lib, &moves)?;
        let done = ((batch + 1) * BATCH).min(ids.len()) as u64;
        if let Err(e) = tick(done, total) {
            stopped = Err(e);
            break;
        }
    }
    // Авторы, теги и серии без книг — одним проходом в конце (и после отмены).
    remove_orphans(conn)?;
    stopped.map(|()| result)
}

/// Фиксирует транзакцию; если не вышло — возвращает файлы на прежние места.
fn finish(tx: Transaction<'_>, lib: &Library, moves: &[Move]) -> Result<()> {
    if let Err(err) = tx.commit() {
        for m in moves.iter().rev() {
            m.revert();
        }
        return Err(err.into());
    }
    for m in moves {
        m.remove_empty_parent(lib.root());
    }
    Ok(())
}

pub(crate) const BOOK_AUTHORS: &str =
    "SELECT a.name FROM book_authors ba JOIN authors a ON a.id = ba.author_id
     WHERE ba.book_id = ?1 ORDER BY ba.position";
pub(crate) const BOOK_TAGS: &str = "SELECT t.name FROM book_tags bt JOIN tags t ON t.id = bt.tag_id
     WHERE bt.book_id = ?1 ORDER BY t.sort";

pub(crate) fn book_strings(conn: &Connection, sql: &str, id: i64) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map([id], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Записывает изменения в базу (без переименования файлов).
pub(crate) fn apply(tx: &Transaction<'_>, id: i64, c: &BookChanges, now: i64) -> Result<()> {
    let exists = tx
        .prepare_cached("SELECT 1 FROM books WHERE id = ?1")?
        .query_row([id], |_| Ok(()))
        .optional()?
        .is_some();
    if !exists {
        return Err(Error::NotFound);
    }
    if let Some(title) = &c.title {
        tx.prepare_cached("UPDATE books SET title = ?1, sort_title = ?2 WHERE id = ?3")?
            .execute(params![title, sort::title_sort(title), id])?;
    }
    if let Some(authors) = &c.authors {
        tx.prepare_cached("DELETE FROM book_authors WHERE book_id = ?1")?
            .execute([id])?;
        for (position, name) in authors.iter().enumerate() {
            let author = Author {
                name: name.clone(),
                sort: None,
            };
            let author_id = upsert_author(tx, &author)?;
            tx.prepare_cached(
                "INSERT OR IGNORE INTO book_authors (book_id, author_id, position) VALUES (?1, ?2, ?3)",
            )?
            .execute(params![
                id,
                author_id,
                i64::try_from(position).unwrap_or(i64::MAX)
            ])?;
        }
    }
    if let Some(series) = &c.series {
        match series {
            Some(name) => {
                let series_id = upsert_named(tx, Named::Series, name)?;
                // Без явного номера книга, впервые попавшая в серию, получает номер 1.
                tx.prepare_cached(
                    "UPDATE books SET series_id = ?1, series_index = coalesce(series_index, 1) WHERE id = ?2",
                )?
                .execute(params![series_id, id])?;
            }
            None => {
                tx.prepare_cached(
                    "UPDATE books SET series_id = NULL, series_index = NULL WHERE id = ?1",
                )?
                .execute([id])?;
            }
        }
    }
    if let Some(index) = c.series_index {
        tx.prepare_cached("UPDATE books SET series_index = ?1 WHERE id = ?2")?
            .execute(params![index, id])?;
    }
    if let Some(rating) = c.rating {
        tx.prepare_cached("UPDATE books SET rating = ?1 WHERE id = ?2")?
            .execute(params![rating, id])?;
    }
    if let Some(tags) = &c.tags {
        tx.prepare_cached("DELETE FROM book_tags WHERE book_id = ?1")?
            .execute([id])?;
        for tag in tags {
            let tag_id = upsert_named(tx, Named::Tag, tag)?;
            tx.prepare_cached("INSERT OR IGNORE INTO book_tags (book_id, tag_id) VALUES (?1, ?2)")?
                .execute(params![id, tag_id])?;
        }
    }
    let columns: [(&str, &Option<Option<String>>); 5] = [
        (
            "UPDATE books SET publisher = ?1 WHERE id = ?2",
            &c.publisher,
        ),
        ("UPDATE books SET language = ?1 WHERE id = ?2", &c.language),
        (
            "UPDATE books SET published = ?1 WHERE id = ?2",
            &c.published,
        ),
        ("UPDATE books SET isbn = ?1 WHERE id = ?2", &c.isbn),
        (
            "UPDATE books SET description = ?1 WHERE id = ?2",
            &c.description,
        ),
    ];
    for (sql, value) in columns {
        if let Some(value) = value {
            tx.prepare_cached(sql)?.execute(params![value, id])?;
        }
    }
    if let Some(status) = c.status {
        tx.prepare_cached(
            "UPDATE books SET read_status = ?1, read_status_at = ?2 WHERE id = ?3 AND read_status <> ?1",
        )?
        .execute(params![status.code(), shelves::status_time(status, now), id])?;
    }
    if let Some(list) = &c.shelves {
        shelves::set_book_shelves(tx, id, list, now)?;
    }
    if !c.custom.is_empty() {
        let columns = custom::list(tx)?;
        for (column_id, value) in &c.custom {
            let column = columns
                .iter()
                .find(|col| col.id == *column_id)
                .ok_or(Error::NotFound)?;
            custom::set_value(tx, column, id, value)?;
        }
    }
    refresh_keys(tx, id, now)
}

/// Пересчитывает ключи книги (сортировка по автору, дубликаты, поиск) и время изменения:
/// после правки книги или справочника (авторов, серий, тегов, издателей).
pub(crate) fn refresh_keys(conn: &Connection, id: i64, now: i64) -> Result<()> {
    // Книга сортируется по первому автору — так, как он записан в таблице авторов.
    conn.prepare_cached(
        "UPDATE books SET author_sort = coalesce((SELECT a.sort FROM book_authors ba
             JOIN authors a ON a.id = ba.author_id WHERE ba.book_id = ?1 ORDER BY ba.position LIMIT 1), '')
         WHERE id = ?1",
    )?
    .execute([id])?;
    // Ключ дубликатов следует за названием и авторами.
    let title: String = conn
        .prepare_cached("SELECT title FROM books WHERE id = ?1")?
        .query_row([id], |r| r.get(0))?;
    let authors = book_strings(conn, BOOK_AUTHORS, id)?;
    conn.prepare_cached("UPDATE books SET dedup_key = ?1, modified_at = ?2 WHERE id = ?3")?
        .execute(params![sort::dedup_key(&title, &authors), now, id])?;
    derived::refresh(conn, id)
}

/// Приводит папки и имена файлов книг к их названию и авторам — пачками по BATCH
/// (после переименования автора или смены шаблона). Возвращает, сколько книг не перенесено.
pub fn relocate_books(
    conn: &mut Connection,
    lib: &Library,
    ids: &[i64],
    tick: Tick<'_>,
) -> Result<usize> {
    let mut result = EditResult::default();
    let total = ids.len() as u64;
    for (batch, chunk) in ids.chunks(BATCH).enumerate() {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut moves = Vec::new();
        for &id in chunk {
            relocate(&tx, lib, id, &mut moves, &mut result)?;
        }
        finish(tx, lib, &moves)?;
        tick(((batch + 1) * BATCH).min(ids.len()) as u64, total)?;
    }
    Ok(result.not_moved)
}

/// Убирает авторов, теги и серии, у которых не осталось книг.
pub(crate) fn remove_orphans(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "DELETE FROM authors WHERE id NOT IN (SELECT author_id FROM book_authors);
         DELETE FROM tags WHERE id NOT IN (SELECT tag_id FROM book_tags);
         DELETE FROM series WHERE id NOT IN (SELECT series_id FROM books WHERE series_id IS NOT NULL);",
    )?;
    custom::remove_orphan_items(conn)?;
    Ok(())
}

/// Перенос папки книги и переименование её файлов.
struct Move {
    from: PathBuf,
    to: PathBuf,
    /// Старое и новое имя файлов внутри папки.
    files: Vec<(String, String)>,
}

impl Move {
    fn moves_dir(&self) -> bool {
        self.from != self.to
    }

    /// Переносит; при ошибке возвращает уже сделанное обратно.
    fn run(&self) -> io::Result<()> {
        if self.moves_dir() {
            // Папка с тем же именем без учёта регистра — это та же папка (Windows).
            let same = self.from.to_string_lossy().to_lowercase()
                == self.to.to_string_lossy().to_lowercase();
            if self.to.exists() && !same {
                return Err(io::Error::from(io::ErrorKind::AlreadyExists));
            }
            if let Some(parent) = self.to.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::rename(&self.from, &self.to)?;
        }
        for (done, (old, new)) in self.files.iter().enumerate() {
            if let Err(err) = fs::rename(self.to.join(old), self.to.join(new)) {
                self.undo(done);
                return Err(err);
            }
        }
        Ok(())
    }

    /// Возвращает первые `renamed` файлов и папку на место.
    fn undo(&self, renamed: usize) {
        for (old, new) in self.files[..renamed].iter().rev() {
            let _ = fs::rename(self.to.join(new), self.to.join(old));
        }
        if self.moves_dir() {
            let _ = fs::rename(&self.to, &self.from);
        }
    }

    fn revert(&self) {
        self.undo(self.files.len());
    }

    /// Опустевшие папки, где лежала книга (автора, серии…), — до корня библиотеки.
    fn remove_empty_parent(&self, root: &Path) {
        if !self.moves_dir() {
            return;
        }
        let mut dir = self.from.parent();
        while let Some(d) = dir.filter(|d| *d != root && d.starts_with(root)) {
            // Папка, в которую книга переехала, остаётся; remove_dir не трогает непустые.
            if self.to.starts_with(d) || fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
    }
}

/// Приводит папку и имена файлов к текущим названию и авторам.
fn relocate(
    tx: &Transaction<'_>,
    lib: &Library,
    id: i64,
    moves: &mut Vec<Move>,
    result: &mut EditResult,
) -> Result<()> {
    #[allow(clippy::type_complexity)]
    let (title, old_path, series, series_index, publisher, language, published): (
        String,
        String,
        Option<String>,
        Option<f64>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = tx
        .prepare_cached(
            "SELECT b.title, b.path, s.name, b.series_index, b.publisher, b.language, b.published
               FROM books b LEFT JOIN series s ON s.id = b.series_id WHERE b.id = ?1",
        )?
        .query_row([id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?;
    let authors = book_strings(tx, BOOK_AUTHORS, id)?;
    let author = authors.join(" & ");
    let first_author = authors
        .first()
        .map(|a| sort::author_sort(a))
        .unwrap_or_default();
    let new_path = lib.folder_template().render(&paths::BookFields {
        author: &author,
        author_sort: &first_author,
        title: &title,
        series: series.as_deref(),
        series_index,
        publisher: publisher.as_deref(),
        language: language.as_deref(),
        published: published.as_deref(),
        id,
    });
    let formats: Vec<(i64, String, String)> = tx
        .prepare_cached("SELECT id, format, file_name FROM formats WHERE book_id = ?1 ORDER BY id")?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut files = Vec::new();
    let mut renamed = Vec::new();
    for (format_id, code, file_name) in formats {
        let Some(format) = Format::from_code(&code) else {
            continue;
        };
        let new_name = paths::book_file_name(&title, &author, format.extension());
        if new_name != file_name {
            files.push((file_name, new_name.clone()));
            renamed.push((format_id, new_name));
        }
    }
    if new_path == old_path && files.is_empty() {
        return Ok(());
    }
    let m = Move {
        from: lib.book_dir(&old_path),
        to: lib.book_dir(&new_path),
        files,
    };
    if m.run().is_err() {
        result.not_moved += 1;
        return Ok(());
    }
    tx.prepare_cached("UPDATE books SET path = ?1 WHERE id = ?2")?
        .execute(params![new_path, id])?;
    for (format_id, name) in renamed {
        tx.prepare_cached("UPDATE formats SET file_name = ?1 WHERE id = ?2")?
            .execute(params![name, format_id])?;
    }
    moves.push(m);
    Ok(())
}

/// Ставит обложку из картинки. `version` — новая версия (время в мс): адрес миниатюры меняется,
/// и интерфейс не показывает старую из кэша. Возвращает итоговую версию.
pub fn set_cover(
    conn: &Connection,
    lib: &Library,
    id: i64,
    image: Vec<u8>,
    version: i64,
) -> Result<i64> {
    let cover = covers::prepare(image)?;
    let path: String = conn
        .query_row("SELECT path FROM books WHERE id = ?1", [id], |r| r.get(0))
        .optional()?
        .ok_or(Error::NotFound)?;
    let dir = lib.book_dir(&path);
    let old: Option<String> = conn
        .query_row(
            "SELECT file_name FROM covers WHERE book_id = ?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    let file_name = format!("cover.{}", cover.extension);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(&file_name), &cover.original)?;
    if let Some(old) = old.filter(|old| *old != file_name) {
        let _ = fs::remove_file(dir.join(old));
    }
    fs::write(lib.thumb_path(id), &cover.thumbnail)?;
    let version: i64 = conn.query_row(
        "INSERT INTO covers (book_id, file_name, width, height, version) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(book_id) DO UPDATE SET file_name = excluded.file_name, width = excluded.width,
             height = excluded.height, version = max(excluded.version, covers.version + 1)
         RETURNING version",
        params![id, file_name, cover.width, cover.height, version],
        |r| r.get(0),
    )?;
    super::opf::mark(conn, id)?;
    Ok(version)
}

/// Убирает обложку книги (файл и миниатюру).
pub fn remove_cover(conn: &Connection, lib: &Library, id: i64) -> Result<()> {
    let Some((path, file_name)) = super::queries::cover_file(conn, id)? else {
        return Ok(());
    };
    conn.execute("DELETE FROM covers WHERE book_id = ?1", [id])?;
    super::opf::mark(conn, id)?;
    let _ = fs::remove_file(lib.book_dir(&path).join(file_name));
    let _ = fs::remove_file(lib.thumb_path(id));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_are_unchanged_and_null_clears() {
        let c: BookChanges =
            serde_json::from_str(r#"{"title":"А","series":null,"publisher":"  Б  "}"#).unwrap();
        assert_eq!(c.title.as_deref(), Some("А"));
        assert_eq!(c.series, Some(None));
        assert_eq!(c.publisher, Some(Some("  Б  ".into())));
        assert_eq!(c.language, None);
        assert!(serde_json::from_str::<BookChanges>(r#"{"unknown":1}"#).is_err());
    }

    #[test]
    fn cleans_and_validates() {
        let c = BookChanges {
            title: Some("  Война   и мир ".into()),
            authors: Some(vec![
                "Лев Толстой".into(),
                " лев  толстой ".into(),
                String::new(),
            ]),
            tags: Some(vec!["Ёлки".into(), "елки".into(), "Проза".into()]),
            publisher: Some(Some("   ".into())),
            ..BookChanges::default()
        }
        .cleaned()
        .unwrap();
        assert_eq!(c.title.as_deref(), Some("Война и мир"));
        assert_eq!(c.authors, Some(vec!["Лев Толстой".to_string()]));
        assert_eq!(c.tags, Some(vec!["Ёлки".to_string(), "Проза".to_string()]));
        assert_eq!(c.publisher, Some(None));

        let bad = |c: BookChanges| matches!(c.cleaned(), Err(Error::InvalidInput(_)));
        assert!(bad(BookChanges {
            title: Some("  ".into()),
            ..BookChanges::default()
        }));
        assert!(bad(BookChanges {
            authors: Some(vec![" ".into()]),
            ..BookChanges::default()
        }));
        assert!(bad(BookChanges {
            rating: Some(6),
            ..BookChanges::default()
        }));
        assert!(bad(BookChanges {
            series_index: Some(Some(f64::NAN)),
            ..BookChanges::default()
        }));
        assert!(bad(BookChanges {
            series_index: Some(Some(-1.0)),
            ..BookChanges::default()
        }));
    }

    #[test]
    fn bulk_numbering_and_tags() {
        let bulk = BulkChanges {
            series: Some(Some("Цикл".into())),
            series_start: Some(3.0),
            add_tags: vec!["Новое".into()],
            remove_tags: vec!["старое".into()],
            ..BulkChanges::default()
        }
        .cleaned()
        .unwrap();
        let book = bulk.for_book(2, vec!["Старое".into(), "Оставить".into()], Vec::new());
        assert_eq!(book.series_index, Some(Some(5.0)));
        assert_eq!(
            book.tags,
            Some(vec!["Оставить".to_string(), "Новое".to_string()])
        );
        assert_eq!(book.shelves, None);
        // Без новой серии номера не трогаем.
        let keep = BulkChanges {
            series_start: Some(1.0),
            ..BulkChanges::default()
        };
        assert_eq!(keep.for_book(0, Vec::new(), Vec::new()).series_index, None);
        assert_eq!(keep.for_book(0, Vec::new(), Vec::new()).tags, None);
    }

    #[test]
    fn bulk_shelves_and_status() {
        let bulk = BulkChanges {
            status: Some(ReadStatus::Want),
            add_shelves: vec![" Отпуск ".into()],
            remove_shelves: vec!["ДАЧА".into()],
            ..BulkChanges::default()
        }
        .cleaned()
        .unwrap();
        let book = bulk.for_book(0, Vec::new(), vec!["Дача".into(), "Море".into()]);
        assert_eq!(book.status, Some(ReadStatus::Want));
        assert_eq!(
            book.shelves,
            Some(vec!["Море".to_string(), "Отпуск".to_string()])
        );
        assert_eq!(book.tags, None);
    }
}

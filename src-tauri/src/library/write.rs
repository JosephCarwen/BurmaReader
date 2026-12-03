//! Запись в библиотеку: добавление книг при импорте и удаление.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};

use super::{Library, derived, paths, sort};
use crate::covers::PreparedCover;
use crate::error::Result;
use crate::formats::{Author, BookMeta, Format};

/// Книга, разобранная и готовая к записи.
pub struct NewBook<'a> {
    pub meta: &'a BookMeta,
    pub format: Format,
    pub source: &'a Path,
    pub size: u64,
    pub cover: Option<&'a PreparedCover>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Новая книга.
    Added(i64),
    /// Книга уже была, добавлен новый формат.
    Merged(i64),
    /// Такая книга в этом формате уже есть.
    Duplicate(i64),
}

/// Удаляет созданные файлы и пустые папки, если запись книги не удалась.
#[derive(Default)]
/// Файлы и папки, созданные операцией: если она не дошла до конца (armed), они удаляются.
pub(crate) struct Cleanup {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    pub(crate) armed: bool,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        for f in &self.files {
            let _ = fs::remove_file(f);
        }
        for d in self.dirs.iter().rev() {
            let _ = fs::remove_dir(d);
        }
    }
}

impl Cleanup {
    pub(crate) fn armed() -> Self {
        Self {
            files: Vec::new(),
            dirs: Vec::new(),
            armed: true,
        }
    }

    /// Создаёт папку и запоминает все уровни, которых раньше не было.
    pub(crate) fn create_dir(&mut self, dir: &Path) -> Result<()> {
        let mut missing = Vec::new();
        let mut current = Some(dir);
        while let Some(d) = current {
            if d.exists() {
                break;
            }
            missing.push(d.to_path_buf());
            current = d.parent();
        }
        fs::create_dir_all(dir)?;
        self.dirs.extend(missing.into_iter().rev());
        Ok(())
    }

    fn write(&mut self, path: PathBuf, bytes: &[u8]) -> Result<()> {
        fs::write(&path, bytes)?;
        self.files.push(path);
        Ok(())
    }

    pub(crate) fn copy(&mut self, from: &Path, to: PathBuf) -> Result<()> {
        fs::copy(from, &to)?;
        self.files.push(to);
        Ok(())
    }
}

/// Добавляет книгу. Вызывать внутри транзакции (savepoint): при ошибке её нужно откатить.
pub fn add_book(conn: &Connection, lib: &Library, book: &NewBook<'_>, now: i64) -> Result<Outcome> {
    let meta = book.meta;
    let title = meta.title.as_deref().unwrap_or("—");
    let names: Vec<String> = meta.authors.iter().map(|a| a.name.clone()).collect();
    let display_author = names.join(" & ");
    let key = sort::dedup_key(title, &names);

    let existing: Option<i64> = conn
        .prepare_cached("SELECT id FROM books WHERE dedup_key = ?1 ORDER BY id LIMIT 1")?
        .query_row([&key], |r| r.get(0))
        .optional()?;
    if let Some(id) = existing {
        return merge(conn, lib, id, book, &display_author, now);
    }

    let author_sort = meta
        .authors
        .first()
        .map(author_sort_key)
        .unwrap_or_default();
    let series_id = match &meta.series {
        Some(s) => Some(upsert_named(conn, Named::Series, s)?),
        None => None,
    };
    conn.prepare_cached(
        "INSERT INTO books (title, sort_title, author_sort, series_id, series_index, rating, description,
                            publisher, language, published, isbn, path, dedup_key, added_at, modified_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, '', ?12, ?13, ?13)",
    )?
    .execute(params![
        title,
        sort::title_sort(title),
        author_sort,
        series_id,
        meta.series_index,
        meta.rating.unwrap_or(0),
        meta.description,
        meta.publisher,
        meta.language,
        meta.published,
        meta.isbn,
        key,
        now,
    ])?;
    let id = conn.last_insert_rowid();
    let first_author = names
        .first()
        .map(|n| sort::author_sort(n))
        .unwrap_or_default();
    let relative = lib.folder_template().render(&paths::BookFields {
        author: &display_author,
        author_sort: &first_author,
        title,
        series: meta.series.as_deref(),
        series_index: meta.series_index,
        publisher: meta.publisher.as_deref(),
        language: meta.language.as_deref(),
        published: meta.published.as_deref(),
        id,
    });
    conn.prepare_cached("UPDATE books SET path = ?1 WHERE id = ?2")?
        .execute(params![relative, id])?;

    for (position, author) in meta.authors.iter().enumerate() {
        let author_id = upsert_author(conn, author)?;
        conn.prepare_cached(
            "INSERT OR IGNORE INTO book_authors (book_id, author_id, position) VALUES (?1, ?2, ?3)",
        )?
        .execute(params![
            id,
            author_id,
            i64::try_from(position).unwrap_or(i64::MAX)
        ])?;
    }
    for tag in &meta.tags {
        let tag_id = upsert_named(conn, Named::Tag, tag)?;
        conn.prepare_cached("INSERT OR IGNORE INTO book_tags (book_id, tag_id) VALUES (?1, ?2)")?
            .execute(params![id, tag_id])?;
    }

    let dir = lib.book_dir(&relative);
    let mut cleanup = Cleanup::armed();
    cleanup.create_dir(&dir)?;
    add_format(conn, &mut cleanup, id, &dir, title, &display_author, book)?;
    if let Some(cover) = book.cover {
        store_cover(conn, lib, &mut cleanup, id, &dir, cover)?;
    }
    derived::refresh(conn, id)?;
    cleanup.armed = false;
    Ok(Outcome::Added(id))
}

fn merge(
    conn: &Connection,
    lib: &Library,
    id: i64,
    book: &NewBook<'_>,
    display_author: &str,
    now: i64,
) -> Result<Outcome> {
    let has_format: bool = conn
        .prepare_cached("SELECT 1 FROM formats WHERE book_id = ?1 AND format = ?2")?
        .query_row(params![id, book.format.code()], |_| Ok(()))
        .optional()?
        .is_some();
    if has_format {
        return Ok(Outcome::Duplicate(id));
    }
    let (relative, title): (String, String) =
        conn.query_row("SELECT path, title FROM books WHERE id = ?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    let dir = lib.book_dir(&relative);
    let mut cleanup = Cleanup::armed();
    cleanup.create_dir(&dir)?;
    add_format(conn, &mut cleanup, id, &dir, &title, display_author, book)?;
    let has_cover = conn
        .query_row("SELECT 1 FROM covers WHERE book_id = ?1", [id], |_| Ok(()))
        .optional()?
        .is_some();
    if !has_cover && let Some(cover) = book.cover {
        store_cover(conn, lib, &mut cleanup, id, &dir, cover)?;
    }
    conn.execute(
        "UPDATE books SET modified_at = ?1 WHERE id = ?2",
        params![now, id],
    )?;
    derived::refresh(conn, id)?;
    cleanup.armed = false;
    Ok(Outcome::Merged(id))
}

fn add_format(
    conn: &Connection,
    cleanup: &mut Cleanup,
    id: i64,
    dir: &Path,
    title: &str,
    author: &str,
    book: &NewBook<'_>,
) -> Result<()> {
    let file_name = unique_name(
        dir,
        &paths::book_file_name(title, author, book.format.extension()),
    );
    cleanup.copy(book.source, dir.join(&file_name))?;
    conn.prepare_cached(
        "INSERT INTO formats (book_id, format, file_name, size, source_key)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?
    .execute(params![
        id,
        book.format.code(),
        file_name,
        i64::try_from(book.size).unwrap_or(i64::MAX),
        super::moon::source_key(book.source)
    ])?;
    Ok(())
}

fn store_cover(
    conn: &Connection,
    lib: &Library,
    cleanup: &mut Cleanup,
    id: i64,
    dir: &Path,
    cover: &PreparedCover,
) -> Result<()> {
    let file_name = format!("cover.{}", cover.extension);
    cleanup.write(dir.join(&file_name), &cover.original)?;
    cleanup.write(lib.thumb_path(id), &cover.thumbnail)?;
    conn.prepare_cached(
        "INSERT INTO covers (book_id, file_name, width, height, version) VALUES (?1, ?2, ?3, ?4, 1)
         ON CONFLICT(book_id) DO UPDATE SET file_name = excluded.file_name, width = excluded.width,
             height = excluded.height, version = covers.version + 1",
    )?
    .execute(params![id, file_name, cover.width, cover.height])?;
    Ok(())
}

/// Имя файла, которого ещё нет в папке («Название (2).epub»).
pub(crate) fn unique_name(dir: &Path, name: &str) -> String {
    if !dir.join(name).exists() {
        return name.to_string();
    }
    let (stem, ext) = name.split_once('.').unwrap_or((name, ""));
    (2..)
        .map(|n| {
            if ext.is_empty() {
                format!("{stem} ({n})")
            } else {
                format!("{stem} ({n}).{ext}")
            }
        })
        .find(|candidate| !dir.join(candidate).exists())
        .unwrap_or_else(|| name.to_string())
}

pub(crate) fn author_sort_key(author: &Author) -> String {
    sort::fold(
        &author
            .sort
            .clone()
            .unwrap_or_else(|| sort::author_sort(&author.name)),
    )
}

pub(crate) fn upsert_author(conn: &Connection, author: &Author) -> Result<i64> {
    Ok(conn
        .prepare_cached(
            "INSERT INTO authors (name, sort, key) VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET name = excluded.name RETURNING id",
        )?
        .query_row(
            params![
                author.name,
                author_sort_key(author),
                sort::fold(&author.name)
            ],
            |r| r.get(0),
        )?)
}

#[derive(Clone, Copy)]
pub(crate) enum Named {
    Series,
    Tag,
}

pub(crate) fn upsert_named(conn: &Connection, kind: Named, name: &str) -> Result<i64> {
    let sql = match kind {
        Named::Series => {
            "INSERT INTO series (name, sort) VALUES (?1, ?2) ON CONFLICT(sort) DO UPDATE SET sort = excluded.sort RETURNING id"
        }
        Named::Tag => {
            "INSERT INTO tags (name, sort) VALUES (?1, ?2) ON CONFLICT(sort) DO UPDATE SET sort = excluded.sort RETURNING id"
        }
    };
    Ok(conn
        .prepare_cached(sql)?
        .query_row(params![name, sort::fold(name)], |r| r.get(0))?)
}

/// Удаляет книги из базы. Возвращает их папки: их нужно убрать с диска (в Корзину).
pub fn delete_books(conn: &mut Connection, lib: &Library, ids: &[i64]) -> Result<Vec<PathBuf>> {
    let tx = conn.transaction()?;
    let mut dirs = Vec::with_capacity(ids.len());
    {
        let mut select = tx.prepare_cached("SELECT path FROM books WHERE id = ?1")?;
        let mut delete = tx.prepare_cached("DELETE FROM books WHERE id = ?1")?;
        for &id in ids {
            if let Some(path) = select
                .query_row([id], |r| r.get::<_, String>(0))
                .optional()?
            {
                dirs.push(lib.book_dir(&path));
                derived::forget(&tx, id)?;
                delete.execute([id])?;
            }
        }
    }
    super::edit::remove_orphans(&tx)?;
    tx.commit()?;
    for &id in ids {
        let _ = fs::remove_file(lib.thumb_path(id));
    }
    Ok(dirs)
}

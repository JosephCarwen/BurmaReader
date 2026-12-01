//! Проверка библиотеки, как в Calibre: база против файлов на диске, и исправление того,
//! что можно исправить без потерь.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::edit::Tick;
use super::{Library, derived, opf};
use crate::covers;
use crate::error::{Error, Result};

/// Не больше стольких записей в каждом разделе отчёта.
const MAX_ITEMS: usize = 1000;
/// Файлы в корне библиотеки, которые там и должны быть.
const ROOT_FILES: [&str; 3] = ["burmareader.db", "burmareader.db-wal", "burmareader.db-shm"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookIssue {
    pub id: i64,
    pub title: String,
    /// Формат или файл, к которому относится запись (если есть).
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReport {
    pub books: usize,
    /// Ответ PRAGMA quick_check, если он не «ok».
    pub database: Vec<String>,
    pub missing_dirs: Vec<BookIssue>,
    pub missing_files: Vec<BookIssue>,
    pub wrong_sizes: Vec<BookIssue>,
    pub no_formats: Vec<BookIssue>,
    pub missing_covers: Vec<BookIssue>,
    pub missing_thumbs: Vec<BookIssue>,
    /// Файлы, о которых база не знает (пути от корня библиотеки, через «/»).
    pub extra_files: Vec<String>,
    /// Папки, где нет ни одной книги.
    pub extra_dirs: Vec<String>,
    /// Где-то записей больше MAX_ITEMS — показаны не все.
    pub truncated: bool,
}

impl CheckReport {
    fn push<T>(list: &mut Vec<T>, item: T, truncated: &mut bool) {
        if list.len() < MAX_ITEMS {
            list.push(item);
        } else {
            *truncated = true;
        }
    }
}

struct Format {
    code: String,
    file_name: String,
    size: i64,
}

fn key(s: &str) -> String {
    s.to_lowercase()
}

/// Проверяет базу и файлы; `tick` — ход работы по книгам.
pub fn check(conn: &Connection, lib: &Library, tick: Tick<'_>) -> Result<CheckReport> {
    let mut r = CheckReport::default();
    let mut truncated = false;
    let quick: Vec<String> = conn
        .prepare("PRAGMA quick_check")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    if quick != ["ok"] {
        r.database = quick;
    }

    let books: Vec<(i64, String, String)> = conn
        .prepare("SELECT id, title, path FROM books ORDER BY id")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut formats: HashMap<i64, Vec<Format>> = HashMap::new();
    for row in conn
        .prepare("SELECT book_id, format, file_name, size FROM formats")?
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                Format {
                    code: row.get(1)?,
                    file_name: row.get(2)?,
                    size: row.get(3)?,
                },
            ))
        })?
    {
        let (id, format) = row?;
        formats.entry(id).or_default().push(format);
    }
    let covers: HashMap<i64, String> = conn
        .prepare("SELECT book_id, file_name FROM covers")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    r.books = books.len();

    let issue = |id: i64, title: &str, detail: &str| BookIssue {
        id,
        title: title.to_string(),
        detail: detail.to_string(),
    };
    let total = books.len() as u64;
    for (n, (id, title, path)) in books.iter().enumerate() {
        if n % 100 == 0 {
            tick(n as u64, total)?;
        }
        let dir = lib.book_dir(path);
        let own_formats = formats.get(id).map_or(&[][..], Vec::as_slice);
        if own_formats.is_empty() {
            CheckReport::push(&mut r.no_formats, issue(*id, title, ""), &mut truncated);
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            CheckReport::push(&mut r.missing_dirs, issue(*id, title, path), &mut truncated);
            continue;
        };
        // Имена в папке без учёта регистра (Windows).
        let mut present: HashMap<String, (String, bool)> = HashMap::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            present.insert(key(&name), (name, is_dir));
        }
        let mut known: HashSet<String> = HashSet::from([key(opf::FILE_NAME)]);
        for f in own_formats {
            known.insert(key(&f.file_name));
            match fs::metadata(dir.join(&f.file_name)) {
                Ok(meta) if meta.is_file() => {
                    if i64::try_from(meta.len()).unwrap_or(i64::MAX) != f.size {
                        CheckReport::push(
                            &mut r.wrong_sizes,
                            issue(*id, title, &f.code),
                            &mut truncated,
                        );
                    }
                }
                _ => CheckReport::push(
                    &mut r.missing_files,
                    issue(*id, title, &f.code),
                    &mut truncated,
                ),
            }
        }
        if let Some(cover) = covers.get(id) {
            known.insert(key(cover));
            if !dir.join(cover).is_file() {
                CheckReport::push(
                    &mut r.missing_covers,
                    issue(*id, title, cover),
                    &mut truncated,
                );
            } else if !lib.thumb_path(*id).is_file() {
                CheckReport::push(&mut r.missing_thumbs, issue(*id, title, ""), &mut truncated);
            }
        }
        for (k, (name, is_dir)) in &present {
            if known.contains(k) {
                continue;
            }
            let relative = format!("{path}/{name}");
            if *is_dir {
                CheckReport::push(&mut r.extra_dirs, relative, &mut truncated);
            } else {
                CheckReport::push(&mut r.extra_files, relative, &mut truncated);
            }
        }
    }

    // Папки и файлы вне книг: обход от корня по папкам, ведущим к книгам.
    let book_dirs: HashSet<String> = books.iter().map(|(_, _, p)| key(p)).collect();
    let mut ancestors: HashSet<String> = HashSet::new();
    for (_, _, path) in &books {
        let parts: Vec<&str> = path.split('/').collect();
        for end in 1..parts.len() {
            ancestors.insert(key(&parts[..end].join("/")));
        }
    }
    walk(
        lib.root(),
        "",
        &book_dirs,
        &ancestors,
        &mut r,
        &mut truncated,
    )?;
    tick(total, total)?;
    r.truncated = truncated;
    Ok(r)
}

fn walk(
    dir: &Path,
    relative: &str,
    book_dirs: &HashSet<String>,
    ancestors: &HashSet<String>,
    r: &mut CheckReport,
    truncated: &mut bool,
) -> Result<()> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if relative.is_empty() {
            name.clone()
        } else {
            format!("{relative}/{name}")
        };
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            let k = key(&path);
            if book_dirs.contains(&k) {
                continue;
            }
            if ancestors.contains(&k) {
                walk(&entry.path(), &path, book_dirs, ancestors, r, truncated)?;
            } else {
                CheckReport::push(&mut r.extra_dirs, path, truncated);
            }
        } else if !(relative.is_empty() && ROOT_FILES.contains(&key(&name).as_str())) {
            CheckReport::push(&mut r.extra_files, path, truncated);
        }
    }
    Ok(())
}

/// Что исправить.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fix {
    /// Убрать из базы форматы без файлов.
    MissingFiles,
    /// Записать настоящий размер файлов.
    WrongSizes,
    /// Убрать обложки без файла.
    MissingCovers,
    /// Пересоздать миниатюры.
    MissingThumbs,
}

/// Исправляет записи отчёта (каждая проверяется заново). Возвращает, сколько исправлено.
pub fn fix(conn: &mut Connection, lib: &Library, what: Fix, issues: &[BookIssue]) -> Result<usize> {
    let tx = conn.transaction()?;
    let mut fixed = 0;
    for issue in issues {
        let Some(path) = tx
            .query_row("SELECT path FROM books WHERE id = ?1", [issue.id], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
        else {
            continue;
        };
        let dir = lib.book_dir(&path);
        let file: Option<String> = match what {
            Fix::MissingFiles | Fix::WrongSizes => tx
                .query_row(
                    "SELECT file_name FROM formats WHERE book_id = ?1 AND format = ?2",
                    params![issue.id, issue.detail],
                    |r| r.get(0),
                )
                .optional()?,
            Fix::MissingCovers | Fix::MissingThumbs => tx
                .query_row(
                    "SELECT file_name FROM covers WHERE book_id = ?1",
                    [issue.id],
                    |r| r.get(0),
                )
                .optional()?,
        };
        let Some(file) = file else {
            continue;
        };
        let full = dir.join(&file);
        match what {
            Fix::MissingFiles if !full.is_file() => {
                tx.execute(
                    "DELETE FROM formats WHERE book_id = ?1 AND format = ?2",
                    params![issue.id, issue.detail],
                )?;
                derived::refresh(&tx, issue.id)?;
            }
            Fix::WrongSizes => {
                let Ok(meta) = fs::metadata(&full) else {
                    continue;
                };
                tx.execute(
                    "UPDATE formats SET size = ?1 WHERE book_id = ?2 AND format = ?3",
                    params![
                        i64::try_from(meta.len()).unwrap_or(i64::MAX),
                        issue.id,
                        issue.detail
                    ],
                )?;
                derived::refresh(&tx, issue.id)?;
            }
            Fix::MissingCovers if !full.is_file() => {
                tx.execute("DELETE FROM covers WHERE book_id = ?1", [issue.id])?;
                let _ = fs::remove_file(lib.thumb_path(issue.id));
                opf::mark(&tx, issue.id)?;
            }
            Fix::MissingThumbs => {
                // Обложку, которую не прочитать, пропускаем: она останется в отчёте.
                let Some(cover) = fs::read(&full).ok().and_then(|b| covers::prepare(b).ok()) else {
                    continue;
                };
                let thumb = lib.thumb_path(issue.id);
                if let Some(dir) = thumb.parent() {
                    let _ = fs::create_dir_all(dir);
                }
                if fs::write(&thumb, &cover.thumbnail).is_err() {
                    continue;
                }
            }
            _ => continue,
        }
        fixed += 1;
    }
    tx.commit()?;
    Ok(fixed)
}

/// Проверяет, что путь из отчёта (лишний файл или папка) — внутри библиотеки и не её база.
pub fn extra_path(lib: &Library, relative: &str) -> Result<std::path::PathBuf> {
    let parts: Vec<&str> = relative.split('/').collect();
    if relative.is_empty()
        || parts
            .iter()
            .any(|p| p.is_empty() || *p == "." || *p == "..")
        || (parts.len() == 1 && ROOT_FILES.contains(&key(relative).as_str()))
    {
        return Err(Error::InvalidInput("path".into()));
    }
    Ok(lib.book_dir(relative))
}

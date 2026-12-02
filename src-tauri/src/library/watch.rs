//! Слежение за папками: какие папки, уносить ли добавленные файлы в Корзину и какие файлы из них
//! уже брали. Сам поток слежения — crate::watch.
//!
//! Настройки свои у каждой библиотеки (книги из папок попадают в неё): в meta — `watch_folders`
//! (JSON-массив путей) и `watch_delete` ("1" — добавленные файлы уносятся в Корзину). Таблица
//! watch_files (миграция 11) помнит взятые файлы (путь, размер, время изменения): файл берётся
//! снова, только если изменился. Так книга, удалённая из библиотеки, сама из папки не вернётся,
//! а повреждённый файл не разбирается при каждом запуске.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::error::{Error, Result};
use crate::formats::Format;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchSettings {
    pub folders: Vec<PathBuf>,
    /// Уносить добавленные файлы в Корзину.
    pub delete_added: bool,
}

pub fn settings(conn: &Connection) -> Result<WatchSettings> {
    let value = |key: &str| -> Result<Option<String>> {
        Ok(conn
            .prepare_cached("SELECT value FROM meta WHERE key = ?1")?
            .query_row([key], |r| r.get(0))
            .optional()?)
    };
    let folders = value("watch_folders")?
        .and_then(|v| serde_json::from_str::<Vec<PathBuf>>(&v).ok())
        .unwrap_or_default();
    Ok(WatchSettings {
        folders,
        delete_added: value("watch_delete")?.as_deref() == Some("1"),
    })
}

pub fn save_settings(conn: &Connection, settings: &WatchSettings) -> Result<()> {
    let folders =
        serde_json::to_string(&settings.folders).map_err(|e| Error::Other(e.to_string()))?;
    let mut put = conn.prepare_cached(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )?;
    put.execute(params!["watch_folders", folders])?;
    put.execute(params![
        "watch_delete",
        if settings.delete_added { "1" } else { "0" }
    ])?;
    Ok(())
}

/// Файл книги в папке: путь, размер и время изменения (мс от эпохи).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStamp {
    pub path: PathBuf,
    pub size: u64,
    pub modified: i64,
}

impl FileStamp {
    /// Размер и время изменения файла сейчас; None — файла нет.
    pub fn of(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        meta.is_file().then(|| Self {
            path: path.to_path_buf(),
            size: meta.len(),
            modified: millis(meta.modified()),
        })
    }
}

fn millis(time: std::io::Result<SystemTime>) -> i64 {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Папку можно отслеживать: она есть, она не в библиотеке и не пересекается с уже отслеживаемыми
/// (вложенные папки и так просматриваются).
pub fn check_folder(folder: &Path, library_root: &Path, watched: &[PathBuf]) -> Result<()> {
    if !folder.is_dir() {
        return Err(Error::NotFound);
    }
    let canonical = fs::canonicalize(folder)?;
    let root = fs::canonicalize(library_root).unwrap_or_else(|_| library_root.to_path_buf());
    if canonical.starts_with(&root) {
        return Err(Error::WatchFolder("watch_inside_library"));
    }
    for other in watched {
        let other = fs::canonicalize(other).unwrap_or_else(|_| other.clone());
        if canonical.starts_with(&other) || other.starts_with(&canonical) {
            return Err(Error::WatchFolder("watch_nested"));
        }
    }
    Ok(())
}

/// Внутри ли путь папки библиотеки (её книги из отслеживаемой папки не берутся).
pub fn inside(path: &Path, canonical_root: Option<&Path>) -> bool {
    canonical_root.is_some_and(|root| fs::canonicalize(path).is_ok_and(|c| c.starts_with(root)))
}

/// Файлы книг в папке и вложенных (непустые), по пути; папку библиотеки не просматривает.
pub fn scan(folder: &Path, library_root: &Path) -> Vec<FileStamp> {
    let root = fs::canonicalize(library_root).ok();
    let mut out = Vec::new();
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if inside(&dir, root.as_deref()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file()
                && Format::detect(&path).is_some()
                && let Ok(meta) = entry.metadata()
                // Пустой файл — не книга, а заготовка загрузки (Firefox качает в .part рядом).
                && meta.len() > 0
            {
                out.push(FileStamp {
                    path,
                    size: meta.len(),
                    modified: millis(meta.modified()),
                });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Начало путей файлов папки (с разделителем на конце).
fn prefix(folder: &Path) -> String {
    let mut s = key(folder);
    if !s.ends_with(['\\', '/']) {
        s.push(std::path::MAIN_SEPARATOR);
    }
    s
}

/// Взятые файлы папки: путь → (размер, время изменения).
fn seen_in(conn: &Connection, folder: &Path) -> Result<HashMap<String, (i64, i64)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT path, size, modified FROM watch_files WHERE substr(path, 1, length(?1)) = ?1",
    )?;
    let rows = stmt.query_map([prefix(folder)], |r| {
        Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?)))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Файлы, которые ещё не брали или которые с тех пор изменились. Записи о пропавших файлах папки
/// удаляются.
pub fn unseen(conn: &Connection, folder: &Path, files: &[FileStamp]) -> Result<Vec<FileStamp>> {
    let seen = seen_in(conn, folder)?;
    let present: HashSet<String> = files.iter().map(|f| key(&f.path)).collect();
    let mut forget = conn.prepare_cached("DELETE FROM watch_files WHERE path = ?1")?;
    for path in seen.keys().filter(|p| !present.contains(*p)) {
        forget.execute([path])?;
    }
    Ok(files
        .iter()
        .filter(|f| {
            let size = i64::try_from(f.size).unwrap_or(i64::MAX);
            seen.get(&key(&f.path)) != Some(&(size, f.modified))
        })
        .cloned()
        .collect())
}

/// Запоминает файлы как взятые.
pub fn mark_seen(conn: &Connection, files: &[FileStamp], now: i64) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    {
        let mut put = tx.prepare_cached(
            "INSERT INTO watch_files (path, size, modified, seen_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(path) DO UPDATE SET
                 size = excluded.size, modified = excluded.modified, seen_at = excluded.seen_at",
        )?;
        for f in files {
            let size = i64::try_from(f.size).unwrap_or(i64::MAX);
            put.execute(params![key(&f.path), size, f.modified, now])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Забывает файлы папки (её убрали из слежения); возвращает, сколько записей удалено.
pub fn forget_folder(conn: &Connection, folder: &Path) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM watch_files WHERE substr(path, 1, length(?1)) = ?1",
        [prefix(folder)],
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_ends_with_separator() {
        assert!(prefix(Path::new("C:\\Книги")).ends_with(std::path::MAIN_SEPARATOR));
        assert_eq!(prefix(Path::new("C:\\")), "C:\\");
    }
}

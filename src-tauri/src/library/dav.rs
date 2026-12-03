//! Папка WebDAV сервера библиотеки (crate::server::dav): файлы лежат в таблице dav_files базы
//! библиотеки (миграция 13), а не на диске — имена файлов с телефона могут содержать «:», «?» и
//! другие знаки, запрещённые в Windows, а регистр букв в них различается.
//!
//! Путь — от корня папки, части через «/», без «/» по краям: «Apps/Books/.Moon+/Cache/x.po».
//! Корень — пустая строка: он есть всегда и в таблице не хранится.

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::error::Result;

/// Предел одного файла (позиции и выделения MoonReader — байты и килобайты).
pub const MAX_FILE: u64 = 32 << 20;
/// Предел всех файлов вместе.
pub const MAX_TOTAL: i64 = 256 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub is_dir: bool,
    pub size: i64,
    /// Время изменения, мс Unix.
    pub modified: i64,
    pub etag: String,
}

impl Entry {
    /// Имя — последняя часть пути.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }

    fn root() -> Self {
        Self {
            path: String::new(),
            is_dir: true,
            size: 0,
            modified: 0,
            etag: "\"root\"".into(),
        }
    }
}

/// Раскодированный путь из адреса → путь в папке; None — «.», «..» или управляющие знаки.
pub fn normalize(path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in path.split('/') {
        if part.is_empty() {
            continue;
        }
        if part == "." || part == ".." || part.chars().any(char::is_control) {
            return None;
        }
        parts.push(part);
    }
    Some(parts.join("/"))
}

/// Папка, в которой лежит путь ('' — корень).
pub fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn entry(r: &rusqlite::Row<'_>) -> rusqlite::Result<Entry> {
    Ok(Entry {
        path: r.get(0)?,
        is_dir: r.get(1)?,
        size: r.get(2)?,
        modified: r.get(3)?,
        etag: r.get(4)?,
    })
}

const ENTRY: &str = "SELECT path, data IS NULL, size, modified, etag FROM dav_files";

pub fn stat(conn: &Connection, path: &str) -> Result<Option<Entry>> {
    if path.is_empty() {
        return Ok(Some(Entry::root()));
    }
    Ok(conn
        .prepare_cached(&format!("{ENTRY} WHERE path = ?1"))?
        .query_row([path], entry)
        .optional()?)
}

/// Содержимое папки по имени.
pub fn list(conn: &Connection, dir: &str) -> Result<Vec<Entry>> {
    let mut stmt = conn.prepare_cached(&format!("{ENTRY} WHERE parent = ?1 ORDER BY path"))?;
    let rows = stmt.query_map([dir], entry)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Файл и его содержимое (у папки — None).
pub fn read(conn: &Connection, path: &str) -> Result<Option<(Entry, Vec<u8>)>> {
    Ok(conn
        .prepare_cached(
            "SELECT path, 0, size, modified, etag, data FROM dav_files WHERE path = ?1 AND data IS NOT NULL",
        )?
        .query_row([path], |r| Ok((entry(r)?, r.get(5)?)))
        .optional()?)
}

/// Сколько занимают все файлы.
pub fn total_size(conn: &Connection) -> Result<i64> {
    Ok(
        conn.query_row("SELECT coalesce(sum(size), 0) FROM dav_files", [], |r| {
            r.get(0)
        })?,
    )
}

/// Метка версии файла: время и FNV-1a содержимого.
fn etag(data: &[u8], modified: i64) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("\"{modified:x}-{hash:x}\"")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Put {
    Created(Entry),
    Replaced(Entry),
    /// По этому пути — папка.
    IsDir,
    /// Одна из папок пути — файл.
    ParentIsFile,
    /// Не хватает места (MAX_TOTAL).
    Full,
}

/// Создаёт папки пути, которых нет; false — одна из них файл.
fn ensure_dirs(tx: &Transaction<'_>, dir: &str, modified: i64) -> Result<bool> {
    let mut path = String::new();
    for part in dir.split('/').filter(|p| !p.is_empty()) {
        let parent = path.clone();
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(part);
        match stat(tx, &path)? {
            Some(e) if !e.is_dir => return Ok(false),
            Some(_) => {}
            None => {
                tx.prepare_cached(
                    "INSERT INTO dav_files (path, parent, data, size, modified, etag) VALUES (?1, ?2, NULL, 0, ?3, ?4)",
                )?
                .execute(params![path, parent, modified, format!("\"d{modified:x}\"")])?;
            }
        }
    }
    Ok(true)
}

/// Отмечает изменение содержимого папки (её время и метку).
fn touch_dir(tx: &Transaction<'_>, dir: &str, modified: i64) -> Result<()> {
    if !dir.is_empty() {
        tx.prepare_cached(
            "UPDATE dav_files SET modified = ?2, etag = ?3 WHERE path = ?1 AND data IS NULL",
        )?
        .execute(params![dir, modified, format!("\"d{modified:x}\"")])?;
    }
    Ok(())
}

/// Записывает файл (папки пути создаются). origin — кто записал (см. миграцию 13).
pub fn put(
    conn: &mut Connection,
    path: &str,
    data: &[u8],
    modified: i64,
    origin: Option<&str>,
) -> Result<Put> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let outcome = put_in(&tx, path, data, modified, origin)?;
    tx.commit()?;
    Ok(outcome)
}

pub(super) fn put_in(
    tx: &Transaction<'_>,
    path: &str,
    data: &[u8],
    modified: i64,
    origin: Option<&str>,
) -> Result<Put> {
    if path.is_empty() {
        return Ok(Put::IsDir);
    }
    let existing = stat(tx, path)?;
    if existing.as_ref().is_some_and(|e| e.is_dir) {
        return Ok(Put::IsDir);
    }
    let parent = parent_of(path);
    if !ensure_dirs(tx, parent, modified)? {
        return Ok(Put::ParentIsFile);
    }
    let size = i64::try_from(data.len()).unwrap_or(i64::MAX);
    let others = total_size(tx)? - existing.as_ref().map_or(0, |e| e.size);
    if others.saturating_add(size) > MAX_TOTAL {
        return Ok(Put::Full);
    }
    let tag = etag(data, modified);
    tx.prepare_cached(
        "INSERT INTO dav_files (path, parent, data, size, modified, etag, origin) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (path) DO UPDATE SET data = excluded.data, size = excluded.size,
             modified = excluded.modified, etag = excluded.etag, origin = excluded.origin",
    )?
    .execute(params![path, parent, data, size, modified, tag, origin])?;
    touch_dir(tx, parent, modified)?;
    let entry = Entry {
        path: path.to_string(),
        is_dir: false,
        size,
        modified,
        etag: tag,
    };
    Ok(if existing.is_some() {
        Put::Replaced(entry)
    } else {
        Put::Created(entry)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mkcol {
    Created,
    /// Путь уже занят (папкой или файлом).
    Exists,
    ParentIsFile,
}

pub fn mkcol(conn: &mut Connection, path: &str, modified: i64) -> Result<Mkcol> {
    if stat(conn, path)?.is_some() {
        return Ok(Mkcol::Exists);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !ensure_dirs(&tx, path, modified)? {
        return Ok(Mkcol::ParentIsFile);
    }
    touch_dir(&tx, parent_of(path), modified)?;
    tx.commit()?;
    Ok(Mkcol::Created)
}

/// Условие «путь или что-то внутри него» для ?1.
const SUBTREE: &str = "(path = ?1 OR substr(path, 1, length(?1) + 1) = ?1 || '/')";

/// Удаляет файл или папку со всем содержимым; false — нечего удалять.
pub fn delete(conn: &mut Connection, path: &str, modified: i64) -> Result<bool> {
    if path.is_empty() {
        return Ok(false);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let removed = tx.execute(&format!("DELETE FROM dav_files WHERE {SUBTREE}"), [path])?;
    if removed > 0 {
        touch_dir(&tx, parent_of(path), modified)?;
    }
    tx.commit()?;
    Ok(removed > 0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    Created,
    Replaced,
    NotFound,
    /// Цель есть, а замена запрещена (Overwrite: F).
    Exists,
    /// Перенос в себя или в свою же папку.
    Invalid,
    ParentIsFile,
    Full,
}

/// Переносит (keep = false) или копирует файл или папку.
pub fn transfer(
    conn: &mut Connection,
    from: &str,
    to: &str,
    overwrite: bool,
    keep: bool,
    modified: i64,
) -> Result<Transfer> {
    if from.is_empty() || to.is_empty() || from == to || to.starts_with(&format!("{from}/")) {
        return Ok(Transfer::Invalid);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if stat(&tx, from)?.is_none() {
        return Ok(Transfer::NotFound);
    }
    let existed = stat(&tx, to)?.is_some();
    if existed {
        if !overwrite {
            return Ok(Transfer::Exists);
        }
        tx.execute(&format!("DELETE FROM dav_files WHERE {SUBTREE}"), [to])?;
    }
    if !ensure_dirs(&tx, parent_of(to), modified)? {
        return Ok(Transfer::ParentIsFile);
    }
    // Новый путь: «to» и остаток старого пути после «from».
    let moved = "?2 || substr(path, length(?1) + 1)";
    let moved_parent = "CASE WHEN path = ?1 THEN ?3 ELSE ?2 || substr(parent, length(?1) + 1) END";
    if keep {
        let copied: i64 = tx.query_row(
            &format!("SELECT coalesce(sum(size), 0) FROM dav_files WHERE {SUBTREE}"),
            [from],
            |r| r.get(0),
        )?;
        if total_size(&tx)?.saturating_add(copied) > MAX_TOTAL {
            return Ok(Transfer::Full);
        }
        tx.execute(
            &format!(
                "INSERT INTO dav_files (path, parent, data, size, modified, etag)
                 SELECT {moved}, {moved_parent}, data, size, ?4, etag FROM dav_files WHERE {SUBTREE}"
            ),
            params![from, to, parent_of(to), modified],
        )?;
    } else {
        // Книга файла позиции — по имени: у перенесённого файла её найдут заново.
        tx.execute(
            &format!(
                "UPDATE dav_files SET path = {moved}, parent = {moved_parent}, book_id = NULL, format = NULL
                 WHERE {SUBTREE}"
            ),
            params![from, to, parent_of(to)],
        )?;
        touch_dir(&tx, parent_of(from), modified)?;
    }
    touch_dir(&tx, parent_of(to), modified)?;
    tx.commit()?;
    Ok(if existed {
        Transfer::Replaced
    } else {
        Transfer::Created
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::library::register_functions(&conn).unwrap();
        crate::library::schema::migrate(&mut conn).unwrap();
        conn
    }

    fn names(conn: &Connection, dir: &str) -> Vec<String> {
        list(conn, dir)
            .unwrap()
            .into_iter()
            .map(|e| e.path)
            .collect()
    }

    #[test]
    fn normalizes_paths() {
        assert_eq!(
            normalize("/Apps//Books/.Moon+/").as_deref(),
            Some("Apps/Books/.Moon+")
        );
        assert_eq!(normalize("").as_deref(), Some(""));
        assert_eq!(normalize("/a/../b"), None);
        assert_eq!(normalize("/a/./b"), None);
        assert_eq!(normalize("/a\u{0}b"), None);
        assert_eq!(parent_of("a/b/c.po"), "a/b");
        assert_eq!(parent_of("c.po"), "");
    }

    #[test]
    fn stores_files_and_folders() {
        let mut conn = db();
        let created = put(
            &mut conn,
            "Apps/Books/Книга: часть 1?.po",
            b"1*0@0#0:0.0%",
            1000,
            Some("moon"),
        )
        .unwrap();
        assert!(matches!(created, Put::Created(ref e) if e.size == 12 && e.modified == 1000));
        assert_eq!(names(&conn, ""), ["Apps"]);
        assert_eq!(names(&conn, "Apps"), ["Apps/Books"]);
        assert!(stat(&conn, "Apps/Books").unwrap().unwrap().is_dir);
        let (e, data) = read(&conn, "Apps/Books/Книга: часть 1?.po")
            .unwrap()
            .unwrap();
        assert_eq!(data, b"1*0@0#0:0.0%");
        let replaced = put(&mut conn, "Apps/Books/Книга: часть 1?.po", b"2", 2000, None).unwrap();
        assert!(matches!(replaced, Put::Replaced(ref n) if n.etag != e.etag));
        assert_eq!(stat(&conn, "Apps/Books").unwrap().unwrap().modified, 2000);
        assert_eq!(put(&mut conn, "Apps", b"x", 1, None).unwrap(), Put::IsDir);
        assert_eq!(
            put(&mut conn, "Apps/Books/Книга: часть 1?.po/x", b"x", 1, None).unwrap(),
            Put::ParentIsFile
        );
        assert_eq!(mkcol(&mut conn, "Apps/Books", 1).unwrap(), Mkcol::Exists);
        assert_eq!(
            mkcol(&mut conn, "Apps/Other/Deep", 1).unwrap(),
            Mkcol::Created
        );
        assert_eq!(names(&conn, "Apps"), ["Apps/Books", "Apps/Other"]);
        assert!(read(&conn, "Apps/Other").unwrap().is_none());
    }

    #[test]
    fn moves_copies_and_deletes_trees() {
        let mut conn = db();
        put(&mut conn, "a/b/x.po", b"x", 1, None).unwrap();
        put(&mut conn, "a/b/c/y.an", b"yy", 1, None).unwrap();
        put(&mut conn, "ab.po", b"z", 1, None).unwrap();
        assert_eq!(
            transfer(&mut conn, "a/b", "a/b/c", true, false, 2).unwrap(),
            Transfer::Invalid
        );
        assert_eq!(
            transfer(&mut conn, "a/b", "d/e", true, true, 2).unwrap(),
            Transfer::Created
        );
        assert_eq!(read(&conn, "d/e/c/y.an").unwrap().unwrap().1, b"yy");
        assert_eq!(read(&conn, "a/b/c/y.an").unwrap().unwrap().1, b"yy");
        assert_eq!(
            transfer(&mut conn, "a/b", "d/e", false, false, 3).unwrap(),
            Transfer::Exists
        );
        assert_eq!(
            transfer(&mut conn, "a/b", "d/e", true, false, 3).unwrap(),
            Transfer::Replaced
        );
        assert!(stat(&conn, "a/b").unwrap().is_none());
        assert_eq!(names(&conn, "d/e"), ["d/e/c", "d/e/x.po"]);
        assert_eq!(names(&conn, "d/e/c"), ["d/e/c/y.an"]);
        assert_eq!(
            transfer(&mut conn, "nothing", "x", true, false, 3).unwrap(),
            Transfer::NotFound
        );
        // «a» не задевает «ab.po».
        assert!(delete(&mut conn, "a", 4).unwrap());
        assert!(stat(&conn, "ab.po").unwrap().is_some());
        assert!(!delete(&mut conn, "a", 4).unwrap());
        assert_eq!(total_size(&conn).unwrap(), 4);
    }

    #[test]
    fn refuses_files_over_the_total_limit() {
        let mut conn = db();
        let big = vec![0u8; usize::try_from(MAX_TOTAL).unwrap() - 10];
        assert!(matches!(
            put(&mut conn, "big", &big, 1, None).unwrap(),
            Put::Created(_)
        ));
        assert_eq!(
            put(&mut conn, "more", &[0; 20], 1, None).unwrap(),
            Put::Full
        );
        assert!(matches!(
            put(&mut conn, "more", &[0; 5], 1, None).unwrap(),
            Put::Created(_)
        ));
        // Замена файла считает место без старого содержимого.
        assert!(matches!(
            put(&mut conn, "big", &big, 2, None).unwrap(),
            Put::Replaced(_)
        ));
    }
}

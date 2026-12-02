//! Индекс словарей — своя база SQLite в кэше программы (`dictionaries.db`): слово → словарь
//! и место статьи. Пересоздаётся из папки словарей в любой момент, поэтому без миграций:
//! другая версия — индекс строится заново.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::error::{Error, Result};

use super::{Found, IndexProgress, Kind, dictzip, dsl, morph, stardict};

/// Версия схемы и ключей (`morph::fold`).
const VERSION: i64 = 1;
/// Слова пишутся пачками, отсортированными по ключу: так вставка в индекс идёт по порядку.
const BATCH: usize = 200_000;
/// Строк на один поиск не больше (у служебных слов бывают десятки статей в каждом словаре).
const MAX_ROWS: usize = 500;
/// Похожих слов, когда ничего не нашлось.
const SUGGESTIONS: usize = 8;
/// Короче — похожие слова не ищутся.
const MIN_PREFIX: usize = 3;
/// Индекс открывают по одному: смена журнала на WAL у новой базы при втором соединении
/// отвечает «database is locked», не дожидаясь busy_timeout.
static OPEN: Mutex<()> = Mutex::new(());

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS dicts(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    lang_from TEXT,
    lang_to TEXT,
    entries INTEGER NOT NULL DEFAULT 0,
    stamp TEXT NOT NULL,
    data TEXT NOT NULL DEFAULT '',
    format TEXT NOT NULL DEFAULT '',
    error TEXT,
    done INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS words(
    key TEXT NOT NULL,
    dict INTEGER NOT NULL,
    pos INTEGER NOT NULL,
    len INTEGER NOT NULL,
    word TEXT,
    PRIMARY KEY (key, dict, pos)
) WITHOUT ROWID;
";

pub struct Store {
    db: PathBuf,
    /// Распакованные копии сжатых словарей без таблицы кусков.
    files: PathBuf,
}

#[derive(Debug, Clone)]
pub struct DictRow {
    pub id: i64,
    pub path: String,
    pub kind: Kind,
    pub name: String,
    pub lang_from: Option<String>,
    pub lang_to: Option<String>,
    pub entries: u64,
    pub data: String,
    pub format: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WordRow {
    pub key: String,
    pub dict: i64,
    pub pos: u64,
    pub len: u64,
    /// Заголовок статьи, если он не совпадает с ключом.
    pub word: Option<String>,
}

impl Store {
    pub fn new(cache_root: &Path) -> Self {
        Self {
            db: cache_root.join("dictionaries.db"),
            files: cache_root.join("dictionaries"),
        }
    }

    pub fn open(&self) -> Result<Connection> {
        let _guard = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(dir) = self.db.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut conn = Connection::open(&self.db)?;
        conn.busy_timeout(Duration::from_secs(10))?;
        let _: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "cache_size", -16 * 1024)?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != VERSION {
            tx.execute_batch("DROP TABLE IF EXISTS words; DROP TABLE IF EXISTS dicts; DROP TABLE IF EXISTS meta;")?;
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "user_version", VERSION)?;
            let _ = fs::remove_dir_all(&self.files);
        }
        tx.commit()?;
        Ok(conn)
    }

    /// Запоминает папку словарей; другая папка — индекс очищается (true).
    pub fn set_folder(&self, conn: &mut Connection, folder: Option<&Path>) -> Result<bool> {
        let value = folder
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let current: Option<String> = conn
            .query_row("SELECT value FROM meta WHERE key = 'folder'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if current.as_deref() == Some(value.as_str()) {
            return Ok(false);
        }
        let tx = conn.transaction()?;
        tx.execute_batch("DELETE FROM words; DELETE FROM dicts;")?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES ('folder', ?1)",
            [&value],
        )?;
        tx.commit()?;
        let _ = fs::remove_dir_all(&self.files);
        Ok(true)
    }

    pub fn remove(&self, conn: &mut Connection, id: i64) -> Result<()> {
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM words WHERE dict = ?1", [id])?;
        tx.execute("DELETE FROM dicts WHERE id = ?1", [id])?;
        tx.commit()?;
        let _ = fs::remove_file(self.files.join(format!("{id}.data")));
        Ok(())
    }

    /// Индексирует словарь. Ошибка словаря (испорченный файл) записывается в его строку,
    /// наружу уходят только отмена и ошибки базы.
    pub fn index(
        &self,
        conn: &mut Connection,
        found: &Found,
        cancel: &AtomicBool,
        progress: &mut IndexProgress,
    ) -> Result<()> {
        conn.execute(
            "INSERT INTO dicts(path, kind, name, stamp) VALUES (?1, ?2, ?3, ?4)",
            params![
                found.path,
                found.kind.name(),
                super::display_name(&found.path),
                found.stamp
            ],
        )?;
        let id = conn.last_insert_rowid();
        let tx = conn.transaction()?;
        match self.fill(&tx, id, found, cancel, progress) {
            Ok(()) => {
                tx.commit()?;
                Ok(())
            }
            Err(e @ (Error::Cancelled | Error::Db(_))) => {
                drop(tx);
                self.remove(conn, id)?;
                Err(e)
            }
            Err(e) => {
                drop(tx);
                let _ = fs::remove_file(self.files.join(format!("{id}.data")));
                conn.execute(
                    "UPDATE dicts SET error = ?2, done = 1 WHERE id = ?1",
                    params![id, e.to_string()],
                )?;
                Ok(())
            }
        }
    }

    fn fill(
        &self,
        tx: &Transaction,
        id: i64,
        found: &Found,
        cancel: &AtomicBool,
        progress: &mut IndexProgress,
    ) -> Result<()> {
        // Статьи читаются из несжатого файла или dictzip, а gzip без таблицы кусков распаковывается.
        let source = match found.kind {
            Kind::StarDict => stardict::data_file(&found.main)
                .ok_or_else(|| Error::InvalidInput("no .dict file".into()))?,
            Kind::Dsl => found.main.clone(),
        };
        let data = if dictzip::is_gzip(&source)? && !dictzip::has_chunks(&source)? {
            let target = self.files.join(format!("{id}.data"));
            dictzip::unpack(&source, &target)?;
            target
        } else {
            source
        };
        let mut writer = Writer {
            tx,
            id,
            batch: Vec::new(),
        };
        let info = {
            let mut add = |word: &str, headword: Option<&str>, pos: u64, len: u64| {
                writer.add(word, headword, pos, len)
            };
            match found.kind {
                Kind::StarDict => stardict::index(&found.main, &mut add, progress, cancel)?,
                Kind::Dsl => dsl::index(&data, &mut add, progress, cancel)?,
            }
        };
        writer.flush()?;
        let name = if info.name.trim().is_empty() {
            super::display_name(&found.path)
        } else {
            info.name.trim().to_string()
        };
        tx.execute(
            "UPDATE dicts SET name = ?2, lang_from = ?3, lang_to = ?4, entries = ?5, data = ?6,
                 format = ?7, error = NULL, done = 1
             WHERE id = ?1",
            params![
                id,
                name,
                info.lang_from,
                info.lang_to,
                info.entries as i64,
                data.to_string_lossy(),
                info.format
            ],
        )?;
        Ok(())
    }

    /// Сжимает журнал после индексации.
    pub fn checkpoint(&self, conn: &Connection) {
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
}

struct Writer<'a> {
    tx: &'a Transaction<'a>,
    id: i64,
    batch: Vec<(String, u64, u64, Option<String>)>,
}

impl Writer<'_> {
    fn add(&mut self, word: &str, headword: Option<&str>, pos: u64, len: u64) -> Result<()> {
        let key = morph::fold(word);
        if key.is_empty() || len == 0 {
            return Ok(());
        }
        let shown = headword.unwrap_or(word).trim();
        let shown = (shown != key).then(|| shown.to_string());
        self.batch.push((key, pos, len, shown));
        if self.batch.len() >= BATCH {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        self.batch
            .sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut stmt = self.tx.prepare_cached(
            "INSERT OR IGNORE INTO words(key, dict, pos, len, word) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for (key, pos, len, word) in self.batch.drain(..) {
            stmt.execute(params![key, self.id, pos as i64, len as i64, word])?;
        }
        Ok(())
    }
}

/// Пути словарей в индексе: id и отметка файлов (у недостроенного — пустая).
pub fn stamps(conn: &Connection) -> Result<HashMap<String, (i64, String)>> {
    let mut stmt =
        conn.prepare("SELECT path, id, CASE WHEN done THEN stamp ELSE '' END FROM dicts")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn dicts(conn: &Connection) -> Result<Vec<DictRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, path, kind, name, lang_from, lang_to, entries, data, format, error
         FROM dicts WHERE done = 1",
    )?;
    let rows = stmt.query_map([], |r| {
        let kind: String = r.get(2)?;
        Ok(DictRow {
            id: r.get(0)?,
            path: r.get(1)?,
            kind: Kind::from_name(&kind).unwrap_or(Kind::StarDict),
            name: r.get(3)?,
            lang_from: r.get(4)?,
            lang_to: r.get(5)?,
            entries: r.get::<_, i64>(6)?.max(0) as u64,
            data: r.get(7)?,
            format: r.get(8)?,
            error: r.get(9)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Строки слов с этими ключами.
pub fn find(conn: &Connection, keys: &[String]) -> Result<Vec<WordRow>> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let marks = vec!["?"; keys.len()].join(",");
    let sql = format!(
        "SELECT key, dict, pos, len, word FROM words WHERE key IN ({marks}) LIMIT {MAX_ROWS}"
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(keys), |r| {
        Ok(WordRow {
            key: r.get(0)?,
            dict: r.get(1)?,
            pos: r.get::<_, i64>(2)?.max(0) as u64,
            len: r.get::<_, i64>(3)?.max(0) as u64,
            word: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Похожие слова: с самым длинным общим началом (не короче трёх знаков).
pub fn suggest(conn: &Connection, key: &str, dicts: &[i64]) -> Result<Vec<String>> {
    if dicts.is_empty() {
        return Ok(Vec::new());
    }
    let ids = dicts
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT key, word FROM words WHERE key >= ?1 AND key < ?2 AND dict IN ({ids}) LIMIT 200"
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let ends: Vec<usize> = key
        .char_indices()
        .map(|(i, _)| i)
        .skip(1)
        .chain([key.len()])
        .collect();
    for &end in ends.iter().rev() {
        let prefix = &key[..end];
        if prefix.chars().count() < MIN_PREFIX {
            break;
        }
        let upper = format!("{prefix}\u{10FFFF}");
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut rows = stmt.query(params![prefix, upper])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let word: Option<String> = row.get(1)?;
            if seen.insert(key.clone()) {
                // Заголовок, если он отличается от ключа только регистром (у синонима — чужой).
                out.push(match word {
                    Some(word) if morph::fold(&word) == key => word,
                    _ => key,
                });
                if out.len() >= SUGGESTIONS {
                    break;
                }
            }
        }
        if !out.is_empty() {
            return Ok(out);
        }
    }
    Ok(Vec::new())
}

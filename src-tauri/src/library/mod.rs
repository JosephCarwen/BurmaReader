//! Библиотека: папка с книгами и база burmareader.db в ней.

pub mod derived;
pub mod edit;
pub mod paths;
pub mod queries;
pub mod reading;
pub mod schema;
pub mod search;
pub mod sort;
pub mod write;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use rusqlite::functions::FunctionFlags;

use crate::error::{Error, Result};

pub const DB_FILE: &str = "burmareader.db";
/// База Calibre: такую папку не трогаем.
const CALIBRE_DB: &str = "metadata.db";

pub struct Library {
    root: PathBuf,
    db_path: PathBuf,
    id: String,
    thumbs: PathBuf,
    /// Соединение для чтения из команд интерфейса. Запись идёт через отдельные соединения (WAL).
    reader: Mutex<Connection>,
}

impl Library {
    /// Открывает библиотеку, при необходимости создавая папку и базу.
    pub fn open(root: &Path, cache_root: &Path) -> Result<Self> {
        let db_path = root.join(DB_FILE);
        if !db_path.exists() && root.join(CALIBRE_DB).exists() {
            return Err(Error::CalibreLibrary);
        }
        std::fs::create_dir_all(root)?;
        let mut conn = connect(&db_path)?;
        schema::migrate(&mut conn)?;
        let id = schema::library_id(&conn)?;
        let thumbs = cache_root.join("thumbs").join(&id);
        std::fs::create_dir_all(&thumbs)?;
        Ok(Self {
            root: root.to_path_buf(),
            db_path,
            id,
            thumbs,
            reader: Mutex::new(conn),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Новое соединение (для записи из фонового потока).
    pub fn connect(&self) -> Result<Connection> {
        connect(&self.db_path)
    }

    /// Выполняет чтение на общем соединении.
    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let conn = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        f(&conn)
    }

    /// Файл миниатюры обложки в кэше.
    pub fn thumb_path(&self, book_id: i64) -> PathBuf {
        self.thumbs.join(format!("{book_id}.webp"))
    }

    /// Абсолютный путь папки книги по относительному пути из базы.
    pub fn book_dir(&self, relative: &str) -> PathBuf {
        relative
            .split('/')
            .fold(self.root.clone(), |p, part| p.join(part))
    }
}

/// SQL-функции BurmaReader. Регистрируются на каждом соединении (нужны миграциям).
pub fn register_functions(conn: &Connection) -> Result<()> {
    // burma_fold(text): нижний регистр и «ё» → «е», как sort::fold.
    conn.create_scalar_function(
        "burma_fold",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(ctx.get::<Option<String>>(0)?.map(|s| sort::fold(&s))),
    )?;
    Ok(())
}

fn connect(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    register_functions(&conn)?;
    conn.busy_timeout(Duration::from_secs(10))?;
    let _: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.set_prepared_statement_cache_capacity(64);
    Ok(conn)
}

/// Текущее время, секунды Unix.
/// Текущее время в миллисекундах Unix (версии обложек).
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

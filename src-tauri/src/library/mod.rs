//! Библиотека: папка с книгами и база burmareader.db в ней.

pub mod catalog;
pub mod check;
pub mod convert;
pub mod custom;
pub mod dav;
pub mod derived;
pub mod edit;
pub mod export;
pub mod files;
pub mod merge;
pub mod moon;
pub mod moon_sync;
pub mod opf;
pub mod paths;
pub mod queries;
pub mod reading;
pub mod replace;
pub mod schema;
pub mod search;
pub mod searches;
pub mod shelves;
pub mod sort;
pub mod watch;
pub mod write;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension};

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
    /// Текущая виртуальная библиотека: её поиск ограничивает списки и счётчики.
    restriction: Mutex<Option<searches::NamedSearch>>,
    /// Шаблон папок книг (хранится в базе библиотеки).
    template: Mutex<paths::FolderTemplate>,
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
        let restriction = searches::current_virtual(&conn)?;
        let template = load_template(&conn)?;
        Ok(Self {
            root: root.to_path_buf(),
            db_path,
            id,
            thumbs,
            reader: Mutex::new(conn),
            restriction: Mutex::new(restriction),
            template: Mutex::new(template),
        })
    }

    /// Шаблон папок книг.
    pub fn folder_template(&self) -> paths::FolderTemplate {
        self.template
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Запоминает шаблон папок (книги переносит вызывающий: edit::relocate_books).
    pub fn set_folder_template(
        &self,
        conn: &Connection,
        template: paths::FolderTemplate,
    ) -> Result<()> {
        conn.execute(
            "INSERT INTO meta (key, value) VALUES ('folder_template', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [template.as_str()],
        )?;
        *self.template.lock().unwrap_or_else(PoisonError::into_inner) = template;
        Ok(())
    }

    /// Текущая виртуальная библиотека.
    pub fn virtual_library(&self) -> Option<searches::NamedSearch> {
        self.restriction
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Строка поиска в пределах текущей виртуальной библиотеки.
    pub fn scoped(&self, query: &str) -> String {
        match self.virtual_library() {
            None => query.to_string(),
            Some(vl) if query.trim().is_empty() => format!("({})", vl.query),
            Some(vl) => format!("({}) ({query})", vl.query),
        }
    }

    /// Выбирает виртуальную библиотеку (None — все книги) и запоминает выбор.
    pub fn set_virtual_library(&self, conn: &Connection, name: Option<&str>) -> Result<()> {
        let vl = match name {
            Some(name) => Some(
                searches::get(conn, searches::SearchKind::Virtual, name)?.ok_or(Error::NotFound)?,
            ),
            None => None,
        };
        searches::set_current_virtual(conn, vl.as_ref().map(|v| v.name.as_str()))?;
        *self
            .restriction
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = vl;
        Ok(())
    }

    /// Перечитывает текущую виртуальную библиотеку (после её изменения или удаления).
    pub fn reload_virtual_library(&self, conn: &Connection) -> Result<()> {
        let vl = searches::current_virtual(conn)?;
        *self
            .restriction
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = vl;
        Ok(())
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

    /// Переносит журнал WAL в базу, не мешая читателям и писателям (PASSIVE). Сами соединения
    /// контрольных точек не делают (wal_autocheckpoint = 0): их делает фоновый поток (crate::backup)
    /// в паузах. Возвращает, сколько страниц ещё в журнале и сколько перенесено.
    pub fn checkpoint(conn: &Connection) -> Result<(i64, i64)> {
        Ok(conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| {
            Ok((r.get(1)?, r.get(2)?))
        })?)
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

/// Шаблон папок из базы (испорченный или не заданный — по умолчанию).
fn load_template(conn: &Connection) -> Result<paths::FolderTemplate> {
    let value: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'folder_template'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(value
        .and_then(|v| paths::FolderTemplate::parse(&v).ok())
        .unwrap_or_default())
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

/// Кэш страниц соединения (по умолчанию у SQLite 2 МБ): на библиотеке в 10 000 книг со своими
/// столбцами страница списка с подсчётом трогает больше — запросы начинают читать файл заново.
const CACHE_KIB: i64 = -16 * 1024;

fn connect(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    register_functions(&conn)?;
    conn.busy_timeout(Duration::from_secs(10))?;
    let _: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.pragma_update(None, "cache_size", CACHE_KIB)?;
    // Контрольные точки WAL — только в фоне (Library::checkpoint из crate::backup). Обычно их
    // делает соединение, чья запись перевалила за 1000 страниц: на HDD массовая правка 10 000
    // книг шла 45 с вместо 4, а после неё первая же запись из интерфейса ждала бы 10 с.
    conn.pragma_update(None, "wal_autocheckpoint", 0)?;
    // После контрольной точки журнал обрезается до 32 МБ, а не держит размер самой большой правки.
    conn.pragma_update(None, "journal_size_limit", 32 * 1024 * 1024)?;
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

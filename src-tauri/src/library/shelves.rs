//! Статус чтения («Хочу», «Читаю», «Прочитано») и полки — подборки книг, которые заводит читатель.
//!
//! Статус — число в books (read_status; когда поставлен — read_status_at). Полки — таблицы shelves
//! и book_shelves; имя полки уникально без учёта регистра и «ё» (sort = fold(name)). Полки, в отличие
//! от тегов, без книг не удаляются: их заводит и удаляет сам читатель.

use rusqlite::types::{FromSql, FromSqlResult, ValueRef};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use super::sort::fold;
use crate::error::{Error, Result};
use crate::text;

/// Статус чтения книги. Порядок — от «нет статуса» до «прочитано» (так и сортируется).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum ReadStatus {
    #[default]
    None,
    Want,
    Reading,
    Read,
}

impl ReadStatus {
    /// Число в базе (books.read_status).
    pub const fn code(self) -> i64 {
        match self {
            Self::None => 0,
            Self::Want => 1,
            Self::Reading => 2,
            Self::Read => 3,
        }
    }

    pub const fn from_code(code: i64) -> Self {
        match code {
            1 => Self::Want,
            2 => Self::Reading,
            3 => Self::Read,
            _ => Self::None,
        }
    }

    /// Имя для поиска (`status:read`), дерева фильтров и metadata.opf.
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Want => "want",
            Self::Reading => "reading",
            Self::Read => "read",
        }
    }
}

impl FromSql for ReadStatus {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value.as_i64().map(Self::from_code)
    }
}

/// Условие поиска по статусу.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusFilter {
    Is(ReadStatus),
    /// Любой статус, кроме «нет».
    Any,
}

/// `status:` — английские имена, русские слова по началу (`читаю`, `прочитано`, `хочу`),
/// `true`/`false` — есть статус или нет.
pub fn parse_status(value: &str) -> Option<StatusFilter> {
    let v = fold(value);
    let status = match v.as_str() {
        "none" | "no" | "false" | "нет" | "без" | "пусто" => ReadStatus::None,
        "true" | "yes" | "any" | "да" | "есть" => return Some(StatusFilter::Any),
        "want" | "to-read" | "planned" => ReadStatus::Want,
        "reading" | "current" => ReadStatus::Reading,
        "read" | "finished" | "done" => ReadStatus::Read,
        _ if v.starts_with("прочит") || v.starts_with("прочт") => ReadStatus::Read,
        _ if v.starts_with("чита") => ReadStatus::Reading,
        _ if v.starts_with("хоч") => ReadStatus::Want,
        _ => return None,
    };
    Some(StatusFilter::Is(status))
}

/// Когда поставлен статус: время для любого статуса, кроме «нет».
pub fn status_time(status: ReadStatus, now: i64) -> Option<i64> {
    (status != ReadStatus::None).then_some(now)
}

/// Статус книги.
pub fn status(conn: &Connection, book_id: i64) -> Result<ReadStatus> {
    conn.prepare_cached("SELECT read_status FROM books WHERE id = ?1")?
        .query_row([book_id], |r| r.get(0))
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Error::NotFound,
            e => e.into(),
        })
}

/// Ставит статус книге (дата — `at`); возвращает, изменился ли он. Ключи сортировки и поиска от
/// статуса не зависят: отмечается только metadata.opf.
pub fn set_status(conn: &Connection, book_id: i64, status: ReadStatus, at: i64) -> Result<bool> {
    let changed = conn
        .prepare_cached(
            "UPDATE books SET read_status = ?1, read_status_at = ?2 WHERE id = ?3 AND read_status <> ?1",
        )?
        .execute(params![status.code(), status_time(status, at), book_id])?;
    if changed > 0 {
        super::opf::mark(conn, book_id)?;
    }
    Ok(changed > 0)
}

/// Статусы и полки нескольких книг: сколько из них с каждым статусом и на каждой полке (меню
/// книги в списке отмечает то, что есть у всех выделенных).
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Marks {
    pub statuses: Vec<(ReadStatus, i64)>,
    pub shelves: Vec<(String, i64)>,
    /// Сколько книг можно преобразовать в каждый формат (library::convert).
    pub convert: Vec<(&'static str, i64)>,
}

pub fn marks(conn: &Connection, ids: &[i64]) -> Result<Marks> {
    if ids.is_empty() {
        return Ok(Marks::default());
    }
    // Числа: в запрос вставляются как есть.
    let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let statuses = conn
        .prepare(&format!(
            "SELECT read_status, count(*) FROM books WHERE id IN ({list}) GROUP BY read_status ORDER BY read_status"
        ))?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let shelves = conn
        .prepare(&format!(
            "SELECT sh.name, count(*) FROM book_shelves bs JOIN shelves sh ON sh.id = bs.shelf_id
             WHERE bs.book_id IN ({list}) GROUP BY sh.id ORDER BY sh.sort"
        ))?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let convert = super::convert::convertible(conn, &list)?;
    Ok(Marks {
        statuses,
        shelves,
        convert,
    })
}

/// Полки книги по алфавиту.
pub const BOOK_SHELVES: &str =
    "SELECT sh.name FROM book_shelves bs JOIN shelves sh ON sh.id = bs.shelf_id
     WHERE bs.book_id = ?1 ORDER BY sh.sort";

/// id полки с таким именем (без учёта регистра и «ё»); нет такой — заводит.
pub fn shelf_id(conn: &Connection, name: &str) -> Result<i64> {
    Ok(conn
        .prepare_cached(
            "INSERT INTO shelves (name, sort) VALUES (?1, ?2)
             ON CONFLICT(sort) DO UPDATE SET sort = excluded.sort RETURNING id",
        )?
        .query_row(params![name, fold(name)], |r| r.get(0))?)
}

/// Новая полка (такая уже есть — она и остаётся); возвращает имя, как оно записано.
pub fn create(conn: &Connection, name: &str) -> Result<String> {
    let name = text::clean(name);
    if name.is_empty() {
        return Err(Error::InvalidInput("name".into()));
    }
    let id = shelf_id(conn, &name)?;
    Ok(conn.query_row("SELECT name FROM shelves WHERE id = ?1", [id], |r| r.get(0))?)
}

/// Полки книги — ровно эти (новые заводятся). Время, когда книга легла на полку, у прежних полок
/// не меняется.
pub fn set_book_shelves(conn: &Connection, book_id: i64, names: &[String], now: i64) -> Result<()> {
    let ids = names
        .iter()
        .map(|name| shelf_id(conn, name))
        .collect::<Result<Vec<i64>>>()?;
    if ids.is_empty() {
        conn.prepare_cached("DELETE FROM book_shelves WHERE book_id = ?1")?
            .execute([book_id])?;
        return Ok(());
    }
    // Числа из базы: в запрос вставляются как есть.
    let keep = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    conn.execute(
        &format!("DELETE FROM book_shelves WHERE book_id = ?1 AND shelf_id NOT IN ({keep})"),
        [book_id],
    )?;
    let mut insert = conn.prepare_cached(
        "INSERT OR IGNORE INTO book_shelves (book_id, shelf_id, added_at) VALUES (?1, ?2, ?3)",
    )?;
    for id in ids {
        insert.execute(params![book_id, id, now])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_names_and_codes() {
        for status in [
            ReadStatus::None,
            ReadStatus::Want,
            ReadStatus::Reading,
            ReadStatus::Read,
        ] {
            assert_eq!(ReadStatus::from_code(status.code()), status);
        }
        assert!(ReadStatus::Read > ReadStatus::Reading);
        assert!(ReadStatus::Want > ReadStatus::None);
    }

    #[test]
    fn parses_status_words() {
        let is = |s| Some(StatusFilter::Is(s));
        assert_eq!(parse_status("read"), is(ReadStatus::Read));
        assert_eq!(parse_status("Reading"), is(ReadStatus::Reading));
        assert_eq!(parse_status("прочитано"), is(ReadStatus::Read));
        assert_eq!(parse_status("Прочтена"), is(ReadStatus::Read));
        assert_eq!(parse_status("читаю"), is(ReadStatus::Reading));
        assert_eq!(parse_status("хочу"), is(ReadStatus::Want));
        assert_eq!(parse_status("нет"), is(ReadStatus::None));
        assert_eq!(parse_status("true"), Some(StatusFilter::Any));
        assert_eq!(parse_status("скоро"), None);
    }
}

//! Сохранённые поиски и виртуальные библиотеки: именованные строки поиска.
//!
//! Сохранённый поиск подставляется в запрос как `search:имя`. Виртуальная библиотека
//! ограничивает весь список, дерево фильтров и счётчики (Library::scoped).

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::sort::fold;
use crate::error::{Error, Result};
use crate::text;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchKind {
    Saved,
    Virtual,
}

impl SearchKind {
    fn table(self) -> &'static str {
        match self {
            Self::Saved => "saved_searches",
            Self::Virtual => "virtual_libraries",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NamedSearch {
    pub name: String,
    pub query: String,
}

pub fn list(conn: &Connection, kind: SearchKind) -> Result<Vec<NamedSearch>> {
    let sql = format!("SELECT name, query FROM {} ORDER BY key", kind.table());
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map([], |r| {
        Ok(NamedSearch {
            name: r.get(0)?,
            query: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Строка поиска по имени (без учёта регистра и «ё»).
pub fn get(conn: &Connection, kind: SearchKind, name: &str) -> Result<Option<NamedSearch>> {
    let sql = format!("SELECT name, query FROM {} WHERE key = ?1", kind.table());
    Ok(conn
        .prepare_cached(&sql)?
        .query_row([fold(name)], |r| {
            Ok(NamedSearch {
                name: r.get(0)?,
                query: r.get(1)?,
            })
        })
        .optional()?)
}

/// Сохраняет поиск; `previous` — прежнее имя, если поиск переименовали. Возвращает имя.
pub fn save(
    conn: &mut Connection,
    kind: SearchKind,
    name: &str,
    query: &str,
    previous: Option<&str>,
) -> Result<String> {
    let name = text::clean(name);
    if name.is_empty() {
        return Err(Error::InvalidInput("name".into()));
    }
    let query = query.trim();
    if query.is_empty() {
        return Err(Error::InvalidInput("query".into()));
    }
    let table = kind.table();
    let tx = conn.transaction()?;
    if let Some(previous) = previous.filter(|p| fold(p) != fold(&name)) {
        tx.execute(
            &format!("DELETE FROM {table} WHERE key = ?1"),
            [fold(previous)],
        )?;
    }
    tx.execute(
        &format!(
            "INSERT INTO {table} (key, name, query) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET name = excluded.name, query = excluded.query"
        ),
        params![fold(&name), name, query],
    )?;
    tx.commit()?;
    Ok(name)
}

pub fn remove(conn: &Connection, kind: SearchKind, name: &str) -> Result<bool> {
    let sql = format!("DELETE FROM {} WHERE key = ?1", kind.table());
    Ok(conn.execute(&sql, [fold(name)])? > 0)
}

/// Имя текущей виртуальной библиотеки (запоминается в базе: у каждой библиотеки своя).
pub fn current_virtual(conn: &Connection) -> Result<Option<NamedSearch>> {
    let name: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'virtual_library'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    match name {
        Some(name) => get(conn, SearchKind::Virtual, &name),
        None => Ok(None),
    }
}

pub fn set_current_virtual(conn: &Connection, name: Option<&str>) -> Result<()> {
    match name {
        Some(name) => {
            conn.execute(
                "INSERT INTO meta (key, value) VALUES ('virtual_library', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [name],
            )?;
        }
        None => {
            conn.execute("DELETE FROM meta WHERE key = 'virtual_library'", [])?;
        }
    }
    Ok(())
}

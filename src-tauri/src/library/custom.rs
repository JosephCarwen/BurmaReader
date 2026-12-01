//! Свои столбцы, как в Calibre: тип, значения книг, поиск `#имя:`, сортировка, дерево фильтров.
//!
//! У каждой книги в каждом столбце есть строка custom_values (value NULL — пусто) с ключом
//! сортировки: список сортируется по индексу (column_id, sort, book_id) keyset-курсором. Ключ
//! пустого значения — EMPTY_SORT, он больше любых чисел и строк. Текст, теги и перечисление
//! хранят значения справочником (custom_items и custom_links), а в custom_values — строку для
//! показа и ключ. Строки для новых книг добавляет derived::refresh.

use std::collections::{HashMap, HashSet};

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use super::search::like_pattern;
use super::sort::fold;
use crate::error::{Error, Result};
use crate::text;

/// Ключ сортировки пустого значения (U+10FFFF): после любых чисел и строк.
pub const EMPTY_SORT: &str = "\u{10FFFF}";
/// То же в SQL.
pub const EMPTY_SORT_SQL: &str = "char(1114111)";

/// Сколько символов длинного текста идёт в ключ сортировки и в строку таблицы.
const COMMENTS_SORT_CHARS: usize = 64;
const COMMENTS_ROW_CHARS: usize = 200;
/// Длина имени для поиска.
const MAX_LABEL_CHARS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ColumnKind {
    /// Строка; значения — справочник, как у серий.
    Text,
    /// Несколько значений через запятую, как теги.
    Tags,
    /// Одно из заданных значений.
    Enum,
    /// Длинный текст.
    Comments,
    Int,
    Float,
    /// Оценка 1–5.
    Rating,
    /// Дата ГГГГ-ММ-ДД.
    Date,
    /// Да или нет.
    Bool,
}

impl ColumnKind {
    const ALL: [Self; 9] = [
        Self::Text,
        Self::Tags,
        Self::Enum,
        Self::Comments,
        Self::Int,
        Self::Float,
        Self::Rating,
        Self::Date,
        Self::Bool,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Tags => "tags",
            Self::Enum => "enum",
            Self::Comments => "comments",
            Self::Int => "int",
            Self::Float => "float",
            Self::Rating => "rating",
            Self::Date => "date",
            Self::Bool => "bool",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// Значения — справочник: дерево фильтров, переименование и слияние значений.
    pub fn has_items(self) -> bool {
        matches!(self, Self::Text | Self::Tags | Self::Enum)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomColumn {
    pub id: i64,
    /// Имя для поиска (`#label:`), не меняется.
    pub label: String,
    /// Заголовок столбца.
    pub name: String,
    pub kind: ColumnKind,
    /// Допустимые значения перечисления.
    pub values: Vec<String>,
}

/// Новый столбец.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ColumnDef {
    pub label: String,
    pub name: String,
    pub kind: ColumnKind,
    #[serde(default)]
    pub values: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Options {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    values: Vec<String>,
}

fn invalid(what: &str) -> Error {
    Error::InvalidInput(what.to_string())
}

pub fn list(conn: &Connection) -> Result<Vec<CustomColumn>> {
    let mut stmt = conn
        .prepare_cached("SELECT id, label, name, kind, options FROM custom_columns ORDER BY id")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, label, name, kind, options) = row?;
        let Some(kind) = ColumnKind::parse(&kind) else {
            continue;
        };
        let options: Options = serde_json::from_str(&options).unwrap_or_default();
        out.push(CustomColumn {
            id,
            label,
            name,
            kind,
            values: options.values,
        });
    }
    Ok(out)
}

pub fn get(conn: &Connection, id: i64) -> Result<CustomColumn> {
    list(conn)?
        .into_iter()
        .find(|c| c.id == id)
        .ok_or(Error::NotFound)
}

/// Имя для поиска: буквы, цифры и `_`, начинается с буквы; хранится в нижнем регистре.
fn valid_label(label: &str) -> Option<String> {
    let label = label.trim().trim_start_matches('#').to_lowercase();
    let mut chars = label.chars();
    let ok = chars.next().is_some_and(char::is_alphabetic)
        && chars.all(|c| c.is_alphanumeric() || c == '_')
        && label.chars().count() <= MAX_LABEL_CHARS;
    ok.then_some(label)
}

/// Значения без повторов (без учёта регистра и «ё»), пустые убраны.
fn clean_names(names: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    names
        .iter()
        .map(|n| text::clean(n))
        .filter(|n| !n.is_empty() && seen.insert(fold(n)))
        .collect()
}

fn enum_values(kind: ColumnKind, values: &[String]) -> Result<Vec<String>> {
    if kind != ColumnKind::Enum {
        return Ok(Vec::new());
    }
    let values = clean_names(values);
    if values.is_empty() {
        return Err(invalid("values"));
    }
    Ok(values)
}

fn options_json(values: &[String]) -> String {
    serde_json::to_string(&Options {
        values: values.to_vec(),
    })
    .unwrap_or_else(|_| "{}".into())
}

/// Создаёт столбец: у всех книг он пуст.
pub fn create(conn: &mut Connection, def: &ColumnDef) -> Result<CustomColumn> {
    let label = valid_label(&def.label).ok_or_else(|| invalid("label"))?;
    let name = text::clean(&def.name);
    if name.is_empty() {
        return Err(invalid("name"));
    }
    let values = enum_values(def.kind, &def.values)?;
    let tx = conn.transaction()?;
    let taken = tx
        .prepare_cached("SELECT 1 FROM custom_columns WHERE label = ?1")?
        .query_row([&label], |_| Ok(()))
        .optional()?
        .is_some();
    if taken {
        return Err(Error::LabelTaken);
    }
    tx.execute(
        "INSERT INTO custom_columns (label, name, kind, options) VALUES (?1, ?2, ?3, ?4)",
        params![label, name, def.kind.as_str(), options_json(&values)],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute(
        &format!(
            "INSERT INTO custom_values (book_id, column_id, value, sort)
             SELECT id, ?1, NULL, {EMPTY_SORT_SQL} FROM books"
        ),
        [id],
    )?;
    tx.commit()?;
    Ok(CustomColumn {
        id,
        label,
        name,
        kind: def.kind,
        values,
    })
}

/// Меняет заголовок и допустимые значения перечисления (имя для поиска и тип не меняются).
pub fn update(conn: &Connection, id: i64, name: &str, values: &[String]) -> Result<CustomColumn> {
    let column = get(conn, id)?;
    let name = text::clean(name);
    if name.is_empty() {
        return Err(invalid("name"));
    }
    let values = enum_values(column.kind, values)?;
    conn.execute(
        "UPDATE custom_columns SET name = ?1, options = ?2 WHERE id = ?3",
        params![name, options_json(&values), id],
    )?;
    Ok(CustomColumn {
        name,
        values,
        ..column
    })
}

/// Удаляет столбец со всеми значениями.
pub fn remove(conn: &Connection, id: i64) -> Result<()> {
    if conn.execute("DELETE FROM custom_columns WHERE id = ?1", [id])? == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

const UPSERT_VALUE: &str = "INSERT INTO custom_values (book_id, column_id, value, sort)
     VALUES (?1, ?2, ?3, ?4)
     ON CONFLICT(book_id, column_id) DO UPDATE SET value = excluded.value, sort = excluded.sort";

/// Записывает значение книги в столбце; null — очистить. У тегов — список или строка через запятую.
pub fn set_value(
    conn: &Connection,
    column: &CustomColumn,
    book_id: i64,
    value: &Json,
) -> Result<()> {
    let bad = || invalid(&format!("#{}", column.label));
    match column.kind {
        ColumnKind::Text | ColumnKind::Enum => {
            let name = match value {
                Json::Null => None,
                Json::String(s) => Some(text::clean(s)).filter(|s| !s.is_empty()),
                _ => return Err(bad()),
            };
            let name = match (column.kind, name) {
                // Значение перечисления — в написании из списка допустимых.
                (ColumnKind::Enum, Some(n)) => Some(
                    column
                        .values
                        .iter()
                        .find(|v| fold(v) == fold(&n))
                        .cloned()
                        .ok_or_else(bad)?,
                ),
                (_, n) => n,
            };
            set_items(conn, column.id, book_id, name.as_slice())
        }
        ColumnKind::Tags => {
            let names: Vec<String> = match value {
                Json::Null => Vec::new(),
                Json::Array(items) => items
                    .iter()
                    .map(|v| v.as_str().map(str::to_string).ok_or_else(bad))
                    .collect::<Result<_>>()?,
                Json::String(s) => s.split(',').map(str::to_string).collect(),
                _ => return Err(bad()),
            };
            set_items(conn, column.id, book_id, &clean_names(&names))
        }
        _ => {
            let (value, sort) =
                stored(column, value)?.unwrap_or((Value::Null, Value::Text(EMPTY_SORT.into())));
            conn.prepare_cached(UPSERT_VALUE)?
                .execute(params![book_id, column.id, value, sort])?;
            Ok(())
        }
    }
}

/// Значение и ключ сортировки столбца без справочника; None — пусто.
fn stored(column: &CustomColumn, value: &Json) -> Result<Option<(Value, Value)>> {
    if value.is_null() {
        return Ok(None);
    }
    let bad = || invalid(&format!("#{}", column.label));
    let text_value = || value.as_str().map(str::trim).ok_or_else(bad);
    Ok(Some(match column.kind {
        ColumnKind::Comments => {
            let s = text_value()?;
            if s.is_empty() {
                return Ok(None);
            }
            let key: String = fold(s).chars().take(COMMENTS_SORT_CHARS).collect();
            (Value::Text(s.to_string()), Value::Text(key))
        }
        ColumnKind::Int => {
            let n = value.as_i64().ok_or_else(bad)?;
            (Value::Integer(n), Value::Integer(n))
        }
        ColumnKind::Float => {
            let n = value.as_f64().filter(|f| f.is_finite()).ok_or_else(bad)?;
            (Value::Real(n), Value::Real(n))
        }
        ColumnKind::Rating => {
            let n = value
                .as_i64()
                .filter(|n| (0..=5).contains(n))
                .ok_or_else(bad)?;
            if n == 0 {
                return Ok(None);
            }
            (Value::Integer(n), Value::Integer(n))
        }
        ColumnKind::Date => {
            let s = text_value()?;
            if s.is_empty() {
                return Ok(None);
            }
            if !valid_date(s) {
                return Err(bad());
            }
            (Value::Text(s.to_string()), Value::Text(s.to_string()))
        }
        ColumnKind::Bool => {
            let b = i64::from(value.as_bool().ok_or_else(bad)?);
            (Value::Integer(b), Value::Integer(b))
        }
        ColumnKind::Text | ColumnKind::Tags | ColumnKind::Enum => {
            unreachable!("значения справочника пишет set_items")
        }
    }))
}

/// Дата ГГГГ-ММ-ДД.
fn valid_date(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    let number = |p: &str, len: usize| {
        (p.len() == len && p.chars().all(|c| c.is_ascii_digit()))
            .then(|| p.parse::<u32>().ok())
            .flatten()
    };
    match parts.as_slice() {
        [y, m, d] => {
            number(y, 4).is_some()
                && number(m, 2).is_some_and(|m| (1..=12).contains(&m))
                && number(d, 2).is_some_and(|d| (1..=31).contains(&d))
        }
        _ => false,
    }
}

fn set_items(conn: &Connection, column_id: i64, book_id: i64, names: &[String]) -> Result<()> {
    conn.prepare_cached(
        "DELETE FROM custom_links WHERE book_id = ?1
           AND item_id IN (SELECT id FROM custom_items WHERE column_id = ?2)",
    )?
    .execute(params![book_id, column_id])?;
    for name in names {
        let key = fold(name);
        conn.prepare_cached(
            "INSERT INTO custom_items (column_id, name, sort) VALUES (?1, ?2, ?3)
             ON CONFLICT(column_id, sort) DO NOTHING",
        )?
        .execute(params![column_id, name, key])?;
        let item: i64 = conn
            .prepare_cached("SELECT id FROM custom_items WHERE column_id = ?1 AND sort = ?2")?
            .query_row(params![column_id, key], |r| r.get(0))?;
        conn.prepare_cached(
            "INSERT OR IGNORE INTO custom_links (book_id, item_id) VALUES (?1, ?2)",
        )?
        .execute(params![book_id, item])?;
    }
    refresh_items_value(conn, column_id, book_id)
}

/// Строка для показа и ключ сортировки столбца со справочником — из значений книги.
pub(crate) fn refresh_items_value(conn: &Connection, column_id: i64, book_id: i64) -> Result<()> {
    conn.prepare_cached(&format!(
        "INSERT INTO custom_values (book_id, column_id, value, sort)
         SELECT ?1, ?2, group_concat(ci.name, ', ' ORDER BY ci.sort),
                coalesce(group_concat(ci.sort, ', ' ORDER BY ci.sort), {EMPTY_SORT_SQL})
           FROM custom_links cl JOIN custom_items ci ON ci.id = cl.item_id
          WHERE cl.book_id = ?1 AND ci.column_id = ?2
         ON CONFLICT(book_id, column_id) DO UPDATE SET value = excluded.value, sort = excluded.sort"
    ))?
    .execute(params![book_id, column_id])?;
    Ok(())
}

/// Сравнение в начале значения поиска: `>=5`, `<2024`, `=3` или просто `3`.
fn comparison(value: &str) -> (&'static str, &str) {
    for op in [">=", "<=", ">", "<", "="] {
        if let Some(rest) = value.strip_prefix(op) {
            return (op, rest.trim());
        }
    }
    ("=", value)
}

/// Подзапрос id книг для `#label:значение`; None — значение не подходит к типу столбца.
/// `true` и `false` — есть значение или нет (как в Calibre); у «да/нет» это `да`, `нет`, `пусто`.
pub(crate) fn condition(column: &CustomColumn, raw: &str) -> Option<(String, Vec<Value>)> {
    let id = column.id;
    let raw = raw.trim();
    let values = |cond: &str| {
        format!("SELECT cv.book_id FROM custom_values cv WHERE cv.column_id = {id} AND {cond}")
    };
    let not_empty = format!("cv.sort <> {EMPTY_SORT_SQL}");
    if column.kind != ColumnKind::Bool {
        match raw.to_lowercase().as_str() {
            "true" => return Some((values(&not_empty), Vec::new())),
            "false" => return Some((values(&format!("cv.sort = {EMPTY_SORT_SQL}")), Vec::new())),
            _ => {}
        }
    }
    let (exact, value) = match raw.strip_prefix('=') {
        Some(rest) => (true, rest.trim()),
        None => (false, raw),
    };
    match column.kind {
        ColumnKind::Text | ColumnKind::Tags | ColumnKind::Enum => {
            let v = fold(value);
            if v.is_empty() {
                return None;
            }
            let (cmp, param) = if exact {
                ("= ?", v)
            } else {
                ("LIKE ? ESCAPE '\\'", like_pattern(&v))
            };
            Some((
                format!(
                    "SELECT cl.book_id FROM custom_links cl WHERE cl.item_id IN
                       (SELECT ci.id FROM custom_items ci WHERE ci.column_id = {id} AND ci.sort {cmp})"
                ),
                vec![Value::Text(param)],
            ))
        }
        ColumnKind::Comments => {
            let v = fold(value);
            if v.is_empty() {
                return None;
            }
            Some((
                // Диапазон индекса — только непустые значения, fold считается лишь для них.
                values(&format!(
                    "cv.sort < {EMPTY_SORT_SQL} AND burma_fold(cv.value) LIKE ? ESCAPE '\\'"
                )),
                vec![Value::Text(like_pattern(&v))],
            ))
        }
        ColumnKind::Int | ColumnKind::Float | ColumnKind::Rating => {
            let (op, rest) = comparison(raw);
            let n: f64 = rest.replace(',', ".").parse().ok()?;
            if !n.is_finite() {
                return None;
            }
            // Ключ пустого значения — строка, она больше любого числа.
            Some((
                values(&format!("cv.sort {op} ? AND {not_empty}")),
                vec![Value::Real(n)],
            ))
        }
        ColumnKind::Date => {
            // Начало даты: `2024`, `2024-05`, `2024-05-01`; сравнение — по началу.
            let (op, prefix) = comparison(raw);
            if prefix.is_empty() || !prefix.chars().all(|c| c.is_ascii_digit() || c == '-') {
                return None;
            }
            let after = format!("{prefix}{EMPTY_SORT}");
            let (cond, params) = match op {
                ">" => (format!("cv.sort >= ? AND {not_empty}"), vec![after]),
                ">=" => (
                    format!("cv.sort >= ? AND {not_empty}"),
                    vec![prefix.to_string()],
                ),
                "<" => ("cv.sort < ?".to_string(), vec![prefix.to_string()]),
                "<=" => ("cv.sort < ?".to_string(), vec![after]),
                _ => (
                    "cv.sort >= ? AND cv.sort < ?".to_string(),
                    vec![prefix.to_string(), after],
                ),
            };
            Some((values(&cond), params.into_iter().map(Value::Text).collect()))
        }
        ColumnKind::Bool => {
            let cond = match fold(value).as_str() {
                "да" | "yes" | "true" => "cv.sort = 1".to_string(),
                "нет" | "no" | "false" => "cv.sort = 0".to_string(),
                "пусто" | "empty" => format!("cv.sort = {EMPTY_SORT_SQL}"),
                _ => return None,
            };
            Some((values(&cond), Vec::new()))
        }
    }
}

fn json(value: Value) -> Json {
    match value {
        Value::Integer(i) => Json::from(i),
        Value::Real(f) => Json::from(f),
        Value::Text(s) => Json::String(s),
        Value::Null | Value::Blob(_) => Json::Null,
    }
}

/// Значения своих столбцов для строк таблицы: книга → (имя для поиска → значение).
/// У длинного текста — только начало.
pub fn row_values(conn: &Connection, ids: &[i64]) -> Result<HashMap<i64, HashMap<String, Json>>> {
    let mut out: HashMap<i64, HashMap<String, Json>> = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let sql = format!(
        "SELECT cv.book_id, cc.label,
                CASE WHEN cc.kind = 'comments' THEN substr(cv.value, 1, {COMMENTS_ROW_CHARS}) ELSE cv.value END
           FROM custom_values cv JOIN custom_columns cc ON cc.id = cv.column_id
          WHERE cv.book_id IN ({}) AND cv.value IS NOT NULL",
        vec!["?"; ids.len()].join(",")
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let mut rows = stmt.query(params_from_iter(ids))?;
    while let Some(row) = rows.next()? {
        out.entry(row.get(0)?)
            .or_default()
            .insert(row.get(1)?, json(row.get(2)?));
    }
    Ok(out)
}

/// Значения своих столбцов книги (подробности и редактор): у тегов — список.
pub fn book_values(conn: &Connection, book_id: i64) -> Result<HashMap<String, Json>> {
    let mut out = HashMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT cc.id, cc.label, cc.kind, cv.value
           FROM custom_values cv JOIN custom_columns cc ON cc.id = cv.column_id
          WHERE cv.book_id = ?1 AND cv.value IS NOT NULL",
    )?;
    let rows: Vec<(i64, String, String, Value)> = stmt
        .query_map([book_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (column_id, label, kind, value) in rows {
        let value = if kind == ColumnKind::Tags.as_str() {
            let mut items = conn.prepare_cached(
                "SELECT ci.name FROM custom_links cl JOIN custom_items ci ON ci.id = cl.item_id
                  WHERE cl.book_id = ?1 AND ci.column_id = ?2 ORDER BY ci.sort",
            )?;
            let names = items
                .query_map(params![book_id, column_id], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Json::from(names)
        } else {
            json(value)
        };
        out.insert(label, value);
    }
    Ok(out)
}

/// Значения справочников без книг.
pub(crate) fn remove_orphan_items(conn: &Connection) -> Result<()> {
    conn.execute(
        "DELETE FROM custom_items WHERE id NOT IN (SELECT item_id FROM custom_links)",
        [],
    )?;
    Ok(())
}

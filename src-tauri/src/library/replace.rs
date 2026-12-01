//! Массовый поиск и замена в одном поле книг (как в Calibre): текст или регулярное выражение.
//!
//! В полях со списком (авторы, теги, свои теги) замена идёт в каждом значении отдельно,
//! пустые значения убираются. Пустое название или список авторов — книга не меняется.

use std::collections::{HashMap, HashSet};

use regex::{NoExpand, Regex, RegexBuilder};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use super::Library;
use super::custom::{self, ColumnKind, CustomColumn};
use super::edit::{self, BOOK_AUTHORS, BOOK_TAGS, BookChanges, EditResult, Tick};
use super::sort::fold;
use crate::error::{Error, Result};
use crate::text;

/// Сколько книг показывает предпросмотр.
pub const PREVIEW_BOOKS: usize = 25;
/// Предел размера скомпилированного выражения (защита от «взрывных» шаблонов).
const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// Поле замены: из интерфейса приходит имя (`"title"`) или `{ "custom": id }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaceField {
    Title,
    Authors,
    Series,
    Tags,
    Publisher,
    Language,
    Description,
    Isbn,
    /// Свой столбец: текст, теги или длинный текст.
    Custom(i64),
}

impl<'de> Deserialize<'de> for ReplaceField {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        enum Named {
            Title,
            Authors,
            Series,
            Tags,
            Publisher,
            Language,
            Description,
            Isbn,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Named(Named),
            Custom { custom: i64 },
        }
        Ok(match Repr::deserialize(d)? {
            Repr::Custom { custom } => Self::Custom(custom),
            Repr::Named(n) => match n {
                Named::Title => Self::Title,
                Named::Authors => Self::Authors,
                Named::Series => Self::Series,
                Named::Tags => Self::Tags,
                Named::Publisher => Self::Publisher,
                Named::Language => Self::Language,
                Named::Description => Self::Description,
                Named::Isbn => Self::Isbn,
            },
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplaceSpec {
    pub field: ReplaceField,
    pub find: String,
    #[serde(default)]
    pub replace: String,
    /// Регулярное выражение (в замене — `$1`, `${name}`); иначе — обычный текст.
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub case_sensitive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplacePreview {
    pub id: i64,
    pub title: String,
    pub before: String,
    pub after: String,
}

/// Значение поля книги: одна строка или список.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    One(Option<String>),
    Many(Vec<String>),
}

impl Value {
    fn display(&self, separator: &str) -> String {
        match self {
            Self::One(v) => v.clone().unwrap_or_default(),
            Self::Many(items) => items.join(separator),
        }
    }
}

struct Replacer {
    re: Regex,
    replace: String,
    literal: bool,
    /// Многострочное поле: переводы строк сохраняются.
    multiline: bool,
}

impl Replacer {
    fn new(spec: &ReplaceSpec, multiline: bool) -> Result<Self> {
        if spec.find.is_empty() {
            return Err(Error::InvalidInput("find".into()));
        }
        let pattern = if spec.regex {
            spec.find.clone()
        } else {
            regex::escape(&spec.find)
        };
        let re = RegexBuilder::new(&pattern)
            .case_insensitive(!spec.case_sensitive)
            .size_limit(REGEX_SIZE_LIMIT)
            .build()
            .map_err(|e| Error::InvalidRegex(e.to_string()))?;
        Ok(Self {
            re,
            replace: spec.replace.clone(),
            literal: !spec.regex,
            multiline,
        })
    }

    fn text(&self, s: &str) -> String {
        let out = if self.literal {
            self.re.replace_all(s, NoExpand(&self.replace))
        } else {
            self.re.replace_all(s, self.replace.as_str())
        };
        if self.multiline {
            out.trim().to_string()
        } else {
            text::clean(&out)
        }
    }

    fn value(&self, v: &Value) -> Value {
        match v {
            Value::One(s) => {
                Value::One(s.as_deref().map(|s| self.text(s)).filter(|s| !s.is_empty()))
            }
            Value::Many(items) => {
                let mut seen = HashSet::new();
                Value::Many(
                    items
                        .iter()
                        .map(|s| self.text(s))
                        .filter(|s| !s.is_empty() && seen.insert(fold(s)))
                        .collect(),
                )
            }
        }
    }
}

/// Поле и свой столбец (если это он).
struct Target {
    field: ReplaceField,
    column: Option<CustomColumn>,
}

impl Target {
    fn new(conn: &Connection, field: ReplaceField) -> Result<Self> {
        let column = match field {
            ReplaceField::Custom(id) => {
                let column = custom::get(conn, id)?;
                if !matches!(
                    column.kind,
                    ColumnKind::Text | ColumnKind::Tags | ColumnKind::Comments
                ) {
                    return Err(Error::InvalidInput("field".into()));
                }
                Some(column)
            }
            _ => None,
        };
        Ok(Self { field, column })
    }

    fn multiline(&self) -> bool {
        self.field == ReplaceField::Description
            || self
                .column
                .as_ref()
                .is_some_and(|c| c.kind == ColumnKind::Comments)
    }

    fn separator(&self) -> &'static str {
        if self.field == ReplaceField::Authors {
            " & "
        } else {
            ", "
        }
    }

    fn read(&self, conn: &Connection, id: i64) -> Result<Value> {
        let one = |sql: &str| -> Result<Value> {
            Ok(Value::One(
                conn.prepare_cached(sql)?
                    .query_row([id], |r| r.get::<_, Option<String>>(0))
                    .optional()?
                    .flatten(),
            ))
        };
        match self.field {
            ReplaceField::Title => one("SELECT title FROM books WHERE id = ?1"),
            ReplaceField::Series => one(
                "SELECT s.name FROM books b JOIN series s ON s.id = b.series_id WHERE b.id = ?1",
            ),
            ReplaceField::Publisher => one("SELECT publisher FROM books WHERE id = ?1"),
            ReplaceField::Language => one("SELECT language FROM books WHERE id = ?1"),
            ReplaceField::Description => one("SELECT description FROM books WHERE id = ?1"),
            ReplaceField::Isbn => one("SELECT isbn FROM books WHERE id = ?1"),
            ReplaceField::Authors => Ok(Value::Many(edit::book_strings(conn, BOOK_AUTHORS, id)?)),
            ReplaceField::Tags => Ok(Value::Many(edit::book_strings(conn, BOOK_TAGS, id)?)),
            ReplaceField::Custom(column_id) => {
                let column = self.column.as_ref().ok_or(Error::NotFound)?;
                if column.kind == ColumnKind::Tags {
                    let mut stmt = conn.prepare_cached(
                        "SELECT ci.name FROM custom_links cl JOIN custom_items ci ON ci.id = cl.item_id
                          WHERE cl.book_id = ?1 AND ci.column_id = ?2 ORDER BY ci.sort",
                    )?;
                    let names = stmt
                        .query_map(params![id, column_id], |r| r.get::<_, String>(0))?
                        .collect::<rusqlite::Result<_>>()?;
                    return Ok(Value::Many(names));
                }
                Ok(Value::One(
                    conn.prepare_cached(
                        "SELECT value FROM custom_values WHERE book_id = ?1 AND column_id = ?2",
                    )?
                    .query_row(params![id, column_id], |r| r.get::<_, Option<String>>(0))
                    .optional()?
                    .flatten(),
                ))
            }
        }
    }

    /// Изменения книги для нового значения; None — менять нельзя (пустое название или авторы).
    fn changes(&self, after: Value) -> Option<BookChanges> {
        let mut c = BookChanges::default();
        match (self.field, after) {
            (ReplaceField::Title, Value::One(Some(title))) => c.title = Some(title),
            (ReplaceField::Authors, Value::Many(authors)) if !authors.is_empty() => {
                c.authors = Some(authors);
            }
            (ReplaceField::Series, Value::One(v)) => c.series = Some(v),
            (ReplaceField::Tags, Value::Many(tags)) => c.tags = Some(tags),
            (ReplaceField::Publisher, Value::One(v)) => c.publisher = Some(v),
            (ReplaceField::Language, Value::One(v)) => c.language = Some(v),
            (ReplaceField::Description, Value::One(v)) => c.description = Some(v),
            (ReplaceField::Isbn, Value::One(v)) => c.isbn = Some(v),
            (ReplaceField::Custom(id), value) => {
                let json = match value {
                    Value::One(v) => v.map_or(Json::Null, Json::String),
                    Value::Many(items) => Json::from(items),
                };
                c.custom = HashMap::from([(id, json)]);
            }
            _ => return None,
        }
        Some(c)
    }
}

/// Было и станет для первых PREVIEW_BOOKS книг.
pub fn preview(conn: &Connection, ids: &[i64], spec: &ReplaceSpec) -> Result<Vec<ReplacePreview>> {
    let target = Target::new(conn, spec.field)?;
    let replacer = Replacer::new(spec, target.multiline())?;
    let mut out = Vec::new();
    for &id in ids.iter().take(PREVIEW_BOOKS) {
        let Some(title) = conn
            .prepare_cached("SELECT title FROM books WHERE id = ?1")?
            .query_row([id], |r| r.get::<_, String>(0))
            .optional()?
        else {
            continue;
        };
        let before = target.read(conn, id)?;
        let after = replacer.value(&before);
        let unchanged = after == before || target.changes(after.clone()).is_none();
        let separator = target.separator();
        out.push(ReplacePreview {
            id,
            title,
            before: before.display(separator),
            after: if unchanged {
                before.display(separator)
            } else {
                after.display(separator)
            },
        });
    }
    Ok(out)
}

/// Заменяет во всех книгах пачками (фоновое задание); итог — сколько книг изменено.
pub fn apply(
    conn: &mut Connection,
    lib: &Library,
    ids: &[i64],
    spec: &ReplaceSpec,
    now: i64,
    tick: Tick<'_>,
) -> Result<EditResult> {
    let target = Target::new(conn, spec.field)?;
    let replacer = Replacer::new(spec, target.multiline())?;
    edit::update_each(conn, lib, ids, now, tick, &mut |tx, id, _| {
        let before = target.read(tx, id)?;
        let after = replacer.value(&before);
        if after == before {
            return Ok(None);
        }
        target.changes(after).map(BookChanges::cleaned).transpose()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(find: &str, replace: &str, regex: bool, case_sensitive: bool) -> ReplaceSpec {
        ReplaceSpec {
            field: ReplaceField::Title,
            find: find.into(),
            replace: replace.into(),
            regex,
            case_sensitive,
        }
    }

    #[test]
    fn replaces_text_and_regex() {
        let r = Replacer::new(&spec("ё", "е", false, false), false).unwrap();
        assert_eq!(r.text("Ёлки и ёжики"), "елки и ежики");
        let r = Replacer::new(&spec("$1", "x", false, true), false).unwrap();
        assert_eq!(r.text("цена $1"), "цена x");
        let r = Replacer::new(&spec(r"(\w+), (\w+)", "$2 $1", true, true), false).unwrap();
        assert_eq!(r.text("Толстой, Лев"), "Лев Толстой");
        let r = Replacer::new(&spec("  +", " ", true, true), false).unwrap();
        assert_eq!(r.text(" a   b "), "a b");
        assert!(matches!(
            Replacer::new(&spec("(", "", true, true), false),
            Err(Error::InvalidRegex(_))
        ));
        assert!(Replacer::new(&spec("", "x", false, true), false).is_err());
    }

    #[test]
    fn lists_are_replaced_per_item_without_duplicates_and_blanks() {
        let r = Replacer::new(&spec("^фэнтези$", "фантастика", true, false), false).unwrap();
        let v = Value::Many(vec!["Фэнтези".into(), "фантастика".into(), "роман".into()]);
        assert_eq!(
            r.value(&v),
            Value::Many(vec!["фантастика".into(), "роман".into()])
        );
        let r = Replacer::new(&spec("роман", "", false, false), false).unwrap();
        assert_eq!(
            r.value(&v),
            Value::Many(vec!["Фэнтези".into(), "фантастика".into()])
        );
        let r = Replacer::new(&spec("\n+", "\n", true, true), true).unwrap();
        assert_eq!(r.text("a\n\n\nb\n"), "a\nb");
    }
}

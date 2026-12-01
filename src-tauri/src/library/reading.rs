//! Чтение: какой формат открыть, позиция в книге и закладки.
//!
//! Позиция и закладки свои у каждого формата книги: CFI из EPUB не подходит к PDF.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::formats::Format;

/// Порядок форматов для книги, которую ещё не читали.
const PREFERRED: [Format; 4] = [Format::Epub, Format::Fb2, Format::Fbz, Format::Pdf];

const MAX_POSITION: usize = 4096;
const MAX_LABEL: usize = 200;
const MAX_EXCERPT: usize = 300;

/// Позиция чтения: CFI (у PDF — CFI страницы) и доля прочитанного от 0 до 1.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub position: String,
    pub percent: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    pub id: i64,
    pub position: String,
    pub percent: f64,
    /// Глава, в которой закладка (или «Страница N» у PDF).
    pub label: Option<String>,
    /// Начало текста страницы.
    pub excerpt: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBookmark {
    pub position: String,
    pub percent: f64,
    pub label: Option<String>,
    pub excerpt: Option<String>,
}

/// Файл формата: папка книги (относительно библиотеки), имя файла и размер.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatFile {
    pub dir: String,
    pub file_name: String,
    pub size: i64,
}

/// Какой формат открыть: запрошенный, иначе тот, что читали последним, иначе первый по PREFERRED.
pub fn choose_format(conn: &Connection, book_id: i64, requested: Option<&str>) -> Result<Format> {
    let mut stmt = conn.prepare_cached("SELECT format FROM formats WHERE book_id = ?1")?;
    let available: Vec<String> = stmt
        .query_map([book_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    if available.is_empty() {
        return Err(Error::NotFound);
    }
    let has = |code: &str| available.iter().any(|f| f == code);
    if let Some(code) = requested {
        if !has(code) {
            return Err(Error::NotFound);
        }
        return Format::from_code(code).ok_or(Error::UnsupportedFormat);
    }
    let last: Option<String> = conn
        .prepare_cached(
            "SELECT format FROM reading_progress WHERE book_id = ?1 ORDER BY updated_at DESC LIMIT 1",
        )?
        .query_row([book_id], |r| r.get(0))
        .optional()?;
    if let Some(format) = last.filter(|c| has(c)).and_then(|c| Format::from_code(&c)) {
        return Ok(format);
    }
    PREFERRED
        .into_iter()
        .find(|f| has(f.code()))
        .ok_or(Error::UnsupportedFormat)
}

/// Название и авторы книги (для заголовка окна читалки).
pub fn title(conn: &Connection, book_id: i64) -> Result<(String, Vec<String>)> {
    let title: String = conn
        .prepare_cached("SELECT title FROM books WHERE id = ?1")?
        .query_row([book_id], |r| r.get(0))
        .optional()?
        .ok_or(Error::NotFound)?;
    let mut stmt = conn.prepare_cached(
        "SELECT a.name FROM book_authors ba JOIN authors a ON a.id = ba.author_id
         WHERE ba.book_id = ?1 ORDER BY ba.position",
    )?;
    let authors = stmt
        .query_map([book_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok((title, authors))
}

pub fn format_file(conn: &Connection, book_id: i64, format: Format) -> Result<Option<FormatFile>> {
    Ok(conn
        .prepare_cached(
            "SELECT b.path, f.file_name, f.size FROM formats f JOIN books b ON b.id = f.book_id
             WHERE f.book_id = ?1 AND f.format = ?2",
        )?
        .query_row(params![book_id, format.code()], |r| {
            Ok(FormatFile {
                dir: r.get(0)?,
                file_name: r.get(1)?,
                size: r.get(2)?,
            })
        })
        .optional()?)
}

pub fn progress(conn: &Connection, book_id: i64, format: Format) -> Result<Option<Progress>> {
    Ok(conn
        .prepare_cached(
            "SELECT position, percent FROM reading_progress WHERE book_id = ?1 AND format = ?2",
        )?
        .query_row(params![book_id, format.code()], |r| {
            Ok(Progress {
                position: r.get(0)?,
                percent: r.get(1)?,
            })
        })
        .optional()?)
}

pub fn save_progress(
    conn: &Connection,
    book_id: i64,
    format: Format,
    position: &str,
    percent: f64,
    now: i64,
) -> Result<()> {
    let position = check_position(position)?;
    conn.prepare_cached(
        "INSERT INTO reading_progress (book_id, format, position, percent, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (book_id, format) DO UPDATE SET
             position = excluded.position, percent = excluded.percent, updated_at = excluded.updated_at",
    )?
    .execute(params![
        book_id,
        format.code(),
        position,
        check_percent(percent)?,
        now
    ])?;
    Ok(())
}

/// Закладки формата книги в порядке чтения.
pub fn bookmarks(conn: &Connection, book_id: i64, format: Format) -> Result<Vec<Bookmark>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, position, percent, label, excerpt, created_at FROM bookmarks
         WHERE book_id = ?1 AND format = ?2 ORDER BY percent, id",
    )?;
    let rows = stmt
        .query_map(params![book_id, format.code()], |r| {
            Ok(Bookmark {
                id: r.get(0)?,
                position: r.get(1)?,
                percent: r.get(2)?,
                label: r.get(3)?,
                excerpt: r.get(4)?,
                created_at: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

pub fn add_bookmark(
    conn: &Connection,
    book_id: i64,
    format: Format,
    new: &NewBookmark,
    now: i64,
) -> Result<Bookmark> {
    let position = check_position(&new.position)?.to_string();
    let percent = check_percent(new.percent)?;
    let label = new.label.as_deref().and_then(|s| clip(s, MAX_LABEL));
    let excerpt = new.excerpt.as_deref().and_then(|s| clip(s, MAX_EXCERPT));
    let id = conn
        .prepare_cached(
            "INSERT INTO bookmarks (book_id, format, position, percent, label, excerpt, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) RETURNING id",
        )?
        .query_row(
            params![
                book_id,
                format.code(),
                position,
                percent,
                label,
                excerpt,
                now
            ],
            |r| r.get(0),
        )?;
    Ok(Bookmark {
        id,
        position,
        percent,
        label,
        excerpt,
        created_at: now,
    })
}

/// Удаляет закладку; false — её уже не было.
pub fn remove_bookmark(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn
        .prepare_cached("DELETE FROM bookmarks WHERE id = ?1")?
        .execute([id])?
        > 0)
}

fn check_position(position: &str) -> Result<&str> {
    let position = position.trim();
    if position.is_empty() || position.len() > MAX_POSITION {
        return Err(Error::InvalidInput("position".into()));
    }
    Ok(position)
}

fn check_percent(percent: f64) -> Result<f64> {
    if percent.is_finite() {
        Ok(percent.clamp(0.0, 1.0))
    } else {
        Err(Error::InvalidInput("percent".into()))
    }
}

/// Строка без лишних пробелов, не длиннее max символов; пустая — None.
fn clip(s: &str, max: usize) -> Option<String> {
    let cleaned = crate::text::clean(s);
    if cleaned.is_empty() {
        return None;
    }
    match cleaned.char_indices().nth(max) {
        Some((end, _)) => Some(format!("{}…", cleaned[..end].trim_end())),
        None => Some(cleaned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_long_text() {
        assert_eq!(clip("  a   b ", 10).as_deref(), Some("a b"));
        assert_eq!(clip("   ", 10), None);
        assert_eq!(clip("абвгд еёжз", 6).as_deref(), Some("абвгд…"));
    }

    #[test]
    fn validates_input() {
        assert!(check_position("").is_err());
        assert!(check_percent(f64::NAN).is_err());
        assert!((check_percent(1.5).unwrap() - 1.0).abs() < f64::EPSILON);
    }
}

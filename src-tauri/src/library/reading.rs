//! Чтение: какой формат открыть, позиция в книге, закладки, сессии чтения и статистика.
//!
//! Позиция и закладки свои у каждого формата книги: CFI из EPUB не подходит к PDF. Сессии
//! (таблица reading_sessions, миграция 8) записывает читалка: время чтения без пауз и пройденный
//! объём — из них скорость, оставшееся время и статистика.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::formats::Format;

/// Порядок форматов для книги, которую ещё не читали.
const PREFERRED: [Format; 9] = [
    Format::Epub,
    Format::Fb2,
    Format::Fbz,
    Format::Azw3,
    Format::Mobi,
    Format::Azw,
    Format::Prc,
    Format::Pdf,
    Format::Cbz,
];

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

/// Сессия чтения от читалки; время — мс от эпохи.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionData {
    /// Номер уже сохранённой сессии (её продолжение); None — новая.
    pub id: Option<i64>,
    pub started_at: i64,
    pub ended_at: i64,
    /// Время чтения без пауз.
    pub active_ms: i64,
    pub start_percent: f64,
    pub end_percent: f64,
    /// Пройдено листанием вперёд, в единицах размера разделов (у PDF 1000 на страницу).
    pub bytes: i64,
    /// Знаков на пролистанных страницах.
    pub chars: i64,
    /// Страниц вперёд.
    pub pages: i64,
    /// Размер книги в тех же единицах, что bytes.
    pub book_bytes: i64,
}

/// Сессия длиннее суток — ошибка часов или окна, которое забыли закрыть.
const MAX_SESSION_MS: i64 = 24 * 3600 * 1000;
/// Книга дочитана, если в сессии дошли до этой доли.
pub const FINISHED: f64 = 0.98;

/// Сохраняет сессию чтения (новую или продолжение); возвращает её номер.
pub fn save_session(
    conn: &Connection,
    book_id: i64,
    format: Format,
    s: &SessionData,
) -> Result<i64> {
    let exists = conn
        .prepare_cached("SELECT 1 FROM books WHERE id = ?1")?
        .query_row([book_id], |_| Ok(()))
        .optional()?
        .is_some();
    if !exists {
        return Err(Error::NotFound);
    }
    if s.started_at <= 0 || s.ended_at < s.started_at {
        return Err(Error::InvalidInput("session time".into()));
    }
    // Время чтения не больше времени сессии (с запасом на округление).
    let wall = s.ended_at - s.started_at + 1000;
    let active = s.active_ms.clamp(0, wall.min(MAX_SESSION_MS));
    let started = s.started_at.div_euclid(1000);
    let ended = s.ended_at.div_euclid(1000);
    let start_percent = check_percent(s.start_percent)?;
    let end_percent = check_percent(s.end_percent)?;
    let (bytes, chars, pages, book_bytes) = (
        s.bytes.max(0),
        s.chars.max(0),
        s.pages.max(0),
        s.book_bytes.max(0),
    );
    if let Some(id) = s.id {
        let updated = conn
            .prepare_cached(
                "UPDATE reading_sessions SET ended_at = ?3, active_ms = ?4, end_percent = ?5,
                        bytes = ?6, chars = ?7, pages = ?8, book_bytes = ?9
                 WHERE id = ?1 AND book_id = ?2",
            )?
            .execute(params![
                id,
                book_id,
                ended,
                active,
                end_percent,
                bytes,
                chars,
                pages,
                book_bytes
            ])?;
        if updated > 0 {
            return Ok(id);
        }
    }
    Ok(conn
        .prepare_cached(
            "INSERT INTO reading_sessions (book_id, format, started_at, ended_at, active_ms,
                 start_percent, end_percent, bytes, chars, pages, book_bytes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) RETURNING id",
        )?
        .query_row(
            params![
                book_id,
                format.code(),
                started,
                ended,
                active,
                start_percent,
                end_percent,
                bytes,
                chars,
                pages,
                book_bytes
            ],
            |r| r.get(0),
        )?)
}

/// Скорость чтения для оценки оставшегося времени: эта книга в этом формате и книги того же вида
/// (текст или PDF) за последний год — для книги, которую ещё не читали.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingSpeed {
    pub book_bytes: i64,
    pub book_chars: i64,
    pub book_pages: i64,
    pub book_ms: i64,
    pub all_chars: i64,
    pub all_pages: i64,
    pub all_ms: i64,
}

const YEAR_SECS: i64 = 365 * 24 * 3600;

pub fn speed(conn: &Connection, book_id: i64, format: Format, now: i64) -> Result<ReadingSpeed> {
    let (book_bytes, book_chars, book_pages, book_ms) = conn
        .prepare_cached(
            "SELECT coalesce(sum(bytes), 0), coalesce(sum(chars), 0), coalesce(sum(pages), 0),
                    coalesce(sum(active_ms), 0)
             FROM reading_sessions WHERE book_id = ?1 AND format = ?2",
        )?
        .query_row(params![book_id, format.code()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
    let (all_chars, all_pages, all_ms) = conn
        .prepare_cached(
            "SELECT coalesce(sum(chars), 0), coalesce(sum(pages), 0), coalesce(sum(active_ms), 0)
             FROM reading_sessions WHERE started_at >= ?1 AND (format IN ('PDF', 'CBZ')) = ?2",
        )?
        .query_row(params![now - YEAR_SECS, format.is_paged()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    Ok(ReadingSpeed {
        book_bytes,
        book_chars,
        book_pages,
        book_ms,
        all_chars,
        all_pages,
        all_ms,
    })
}

/// Чтение книги (панель подробностей): всего по всем форматам и по формату, который читали
/// последним, — для скорости и оставшегося времени.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookReading {
    pub sessions: i64,
    pub ms: i64,
    pub first_read: Option<i64>,
    pub last_read: Option<i64>,
    /// Формат, который читали последним, и доля прочитанного в нём.
    pub format: String,
    pub percent: f64,
    pub finished: bool,
    pub format_ms: i64,
    pub bytes: i64,
    pub chars: i64,
    pub pages: i64,
    /// Размер книги в единицах bytes (из последней сессии); 0 — неизвестен.
    pub book_bytes: i64,
}

/// None — книгу не читали.
pub fn book_reading(conn: &Connection, book_id: i64) -> Result<Option<BookReading>> {
    let last: Option<(String, f64)> = conn
        .prepare_cached(
            "SELECT format, percent FROM reading_progress WHERE book_id = ?1
             ORDER BY updated_at DESC LIMIT 1",
        )?
        .query_row([book_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let (sessions, ms, first_read, last_read, best): (i64, i64, Option<i64>, Option<i64>, Option<f64>) = conn
        .prepare_cached(
            "SELECT count(*), coalesce(sum(active_ms), 0), min(started_at), max(ended_at), max(end_percent)
             FROM reading_sessions WHERE book_id = ?1",
        )?
        .query_row([book_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
    let Some((format, percent)) = last else {
        return Ok(None);
    };
    let (format_ms, bytes, chars, pages, book_bytes) = conn
        .prepare_cached(
            "SELECT coalesce(sum(active_ms), 0), coalesce(sum(bytes), 0), coalesce(sum(chars), 0),
                    coalesce(sum(pages), 0),
                    coalesce((SELECT book_bytes FROM reading_sessions
                               WHERE book_id = ?1 AND format = ?2 ORDER BY ended_at DESC LIMIT 1), 0)
             FROM reading_sessions WHERE book_id = ?1 AND format = ?2",
        )?
        .query_row(params![book_id, format], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
    Ok(Some(BookReading {
        sessions,
        ms,
        first_read,
        last_read,
        format,
        percent,
        finished: best.is_some_and(|p| p >= FINISHED) || percent >= FINISHED,
        format_ms,
        bytes,
        chars,
        pages,
        book_bytes,
    }))
}

/// Чтение за день (местное время).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DayReading {
    /// ГГГГ-ММ-ДД.
    pub day: String,
    pub ms: i64,
}

/// Книга в статистике периода.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookStat {
    pub id: i64,
    pub title: String,
    pub authors: Vec<String>,
    pub ms: i64,
    pub sessions: i64,
    pub last_read: i64,
    /// Доля прочитанного сейчас (последний читанный формат).
    pub percent: Option<f64>,
    pub finished: bool,
}

/// Статистика чтения за период.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingStats {
    pub ms: i64,
    pub sessions: i64,
    pub books: i64,
    /// Для скорости: знаки и время чтения текстовых книг, страницы и время PDF.
    pub text_chars: i64,
    pub text_ms: i64,
    pub pdf_pages: i64,
    pub pdf_ms: i64,
    /// Книг дочитано в периоде.
    pub finished: i64,
    /// Дней подряд с чтением — по сегодня (или по вчера, если сегодня ещё не читали).
    pub streak: i64,
    /// Самая длинная серия дней за всё время.
    pub best_streak: i64,
    pub days: Vec<DayReading>,
    /// Книги периода по времени чтения (первые MAX_BOOKS).
    pub top: Vec<BookStat>,
    pub more_books: i64,
}

const MAX_BOOKS: i64 = 50;

/// Статистика с `from` (секунды Unix; 0 — за всё время) по `now`.
pub fn stats(conn: &Connection, from: i64, now: i64) -> Result<ReadingStats> {
    let (sessions, ms, text_chars, text_ms, pdf_pages, pdf_ms, books) = conn.query_row(
        "SELECT count(*), coalesce(sum(active_ms), 0),
                coalesce(sum(CASE WHEN format NOT IN ('PDF', 'CBZ') THEN chars END), 0),
                coalesce(sum(CASE WHEN format NOT IN ('PDF', 'CBZ') THEN active_ms END), 0),
                coalesce(sum(CASE WHEN format IN ('PDF', 'CBZ') THEN pages END), 0),
                coalesce(sum(CASE WHEN format IN ('PDF', 'CBZ') THEN active_ms END), 0),
                count(DISTINCT book_id)
         FROM reading_sessions WHERE started_at >= ?1",
        [from],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        },
    )?;
    let finished = conn.query_row(
        "SELECT count(*) FROM (SELECT min(ended_at) AS done FROM reading_sessions
                               WHERE end_percent >= ?2 GROUP BY book_id)
         WHERE done >= ?1",
        params![from, FINISHED],
        |r| r.get(0),
    )?;
    let days = conn
        .prepare(
            "SELECT date(started_at, 'unixepoch', 'localtime') AS d, sum(active_ms)
             FROM reading_sessions WHERE started_at >= ?1 GROUP BY d ORDER BY d",
        )?
        .query_map([from], |r| {
            Ok(DayReading {
                day: r.get(0)?,
                ms: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let (streak, best_streak) = streaks(conn, now)?;
    let mut top: Vec<BookStat> = conn
        .prepare(
            "SELECT s.book_id, b.title, sum(s.active_ms) AS ms, count(*), max(s.ended_at),
                    (SELECT rp.percent FROM reading_progress rp WHERE rp.book_id = s.book_id
                      ORDER BY rp.updated_at DESC LIMIT 1),
                    max(s.end_percent)
             FROM reading_sessions s JOIN books b ON b.id = s.book_id
             WHERE s.started_at >= ?1
             GROUP BY s.book_id ORDER BY ms DESC, s.book_id LIMIT ?2",
        )?
        .query_map(params![from, MAX_BOOKS], |r| {
            let best: f64 = r.get(6)?;
            Ok(BookStat {
                id: r.get(0)?,
                title: r.get(1)?,
                authors: Vec::new(),
                ms: r.get(2)?,
                sessions: r.get(3)?,
                last_read: r.get(4)?,
                percent: r.get(5)?,
                finished: best >= FINISHED,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    for book in &mut top {
        book.authors = super::edit::book_strings(conn, super::edit::BOOK_AUTHORS, book.id)?;
    }
    Ok(ReadingStats {
        ms,
        sessions,
        books,
        text_chars,
        text_ms,
        pdf_pages,
        pdf_ms,
        finished,
        streak,
        best_streak,
        days,
        more_books: (books - MAX_BOOKS).max(0),
        top,
    })
}

/// Текущая и самая длинная серии дней с чтением (местное время).
fn streaks(conn: &Connection, now: i64) -> Result<(i64, i64)> {
    // Номера дней: целая часть юлианской даты полуночи.
    let today: i64 = conn.query_row(
        "SELECT CAST(julianday(date(?1, 'unixepoch', 'localtime')) AS INTEGER)",
        [now],
        |r| r.get(0),
    )?;
    let days: Vec<i64> = conn
        .prepare(
            "SELECT DISTINCT CAST(julianday(date(started_at, 'unixepoch', 'localtime')) AS INTEGER) AS d
             FROM reading_sessions ORDER BY d DESC",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut best = 0;
    let mut run = 0;
    let mut previous: Option<i64> = None;
    for &day in &days {
        run = if previous == Some(day + 1) {
            run + 1
        } else {
            1
        };
        best = best.max(run);
        previous = Some(day);
    }
    // Текущая серия: от сегодня или вчера назад без пропусков.
    let mut current = 0;
    if let Some(&latest) = days.first()
        && today - latest <= 1
    {
        current = 1;
        for pair in days.windows(2) {
            if pair[0] - pair[1] == 1 {
                current += 1;
            } else {
                break;
            }
        }
    }
    Ok((current, best))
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

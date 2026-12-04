//! Синхронизация позиций чтения с MoonReader через папку WebDAV сервера (crate::server).
//!
//! MoonReader хранит позицию книги в файле «<имя файла книги>.po» (у Moon+ Reader Pro —
//! в «Apps/Books/.Moon+/Cache/»): одна строка «метка*глава@часть#смещение:процент%», например
//! «1703471974608*35@2#20432:73.2%». Метка — число MoonReader, одно у всех книг телефона (отметка
//! «записал я»): с ней телефон позицию не берёт, поэтому файл, переписанный из библиотеки, получает
//! свою метку — время позиции в мс. Глава — номер файла в spine EPUB с нуля, часть —
//! кусок длинной главы (MoonReader делит главы больше ~100 000 знаков HTML), смещение — знаки от
//! начала части до верха экрана, процент — с одной цифрой после точки, у дочитанной книги «100».
//!
//! - Телефон записал файл (PUT): книга находится по имени файла (formats.source_key; имя файла в
//!   библиотеке — так называются книги, скачанные из каталога OPDS; название и автор из имени),
//!   позиция пишется в reading_progress как «moon:глава@часть#смещение» (место в книге находит
//!   читалка: src/reader/moon.ts), а у другого формата той же книги — только процент.
//! - Телефон читает файл (GET, PROPFIND): если своя позиция новее файла и в другом месте, файл
//!   переписывается из неё (reading_progress.moon — координаты MoonReader, их считает читалка).
//!   Побеждает более поздняя позиция.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::dav::{self, Put};
use super::moon::{UNRESOLVED, author_words, same_file_format, stem, title_key};
use super::reading::{self, FINISHED, PREFERRED};
use super::shelves::{self, ReadStatus};
use super::sort::fold;
use crate::error::Result;
use crate::formats::Format;

/// Знаков в части длинной главы MoonReader (он делит главы больше ~100 000 знаков HTML, в тексте
/// это примерно столько): часть и смещение пересчитываются через это число.
pub const PART_CHARS: i64 = 80_000;
/// Позиции ближе этого (знаков одной главы) — одно и то же место.
const SAME_PLACE: i64 = 50;
/// Кто записал файл позиции (dav_files.origin): телефон или BurmaReader.
pub const ORIGIN_CLIENT: &str = "moon";
pub const ORIGIN_BURMA: &str = "burma";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Глава (файл spine с нуля), часть длинной главы, знаки от начала части.
    Text {
        chapter: i64,
        split: i64,
        offset: i64,
    },
    /// Страница с нуля (PDF).
    Page(i64),
}

impl Place {
    /// «глава@часть#смещение» или номер страницы.
    pub fn parse(s: &str) -> Option<Self> {
        let num = |t: &str| t.trim().parse::<i64>().ok().filter(|n| *n >= 0);
        match s.trim().split_once('@') {
            Some((chapter, rest)) => {
                let (split, offset) = rest.split_once('#')?;
                Some(Self::Text {
                    chapter: num(chapter)?,
                    split: num(split)?,
                    offset: num(offset)?,
                })
            }
            None => Some(Self::Page(num(s)?)),
        }
    }

    pub fn encode(self) -> String {
        match self {
            Self::Text {
                chapter,
                split,
                offset,
            } => format!("{chapter}@{split}#{offset}"),
            Self::Page(page) => page.to_string(),
        }
    }

    /// Глава или страница.
    fn unit(self) -> i64 {
        match self {
            Self::Text { chapter, .. } => chapter,
            Self::Page(page) => page,
        }
    }

    /// Одно и то же место (с точностью до SAME_PLACE знаков).
    pub fn same(self, other: Self) -> bool {
        match (self, other) {
            (
                Self::Text {
                    chapter: a,
                    split: sa,
                    offset: oa,
                },
                Self::Text {
                    chapter: b,
                    split: sb,
                    offset: ob,
                },
            ) => a == b && ((sa * PART_CHARS + oa) - (sb * PART_CHARS + ob)).abs() <= SAME_PLACE,
            (a, b) => a.unit() == b.unit(),
        }
    }
}

/// Содержимое файла позиции.
#[derive(Debug, Clone, PartialEq)]
pub struct Po {
    /// Число перед «*» как есть: при перезаписи сохраняется.
    pub stamp: Option<String>,
    pub place: Place,
    /// 0–100.
    pub percent: f64,
}

pub fn parse_po(bytes: &[u8]) -> Option<Po> {
    let text = std::str::from_utf8(bytes)
        .ok()?
        .trim_start_matches('\u{feff}')
        .trim();
    let (stamp, rest) = match text.split_once('*') {
        Some((stamp, rest))
            if !stamp.is_empty()
                && stamp.len() <= 20
                && stamp.bytes().all(|b| b.is_ascii_digit()) =>
        {
            (Some(stamp.to_string()), rest)
        }
        Some(_) => return None,
        None => (None, text),
    };
    let (place, percent) = rest.rsplit_once(':')?;
    let percent: f64 = percent.trim().strip_suffix('%')?.trim().parse().ok()?;
    if !(0.0..=100.0).contains(&percent) {
        return None;
    }
    Some(Po {
        stamp,
        place: Place::parse(place)?,
        percent,
    })
}

/// Как пишет MoonReader: процент с одной цифрой после точки, у дочитанной книги — «100».
pub fn format_po(po: &Po) -> String {
    let percent = format!("{:.1}", po.percent.clamp(0.0, 100.0));
    let percent = if percent == "100.0" {
        "100"
    } else {
        percent.as_str()
    };
    match &po.stamp {
        Some(stamp) => format!("{stamp}*{}:{percent}%", po.place.encode()),
        None => format!("{}:{percent}%", po.place.encode()),
    }
}

/// Имя файла книги по пути файла позиции («…/Книга.epub.po» → «Книга.epub»).
pub fn book_file_name(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next()?;
    let cut = name.len().checked_sub(3)?;
    (cut > 0 && name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(".po"))
        .then(|| &name[..cut])
}

/// Книга файла позиции и её формат; exact — формат файла MoonReader тот же (FB2 и FB2.ZIP — одна
/// разметка): его главы и смещения подходят. Иначе переносится только процент.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookMatch {
    pub book_id: i64,
    pub format: Format,
    pub exact: bool,
}

/// Форматы книги в порядке PREFERRED.
fn book_formats(conn: &Connection, book: i64) -> Result<Vec<Format>> {
    let mut stmt = conn.prepare_cached("SELECT format FROM formats WHERE book_id = ?1")?;
    let mut formats: Vec<Format> = stmt
        .query_map([book], |r| r.get::<_, String>(0))?
        .filter_map(|code| code.ok().and_then(|c| Format::from_code(&c)))
        .collect();
    formats.sort_by_key(|f| PREFERRED.iter().position(|p| p == f).unwrap_or(usize::MAX));
    Ok(formats)
}

fn book_ids(conn: &Connection, sql: &str, key: &str) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let ids = stmt.query_map([key], |r| r.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

/// Книга по имени файла: исходный файл, файл в библиотеке, название и автор из имени.
pub fn find_book(conn: &Connection, file_name: &str) -> Result<Option<BookMatch>> {
    let Some(moon_format) = Format::detect(Path::new(file_name)) else {
        return Ok(None);
    };
    let key = fold(file_name);
    let mut books = book_ids(
        conn,
        "SELECT DISTINCT book_id FROM formats WHERE source_key = ?1 ORDER BY book_id",
        &key,
    )?;
    if books.is_empty() {
        books = book_ids(
            conn,
            "SELECT DISTINCT book_id FROM formats WHERE burma_fold(file_name) = ?1 ORDER BY book_id",
            &key,
        )?;
    }
    if books.is_empty() {
        books.extend(by_title(conn, file_name)?);
    }
    let mut best: Option<BookMatch> = None;
    for book in books {
        let formats = book_formats(conn, book)?;
        let found = formats
            .iter()
            .find(|&&f| same_file_format(f, moon_format))
            .map(|&f| (f, true))
            .or_else(|| {
                formats
                    .iter()
                    .find(|f| f.is_paged() == moon_format.is_paged())
                    .map(|&f| (f, false))
            });
        if let Some((format, exact)) = found
            && best.is_none_or(|b| exact && !b.exact)
        {
            best = Some(BookMatch {
                book_id: book,
                format,
                exact,
            });
        }
    }
    Ok(best)
}

/// Книга по названию и автору из имени файла («Название - Автор.epub», «Автор - Название.fb2»),
/// только если такая книга одна.
fn by_title(conn: &Connection, file_name: &str) -> Result<Option<i64>> {
    let stem = stem(file_name);
    let mut wanted: Vec<(String, Vec<String>)> = vec![(title_key(stem), Vec::new())];
    if let Some((a, b)) = stem.split_once(" - ") {
        wanted.push((title_key(a), author_words(b)));
        wanted.push((title_key(b), author_words(a)));
    }
    wanted.retain(|(title, _)| !title.is_empty());
    if wanted.is_empty() {
        return Ok(None);
    }
    let mut candidates: Vec<(i64, usize)> = Vec::new();
    {
        let mut stmt = conn.prepare_cached("SELECT id, title FROM books")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let key = title_key(&r.get::<_, String>(1)?);
            for (i, (title, _)) in wanted.iter().enumerate() {
                if *title == key {
                    candidates.push((r.get(0)?, i));
                }
            }
        }
    }
    let mut found = Vec::new();
    for (book, i) in candidates {
        let words = &wanted[i].1;
        if words.is_empty() {
            found.push(book);
            continue;
        }
        let mut stmt = conn.prepare_cached(
            "SELECT a.name FROM book_authors ba JOIN authors a ON a.id = ba.author_id WHERE ba.book_id = ?1",
        )?;
        let names: Vec<String> = stmt
            .query_map([book], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if names
            .iter()
            .flat_map(|n| author_words(n))
            .any(|w| words.contains(&w))
        {
            found.push(book);
        }
    }
    found.sort_unstable();
    found.dedup();
    Ok(match found.as_slice() {
        [book] => Some(*book),
        _ => None,
    })
}

/// Книга файла позиции: запомненная или найденная по имени (найденная запоминается у файла).
fn mapping(conn: &Connection, path: &str, file_name: &str) -> Result<Option<BookMatch>> {
    let stored: Option<(Option<i64>, Option<String>)> = conn
        .prepare_cached("SELECT book_id, format FROM dav_files WHERE path = ?1")?
        .query_row([path], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if let Some((Some(book), Some(code))) = &stored
        && let Some(format) = Format::from_code(code)
        && book_formats(conn, *book)?.contains(&format)
    {
        let exact =
            Format::detect(Path::new(file_name)).is_some_and(|f| same_file_format(f, format));
        return Ok(Some(BookMatch {
            book_id: *book,
            format,
            exact,
        }));
    }
    let found = find_book(conn, file_name)?;
    if stored.is_some()
        && let Some(m) = found
    {
        set_mapping(conn, path, m)?;
    }
    Ok(found)
}

fn set_mapping(conn: &Connection, path: &str, m: BookMatch) -> Result<()> {
    conn.prepare_cached("UPDATE dav_files SET book_id = ?2, format = ?3 WHERE path = ?1")?
        .execute(params![path, m.book_id, m.format.code()])?;
    Ok(())
}

/// Своя позиция книги в формате.
struct Current {
    position: String,
    percent: f64,
    updated_at: i64,
    moon: Option<String>,
}

fn current(conn: &Connection, book: i64, format: Format) -> Result<Option<Current>> {
    Ok(conn
        .prepare_cached(
            "SELECT position, percent, updated_at, moon FROM reading_progress WHERE book_id = ?1 AND format = ?2",
        )?
        .query_row(params![book, format.code()], |r| {
            Ok(Current {
                position: r.get(0)?,
                percent: r.get(1)?,
                updated_at: r.get(2)?,
                moon: r.get(3)?,
            })
        })
        .optional()?)
}

/// Позиция с телефона записана в библиотеку.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Synced {
    pub book_id: i64,
    /// Изменился и статус чтения книги.
    pub status_changed: bool,
}

/// Телефон записал файл (PUT, MOVE, COPY): его позиция — в библиотеку, если она новая. previous —
/// прежнее содержимое файла.
pub fn on_put(
    conn: &mut Connection,
    path: &str,
    previous: Option<&[u8]>,
    now_ms: i64,
) -> Result<Option<Synced>> {
    let Some(file_name) = book_file_name(path) else {
        return Ok(None);
    };
    let Some((_, data)) = dav::read(conn, path)? else {
        return Ok(None);
    };
    if previous == Some(data.as_slice()) {
        return Ok(None);
    }
    let Some(po) = parse_po(&data) else {
        return Ok(None);
    };
    let Some(m) = mapping(conn, path, file_name)? else {
        return Ok(None);
    };
    apply(conn, m, &po, now_ms)
}

fn apply(conn: &mut Connection, m: BookMatch, po: &Po, now_ms: i64) -> Result<Option<Synced>> {
    let now = now_ms.div_euclid(1000);
    let percent = (po.percent / 100.0).clamp(0.0, 1.0);
    let place = m.exact.then(|| match po.place {
        Place::Text { chapter, .. } if m.format.is_paged() => Place::Page(chapter),
        place => place,
    });
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(cur) = current(&tx, m.book_id, m.format)? {
        let same = match (place, cur.moon.as_deref().and_then(Place::parse)) {
            (Some(new), Some(old)) => new.same(old),
            (None, _) => {
                cur.position.starts_with(UNRESOLVED) && (cur.percent - percent).abs() < 0.0005
            }
            (Some(_), None) => false,
        };
        if same {
            return Ok(None);
        }
    }
    let moon = place.map(Place::encode);
    let position = format!("{UNRESOLVED}{}", moon.as_deref().unwrap_or(""));
    reading::save_progress_moon(
        &tx,
        m.book_id,
        m.format,
        &position,
        percent,
        moon.as_deref(),
        now,
    )?;
    // Статус — только вперёд, как при переносе резервной копии.
    let status = if percent >= FINISHED {
        ReadStatus::Read
    } else {
        ReadStatus::Reading
    };
    let mut status_changed = false;
    if percent > 0.0 && shelves::status(&tx, m.book_id)? < status {
        status_changed = shelves::set_status(&tx, m.book_id, status, now)?;
    }
    tx.commit()?;
    Ok(Some(Synced {
        book_id: m.book_id,
        status_changed,
    }))
}

/// Телефон читает файл позиции (GET, PROPFIND): если своя позиция новее файла и в другом месте,
/// файл переписывается из неё (метка — время позиции); если файла нет, а книга есть, — создаётся.
pub fn prepare(conn: &mut Connection, path: &str) -> Result<()> {
    let Some(file_name) = book_file_name(path) else {
        return Ok(());
    };
    let stored = dav::read(conn, path)?;
    if stored.is_none() && dav::stat(conn, path)?.is_some() {
        return Ok(());
    }
    let Some(m) = mapping(conn, path, file_name)?.filter(|m| m.exact) else {
        return Ok(());
    };
    let Some(cur) = current(conn, m.book_id, m.format)? else {
        return Ok(());
    };
    let Some(place) = cur.moon.as_deref().and_then(Place::parse) else {
        return Ok(());
    };
    let updated_ms = cur.updated_at.saturating_mul(1000);
    let old = match &stored {
        Some((entry, data)) => {
            if updated_ms <= entry.modified {
                return Ok(());
            }
            // Чужое содержимое не трогаем.
            let Some(old) = parse_po(data) else {
                return Ok(());
            };
            if old.place.same(place) {
                return Ok(());
            }
            Some(old)
        }
        None => None,
    };
    // Вид записи — как у файла телефона; у страниц без файла он неизвестен.
    let place = match (old.as_ref().map(|o| o.place), place) {
        (Some(Place::Text { .. }), Place::Page(page)) => Place::Text {
            chapter: page,
            split: 0,
            offset: 0,
        },
        (None, Place::Page(_)) => return Ok(()),
        (_, place) => place,
    };
    // Метка телефона значила бы «позиция моя»: своя метка — время позиции.
    let po = Po {
        stamp: Some(updated_ms.to_string()),
        place,
        percent: cur.percent * 100.0,
    };
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Put::Created(_) | Put::Replaced(_) = dav::put_in(
        &tx,
        path,
        format_po(&po).as_bytes(),
        updated_ms,
        Some(ORIGIN_BURMA),
    )? {
        set_mapping(&tx, path, m)?;
        tx.commit()?;
    }
    Ok(())
}

/// Перед списком папки (PROPFIND): файлы позиций уже найденных книг — как в prepare.
pub fn prepare_dir(conn: &mut Connection, dir: &str) -> Result<()> {
    let paths: Vec<String> = conn
        .prepare_cached(
            "SELECT path FROM dav_files WHERE parent = ?1 AND book_id IS NOT NULL AND data IS NOT NULL",
        )?
        .query_map([dir], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for path in paths {
        prepare(conn, &path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_writes_position_files() {
        let po = parse_po(b"1703471974608*35@2#20432:73.2%\n").unwrap();
        assert_eq!(po.stamp.as_deref(), Some("1703471974608"));
        assert_eq!(
            po.place,
            Place::Text {
                chapter: 35,
                split: 2,
                offset: 20432
            }
        );
        assert!((po.percent - 73.2).abs() < 1e-9);
        assert_eq!(format_po(&po), "1703471974608*35@2#20432:73.2%");
        let done = parse_po(b"1703471974608*52@0#9486:100%").unwrap();
        assert_eq!(format_po(&done), "1703471974608*52@0#9486:100%");
        let page = parse_po(b"12:40.5%").unwrap();
        assert_eq!((page.stamp, page.place), (None, Place::Page(12)));
        assert_eq!(
            format_po(&Po {
                stamp: None,
                place: Place::Page(3),
                percent: 99.96
            }),
            "3:100%"
        );
        for bad in [
            &b"x*1@0#0:5%"[..],
            b"1@0#0:5",
            b"1@0#0:150%",
            b"1@x#0:5%",
            b"",
            b"\xff",
        ] {
            assert_eq!(parse_po(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn compares_places() {
        let at = |chapter, split, offset| Place::Text {
            chapter,
            split,
            offset,
        };
        assert!(at(3, 0, 1000).same(at(3, 0, 1040)));
        assert!(!at(3, 0, 1000).same(at(3, 0, 1100)));
        assert!(!at(3, 0, 1000).same(at(4, 0, 1000)));
        assert!(at(3, 1, 10).same(at(3, 0, PART_CHARS + 30)));
        assert!(Place::Page(5).same(at(5, 0, 0)));
        assert_eq!(Place::parse("7@1#20"), Some(at(7, 1, 20)));
        assert_eq!(Place::parse("7"), Some(Place::Page(7)));
        assert_eq!(Place::parse("-1"), None);
        assert_eq!(at(7, 1, 20).encode(), "7@1#20");
    }

    #[test]
    fn book_names_of_position_files() {
        assert_eq!(
            book_file_name("Apps/Books/.Moon+/Cache/Война и мир.epub.po"),
            Some("Война и мир.epub")
        );
        assert_eq!(book_file_name("x.PO"), Some("x"));
        assert_eq!(book_file_name("a/.po"), None);
        assert_eq!(book_file_name("a/book.an"), None);
    }
}

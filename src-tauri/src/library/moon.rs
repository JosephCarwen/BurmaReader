//! Перенос из резервной копии MoonReader (.mrpro; у бесплатной версии — .mrstd): позиции чтения,
//! закладки, выделения с заметками и статистика чтения по дням.
//!
//! Копия — zip-архив: файлы приложения лежат в нём как `<пакет>/N.tag`, а их настоящие пути —
//! строки `<пакет>/_names.list` (строка N — файл N.tag). Нужны два файла:
//! - `shared_prefs/positions10.xml` — позиции: `<string name="путь в нижнем регистре">`, у текста
//!   `глава@часть#смещение:процент%`, у PDF `страница:процент%` (страницы с нуля) и ключ
//!   «путь + pdf» со значением `масштаб#x:y@false*страница`;
//! - `databases/mrbooks.db` (SQLite) — books (название и автор файла), notes (выделения, заметки
//!   и закладки: глава, часть, смещение, цвет ARGB, время в мс, вид) и statistics (строка на день:
//!   `день|мс@слов #процент%`, день — номер дня от 1970-01-01).
//!
//! Книга с телефона ищется в библиотеке по имени исходного файла (formats.source_key — его
//! запоминает импорт), иначе по названию и автору. Главы MoonReader не совпадают с разделами
//! читалки: выделения и закладки переносятся с позицией `moon:глава@часть#смещение` (у PDF —
//! `moon:страница`), место по тексту находит читалка при первом открытии книги
//! (src/reader/imported.ts). Позиция чтения переносится процентом.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use quick_xml::Reader;
use quick_xml::events::Event;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::Serialize;
use zip::ZipArchive;

use super::reading::{self, FINISHED, NewBookmark, NewHighlight, PREFERRED, STARTED_MS};
use super::shelves::{self, ReadStatus};
use super::sort::fold;
use crate::error::{Error, Result};
use crate::formats::Format;
use crate::formats::xml::{attr, local_name, push_ref};
use crate::text;

/// Приставка позиции, место которой ещё не нашла читалка.
pub const UNRESOLVED: &str = "moon:";
/// Место не нашлось (текста нет в книге): читалка больше не ищет.
pub const LOST: &str = "moonx:";
/// Источник перенесённых сессий чтения (reading_sessions.source).
pub const SESSION_SOURCE: &str = "moon";

/// Файл копии больше этого не читается (база MoonReader и на тысячах книг — единицы МБ).
const MAX_PART: u64 = 256 << 20;
/// Знаков на слово с пробелом и знаками препинания: статистика MoonReader считает слова.
const CHARS_PER_WORD_CYRILLIC: f64 = 6.6;
const CHARS_PER_WORD: f64 = 6.0;
/// Слов на страницу PDF (страницы в статистике — из слов).
const WORDS_PER_PAGE: f64 = 300.0;
const DAY_SECS: i64 = 86_400;
const MAX_DAY_MS: i64 = DAY_SECS * 1000;

/// Ключ исходного файла книги (formats.source_key): имя файла без папок, sort::fold.
pub fn source_key(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    Some(fold(name))
}

/// Разобранная копия: файлы книг, по которым в MoonReader что-то есть.
#[derive(Debug, Default)]
pub struct Backup {
    files: Vec<MoonFile>,
}

#[derive(Debug, Default, Clone)]
struct MoonFile {
    /// Путь на телефоне (как в базе MoonReader; ключи позиций — в нижнем регистре).
    path: String,
    title: Option<String>,
    author: Option<String>,
    position: Option<Position>,
    /// Страница из состояния PDF (`…*страница`).
    pdf_page: Option<i64>,
    notes: Vec<Note>,
    /// По дням, по порядку.
    days: Vec<Day>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Position {
    chapter: i64,
    split: i64,
    offset: i64,
    /// 0–1.
    percent: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Note {
    chapter: i64,
    split: i64,
    offset: i64,
    color: i64,
    /// Мс Unix.
    time: i64,
    bookmark: String,
    note: String,
    original: String,
    underline: bool,
    strikethrough: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Day {
    /// Номер дня от 1970-01-01.
    day: i64,
    ms: i64,
    words: i64,
    /// Доля прочитанного к концу дня, 0–1.
    percent: Option<f64>,
}

impl MoonFile {
    fn has_data(&self) -> bool {
        !self.notes.is_empty()
            || !self.days.is_empty()
            || self
                .position
                .is_some_and(|p| p.percent > 0.0 || p.chapter > 0 || p.offset > 0)
            || self.pdf_page.is_some_and(|page| page > 0)
    }

    fn name(&self) -> &str {
        file_name(&self.path)
    }

    fn title(&self) -> String {
        self.title
            .clone()
            .unwrap_or_else(|| stem(self.name()).to_string())
    }

    /// Последнее чтение, секунды Unix: конец последнего дня статистики или последняя заметка.
    fn last_read(&self) -> Option<i64> {
        let day = self
            .days
            .iter()
            .map(|d| session_start(d.day) + d.ms / 1000)
            .max();
        let note = self
            .notes
            .iter()
            .map(|n| n.time.div_euclid(1000))
            .filter(|&t| t > 0)
            .max();
        day.max(note)
    }

    fn read_ms(&self) -> i64 {
        self.days.iter().map(|d| d.ms).sum()
    }

    /// Доля прочитанного сейчас: позиция, иначе последний день статистики.
    fn percent(&self) -> Option<f64> {
        self.position
            .map(|p| p.percent)
            .or_else(|| self.days.iter().rev().find_map(|d| d.percent))
    }

    /// Самая большая доля прочитанного (книгу могли дочитать и вернуться к началу).
    fn best_percent(&self) -> f64 {
        self.days
            .iter()
            .filter_map(|d| d.percent)
            .chain(self.position.map(|p| p.percent))
            .fold(0.0, f64::max)
    }

    fn add_day(&mut self, day: Day) {
        match self.days.iter_mut().find(|d| d.day == day.day) {
            Some(same) => {
                same.ms = (same.ms + day.ms).min(MAX_DAY_MS);
                same.words += day.words;
                same.percent = max_percent(same.percent, day.percent);
            }
            None => self.days.push(day),
        }
    }
}

fn max_percent(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// Начало перенесённой сессии дня: полдень UTC — тот же день в любом часовом поясе до ±11 ч.
fn session_start(day: i64) -> i64 {
    day * DAY_SECS + DAY_SECS / 2
}

impl Backup {
    /// Читает копию MoonReader; MoonBackup — файл не похож на неё.
    pub fn read(path: &Path) -> Result<Self> {
        let parts = read_parts(path)?;
        if parts.database.is_none() && parts.positions.is_none() {
            return Err(Error::MoonBackup(
                "no MoonReader data in the archive".into(),
            ));
        }
        let mut files = Files::default();
        if let Some(bytes) = &parts.database {
            let db = TempDb::write(bytes)?;
            let conn = Connection::open(&db.path)?;
            read_database(&conn, &mut files).map_err(|e| match e {
                Error::Db(e) => Error::MoonBackup(e.to_string()),
                e => e,
            })?;
        }
        if let Some(bytes) = &parts.positions {
            read_positions(bytes, &mut files)?;
        }
        let mut list: Vec<MoonFile> = files.list.into_iter().filter(MoonFile::has_data).collect();
        for file in &mut list {
            file.days.sort_by_key(|d| d.day);
            file.notes
                .sort_by_key(|n| (n.chapter, n.split, n.offset, n.time));
        }
        Ok(Self { files: list })
    }
}

struct Parts {
    database: Option<Vec<u8>>,
    positions: Option<Vec<u8>>,
}

fn read_parts(path: &Path) -> Result<Parts> {
    let mut zip = ZipArchive::new(BufReader::new(File::open(path)?))
        .map_err(|e| Error::MoonBackup(e.to_string()))?;
    let names: Vec<String> = (0..zip.len())
        .map(|i| {
            zip.name_for_index(i)
                .and_then(std::result::Result::ok)
                .map(|n| n.to_string())
                .unwrap_or_default()
        })
        .collect();
    // Настоящий путь файла → его номер в архиве.
    let mut files: Vec<(String, usize)> = Vec::new();
    let list = names
        .iter()
        .position(|n| n == "_names.list" || n.ends_with("/_names.list"));
    if let Some(list) = list {
        let dir = names[list].trim_end_matches("_names.list").to_string();
        let index: HashMap<&str, usize> = names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.as_str(), i))
            .collect();
        let text = String::from_utf8_lossy(&read_entry(&mut zip, list)?).into_owned();
        for (line, real) in text.lines().enumerate() {
            if let Some(&i) = index.get(format!("{dir}{}.tag", line + 1).as_str()) {
                files.push((real.trim().replace('\\', "/"), i));
            }
        }
    } else {
        files = names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), i))
            .collect();
    }
    let find = |suffix: &str| {
        files
            .iter()
            .find(|(p, _)| p.ends_with(suffix))
            .map(|&(_, i)| i)
    };
    let database = find("databases/mrbooks.db");
    // positions10.xml — у нынешних версий; у старых — positions.xml с другим номером.
    let positions = find("shared_prefs/positions10.xml").or_else(|| {
        files
            .iter()
            .filter_map(|(p, i)| {
                let name = p.rsplit_once("shared_prefs/positions")?.1;
                let number = name.strip_suffix(".xml")?;
                let n: u32 = if number.is_empty() {
                    0
                } else {
                    number.parse().ok()?
                };
                Some((n, *i))
            })
            .max()
            .map(|(_, i)| i)
    });
    Ok(Parts {
        database: database.map(|i| read_entry(&mut zip, i)).transpose()?,
        positions: positions.map(|i| read_entry(&mut zip, i)).transpose()?,
    })
}

fn read_entry<R: Read + Seek>(zip: &mut ZipArchive<R>, index: usize) -> Result<Vec<u8>> {
    let entry = zip
        .by_index(index)
        .map_err(|e| Error::MoonBackup(e.to_string()))?;
    if entry.size() > MAX_PART {
        return Err(Error::MoonBackup("file is too large".into()));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
    entry.take(MAX_PART).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Копия базы MoonReader во временной папке (SQLite открывает только файлы); удаляется при Drop.
struct TempDb {
    path: PathBuf,
}

impl TempDb {
    fn write(bytes: &[u8]) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "burmareader-moon-{}-{}.db",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&path, bytes)?;
        Ok(Self { path })
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut path = self.path.clone().into_os_string();
            path.push(suffix);
            let _ = fs::remove_file(PathBuf::from(path));
        }
    }
}

/// Файлы книг по пути без учёта регистра.
#[derive(Default)]
struct Files {
    by_key: HashMap<String, usize>,
    list: Vec<MoonFile>,
}

impl Files {
    fn get(&mut self, path: &str) -> Option<&mut MoonFile> {
        let path = path.trim();
        if path.is_empty() {
            return None;
        }
        let list = &mut self.list;
        let index = *self.by_key.entry(path.to_lowercase()).or_insert_with(|| {
            list.push(MoonFile {
                path: path.to_string(),
                ..MoonFile::default()
            });
            list.len() - 1
        });
        let file = &mut self.list[index];
        // Путь с настоящим регистром букв: ключи позиций записаны в нижнем.
        if file.path != path && file.path == file.path.to_lowercase() {
            file.path = path.to_string();
        }
        Some(file)
    }
}

fn read_database(conn: &Connection, files: &mut Files) -> Result<()> {
    if let Some(sql) = select(conn, "books", &["filename", "book", "author"])? {
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(file) = files.get(&string(r, 0)) {
                file.title = file.title.take().or_else(|| text::non_empty(&string(r, 1)));
                file.author = file
                    .author
                    .take()
                    .or_else(|| text::non_empty(&string(r, 2)));
            }
        }
    }
    let columns = [
        "filename",
        "book",
        "lastChapter",
        "lastSplitIndex",
        "lastPosition",
        "highlightColor",
        "time",
        "bookmark",
        "note",
        "original",
        "underline",
        "strikethrough",
    ];
    if let Some(sql) = select(conn, "notes", &columns)? {
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let Some(file) = files.get(&string(r, 0)) else {
                continue;
            };
            if file.title.is_none() {
                file.title = text::non_empty(&string(r, 1));
            }
            let note = Note {
                chapter: int(r, 2),
                split: int(r, 3),
                offset: int(r, 4),
                color: int(r, 5),
                time: int(r, 6),
                bookmark: string(r, 7),
                note: string(r, 8),
                original: string(r, 9),
                underline: int(r, 10) != 0,
                strikethrough: int(r, 11) != 0,
            };
            let empty = [&note.original, &note.bookmark, &note.note]
                .iter()
                .all(|s| s.trim().is_empty());
            if !empty {
                file.notes.push(note);
            }
        }
    }
    if let Some(sql) = select(conn, "statistics", &["filename", "dates"])? {
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let Some(file) = files.get(&string(r, 0)) else {
                continue;
            };
            for day in string(r, 1).lines().filter_map(parse_day) {
                file.add_day(day);
            }
        }
    }
    Ok(())
}

/// Запрос столбцов таблицы MoonReader: столбца нет (другая версия) — NULL; таблицы нет — None.
fn select(conn: &Connection, table: &str, columns: &[&str]) -> Result<Option<String>> {
    let present: Vec<String> = conn
        .prepare(&format!("PRAGMA table_info(\"{table}\")"))?
        .query_map([], |r| r.get(1))?
        .collect::<rusqlite::Result<_>>()?;
    if present.is_empty() {
        return Ok(None);
    }
    let list = columns
        .iter()
        .map(|c| {
            if present.iter().any(|p| p.eq_ignore_ascii_case(c)) {
                format!("\"{c}\"")
            } else {
                "NULL".to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    Ok(Some(format!("SELECT {list} FROM \"{table}\"")))
}

/// Значение как строка: типы столбцов в базе MoonReader не строгие.
fn string(r: &Row<'_>, i: usize) -> String {
    match r.get_ref(i) {
        Ok(ValueRef::Text(t) | ValueRef::Blob(t)) => String::from_utf8_lossy(t).into_owned(),
        Ok(ValueRef::Integer(n)) => n.to_string(),
        Ok(ValueRef::Real(x)) => x.to_string(),
        _ => String::new(),
    }
}

fn int(r: &Row<'_>, i: usize) -> i64 {
    match r.get_ref(i) {
        Ok(ValueRef::Integer(n)) => n,
        Ok(ValueRef::Real(x)) if x.is_finite() => x as i64,
        Ok(ValueRef::Text(t)) => std::str::from_utf8(t)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0),
        _ => 0,
    }
}

/// Строка статистики: `день|мс@слов #процент%`.
fn parse_day(line: &str) -> Option<Day> {
    let (day, rest) = line.trim().split_once('|')?;
    let (ms, rest) = rest.split_once('@')?;
    let (words, percent) = match rest.split_once('#') {
        Some((words, percent)) => (words, parse_percent(percent)),
        None => (rest, None),
    };
    let day: i64 = day.trim().parse().ok()?;
    let ms: i64 = ms.trim().parse().ok()?;
    (day > 0 && ms > 0).then(|| Day {
        day,
        ms: ms.min(MAX_DAY_MS),
        words: words.trim().parse::<i64>().unwrap_or(0).max(0),
        percent,
    })
}

/// «42.5%» → 0.425.
fn parse_percent(s: &str) -> Option<f64> {
    let value: f64 = s.trim().trim_end_matches('%').trim().parse().ok()?;
    value.is_finite().then(|| (value / 100.0).clamp(0.0, 1.0))
}

/// Позиция текста `глава@часть#смещение:процент%` или страницы PDF `страница:процент%`.
fn parse_position(value: &str) -> Option<Position> {
    let (place, percent) = value.trim().rsplit_once(':')?;
    let percent = parse_percent(percent)?;
    let (chapter, split, offset) = match place.split_once('@') {
        Some((chapter, rest)) => {
            let (split, offset) = rest.split_once('#')?;
            (
                chapter.trim().parse().ok()?,
                split.trim().parse().ok()?,
                offset.trim().parse().ok()?,
            )
        }
        None => (place.trim().parse().ok()?, 0, 0),
    };
    Some(Position {
        chapter,
        split,
        offset,
        percent,
    })
}

/// Страница из состояния PDF: `масштаб#x:y@false*страница`.
fn parse_pdf_page(value: &str) -> Option<i64> {
    let (view, page) = value.trim().rsplit_once('*')?;
    if !view.contains('@') {
        return None;
    }
    page.trim().parse().ok().filter(|&p| p >= 0)
}

fn read_positions(bytes: &[u8], files: &mut Files) -> Result<()> {
    let xml = crate::formats::xml::decode(bytes);
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().check_end_names = false;
    let mut key: Option<String> = None;
    let mut buf = String::new();
    loop {
        let event = reader
            .read_event()
            .map_err(|e| Error::MoonBackup(e.to_string()))?;
        match event {
            Event::Start(e) if local_name(&e) == "string" => {
                key = attr(&e, "name");
                buf.clear();
            }
            Event::Text(t) if key.is_some() => buf.push_str(&t.xml10_content()),
            Event::GeneralRef(r) if key.is_some() => push_ref(&mut buf, &r),
            Event::End(_) => {
                if let Some(key) = key.take() {
                    apply_position(files, &key, &buf);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(())
}

fn apply_position(files: &mut Files, key: &str, value: &str) {
    // Состояние страницы PDF и DJVU: ключ — путь + «pdf».
    if let Some(path) = key.strip_suffix("pdf")
        && let Some(page) = parse_pdf_page(value)
    {
        if let Some(file) = files.get(path) {
            file.pdf_page = Some(page);
        }
        return;
    }
    if let Some(position) = parse_position(value)
        && let Some(file) = files.get(key)
    {
        file.position = Some(position);
    }
}

/// Имя файла из пути на телефоне.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Имя файла без расширения (у .fb2.zip — без обоих).
pub(super) fn stem(name: &str) -> &str {
    for ext in [".fb2.zip", ".fbz"] {
        let cut = name.len().saturating_sub(ext.len());
        if cut > 0 && name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(ext) {
            return &name[..cut];
        }
    }
    name.rsplit_once('.').map_or(name, |(stem, _)| stem).trim()
}

/// Название или имя для сравнения: sort::fold, знаки препинания — пробелы.
pub(super) fn title_key(s: &str) -> String {
    fold(s)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Слова имени автора не короче трёх букв: «Пушкин А. С.» и «Александр Пушкин» совпадут.
pub(super) fn author_words(s: &str) -> Vec<String> {
    title_key(s)
        .split(' ')
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_string)
        .collect()
}

/// Цвет выделения MoonReader (ARGB) → ближайший по оттенку цвет читалки (src/reader/highlights.ts);
/// серые — жёлтый, цвет по умолчанию.
fn color_name(argb: i64) -> &'static str {
    const HUES: [(&str, f64); 5] = [
        ("yellow", 48.0),
        ("green", 133.0),
        ("blue", 209.0),
        ("purple", 261.0),
        ("pink", 334.0),
    ];
    let v = argb as u32;
    let [r, g, b] = [16, 8, 0].map(|shift| f64::from((v >> shift) & 0xff) / 255.0);
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    if delta < 0.1 {
        return "yellow";
    }
    let sector = if max == r {
        (g - b) / delta
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    let hue = (60.0 * sector).rem_euclid(360.0);
    let distance = |h: f64| {
        let d = (h - hue).abs();
        d.min(360.0 - d)
    };
    HUES.iter()
        .min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)))
        .map_or("yellow", |h| h.0)
}

fn style_name(note: &Note) -> &'static str {
    if note.strikethrough {
        "strikethrough"
    } else if note.underline {
        "underline"
    } else {
        "highlight"
    }
}

/// Знаков на слово в книге: по языку, без него — по письму названия.
fn chars_per_word(language: Option<&str>, title: &str) -> f64 {
    const CYRILLIC: [&str; 14] = [
        "ru", "rus", "uk", "ukr", "be", "bel", "bg", "bul", "sr", "srp", "mk", "kk", "ky", "tg",
    ];
    let language = language
        .map(|l| l.trim().to_ascii_lowercase())
        .filter(|l| !l.is_empty());
    let cyrillic = match language {
        Some(l) => CYRILLIC.contains(&l.split(['-', '_']).next().unwrap_or_default()),
        None => title.chars().any(|c| matches!(c, '\u{400}'..='\u{4ff}')),
    };
    if cyrillic {
        CHARS_PER_WORD_CYRILLIC
    } else {
        CHARS_PER_WORD
    }
}

/// Книги библиотеки для сопоставления.
struct Catalog {
    books: Vec<LibraryBook>,
    by_source: HashMap<String, Vec<(usize, Format)>>,
    by_title: HashMap<String, Vec<usize>>,
}

struct LibraryBook {
    id: i64,
    title: String,
    language: Option<String>,
    author_words: Vec<String>,
    /// В порядке reading::PREFERRED.
    formats: Vec<Format>,
}

fn load_catalog(conn: &Connection) -> Result<Catalog> {
    let mut books: Vec<LibraryBook> = conn
        .prepare("SELECT id, title, language FROM books ORDER BY id")?
        .query_map([], |r| {
            Ok(LibraryBook {
                id: r.get(0)?,
                title: r.get(1)?,
                language: r.get(2)?,
                author_words: Vec::new(),
                formats: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let by_id: HashMap<i64, usize> = books.iter().enumerate().map(|(i, b)| (b.id, i)).collect();
    let mut stmt = conn.prepare(
        "SELECT ba.book_id, a.name FROM book_authors ba JOIN authors a ON a.id = ba.author_id",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        if let Some(&i) = by_id.get(&r.get::<_, i64>(0)?) {
            books[i]
                .author_words
                .extend(author_words(&r.get::<_, String>(1)?));
        }
    }
    let mut by_source: HashMap<String, Vec<(usize, Format)>> = HashMap::new();
    let mut stmt = conn.prepare("SELECT book_id, format, source_key FROM formats")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let (Some(&i), Some(format)) = (
            by_id.get(&r.get::<_, i64>(0)?),
            Format::from_code(&r.get::<_, String>(1)?),
        ) else {
            continue;
        };
        books[i].formats.push(format);
        if let Some(key) = r.get::<_, Option<String>>(2)? {
            by_source.entry(key).or_default().push((i, format));
        }
    }
    let mut by_title: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, book) in books.iter_mut().enumerate() {
        book.formats
            .sort_by_key(|f| PREFERRED.iter().position(|p| p == f).unwrap_or(usize::MAX));
        by_title.entry(title_key(&book.title)).or_default().push(i);
    }
    Ok(Catalog {
        books,
        by_source,
        by_title,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MatchedBy {
    File,
    Title,
}

/// Что делать с файлом MoonReader.
struct Planned<'a> {
    file: &'a MoonFile,
    /// Формат файла; None — формат, которого нет в BurmaReader (DJVU, TXT…).
    moon_format: Option<Format>,
    /// Книга библиотеки (номер в Catalog::books).
    book: Option<usize>,
    matched_by: Option<MatchedBy>,
    /// Формат книги, в который переносятся позиция, выделения и закладки.
    target: Option<Format>,
    /// Формат, к которому относится статистика.
    stats: Option<Format>,
}

fn plan<'a>(backup: &'a Backup, catalog: &Catalog) -> Vec<Planned<'a>> {
    backup
        .files
        .iter()
        .map(|file| {
            let moon_format = Format::detect(Path::new(file.name()));
            let found = moon_format.and_then(|format| find_book(catalog, file, format));
            let (target, stats) = match (found, moon_format) {
                (Some((i, _)), Some(format)) => formats_for(&catalog.books[i], format),
                _ => (None, None),
            };
            Planned {
                file,
                moon_format,
                book: found.map(|(i, _)| i),
                matched_by: found.map(|(_, by)| by),
                target,
                stats,
            }
        })
        .collect()
}

/// Книга библиотеки для файла MoonReader: по имени исходного файла, иначе по названию и автору.
fn find_book(catalog: &Catalog, file: &MoonFile, format: Format) -> Option<(usize, MatchedBy)> {
    if let Some(found) = catalog.by_source.get(&fold(file.name())) {
        let best = found
            .iter()
            .find(|(_, f)| *f == format)
            .or_else(|| found.first())?;
        return Some((best.0, MatchedBy::File));
    }
    let candidates = catalog.by_title.get(&title_key(&file.title()))?;
    let words = file.author.as_deref().map(author_words).unwrap_or_default();
    candidates
        .iter()
        .copied()
        .filter(|&i| {
            let book = &catalog.books[i];
            words.is_empty()
                || book.author_words.is_empty()
                || book.author_words.iter().any(|w| words.contains(w))
        })
        // Сначала книга с тем же форматом, потом с форматом того же вида (текст или страницы).
        .min_by_key(|&i| {
            let book = &catalog.books[i];
            let rank = if book.formats.iter().any(|&f| same_file_format(f, format)) {
                0
            } else if book
                .formats
                .iter()
                .any(|f| f.is_paged() == format.is_paged())
            {
                1
            } else {
                2
            };
            (rank, book.id)
        })
        .map(|i| (i, MatchedBy::Title))
}

/// FB2 и FB2 в zip — одна и та же разметка, позиции и выделения подходят.
pub(super) fn same_file_format(a: Format, b: Format) -> bool {
    a == b
        || matches!(
            (a, b),
            (Format::Fb2, Format::Fbz) | (Format::Fbz, Format::Fb2)
        )
}

/// Формат для позиции и выделений (тот же или другой текстовый: место найдётся по тексту) и формат
/// статистики (иначе — формат того же вида или первый).
fn formats_for(book: &LibraryBook, moon: Format) -> (Option<Format>, Option<Format>) {
    let target = book
        .formats
        .iter()
        .copied()
        .find(|&f| same_file_format(f, moon))
        .or_else(|| {
            (!moon.is_paged())
                .then(|| book.formats.iter().copied().find(|f| !f.is_paged()))
                .flatten()
        });
    let stats = target
        .or_else(|| {
            book.formats
                .iter()
                .copied()
                .find(|f| f.is_paged() == moon.is_paged())
        })
        .or_else(|| book.formats.first().copied());
    (target, stats)
}

/// Что найдено в копии: книги с данными, их книги в библиотеке и что перенесётся.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub books: Vec<PreviewBook>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewBook {
    /// Имя файла на телефоне.
    pub file: String,
    pub title: String,
    pub author: Option<String>,
    /// Книга библиотеки; None — не найдена.
    pub book_id: Option<i64>,
    pub library_title: Option<String>,
    /// "file" — по имени файла, "title" — по названию и автору.
    pub matched_by: Option<&'static str>,
    /// Формат книги, в который переносятся позиция и выделения.
    pub format: Option<String>,
    /// Почему переносится не всё: "unsupported_format" (DJVU, TXT…), "not_found" (книги нет
    /// в библиотеке), "stats_only" (у книги нет формата того же вида — только статистика).
    pub problem: Option<&'static str>,
    pub percent: Option<f64>,
    pub highlights: usize,
    /// Из них с заметкой.
    pub notes: usize,
    pub bookmarks: usize,
    pub read_ms: i64,
    /// Последнее чтение, секунды Unix.
    pub last_read: Option<i64>,
}

/// Выделение MoonReader переносится закладкой: в PDF выделений нет (у страниц нет слоя для них);
/// запись без выделенного текста — закладка.
fn is_bookmark(note: &Note, target: Format) -> bool {
    target.is_paged() || note.original.trim().is_empty()
}

pub fn preview(conn: &Connection, backup: &Backup) -> Result<Preview> {
    let catalog = load_catalog(conn)?;
    let mut books: Vec<PreviewBook> = plan(backup, &catalog)
        .into_iter()
        .map(|p| {
            let file = p.file;
            let book = p.book.map(|i| &catalog.books[i]);
            // Без формата для выделений считаются как выделения текста.
            let as_text = p.target.unwrap_or(Format::Epub);
            let marks = |bookmark: bool| {
                file.notes
                    .iter()
                    .filter(move |n| is_bookmark(n, as_text) == bookmark)
            };
            let has_marks =
                !file.notes.is_empty() || file.position.is_some() || file.pdf_page.is_some();
            let problem = if p.moon_format.is_none() {
                Some("unsupported_format")
            } else if book.is_none() {
                Some("not_found")
            } else if p.target.is_none() && has_marks {
                Some("stats_only")
            } else {
                None
            };
            PreviewBook {
                file: file.name().to_string(),
                title: file.title(),
                author: file.author.clone(),
                book_id: book.map(|b| b.id),
                library_title: book.map(|b| b.title.clone()),
                matched_by: p.matched_by.map(|by| match by {
                    MatchedBy::File => "file",
                    MatchedBy::Title => "title",
                }),
                format: p.target.or(p.stats).map(|f| f.code().to_string()),
                problem,
                percent: file.percent(),
                highlights: marks(false).count(),
                notes: marks(false).filter(|n| !n.note.trim().is_empty()).count(),
                bookmarks: marks(true).count(),
                read_ms: file.read_ms(),
                last_read: file.last_read(),
            }
        })
        .collect();
    books.sort_by(|a, b| {
        a.book_id
            .is_none()
            .cmp(&b.book_id.is_none())
            .then(b.last_read.cmp(&a.last_read))
            .then_with(|| a.title.cmp(&b.title))
    });
    Ok(Preview { books })
}

/// Что перенесено.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Книг, в которые что-то перенесено.
    pub books: usize,
    pub positions: usize,
    /// Позиции, которые остались прежними: в BurmaReader книгу читали позже.
    pub kept_positions: usize,
    pub highlights: usize,
    pub bookmarks: usize,
    /// Выделения и закладки, перенесённые раньше.
    pub repeated: usize,
    /// Дней чтения в статистике (по книгам).
    pub days: usize,
    pub statuses: usize,
}

/// Позиция для переноса: самая поздняя из файлов одной книги.
struct NewPosition {
    position: String,
    percent: f64,
    at: Option<i64>,
}

#[derive(Default)]
struct BookTotals {
    ms: i64,
    percent: f64,
    last: Option<i64>,
}

/// Переносит всё, что нашлось для книг библиотеки, одной транзакцией. Повторный перенос той же
/// копии ничего не удваивает: дни статистики заменяются, выделения и закладки узнаются по времени
/// и тексту.
pub fn apply(conn: &mut Connection, backup: &Backup, now: i64) -> Result<Summary> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let catalog = load_catalog(&tx)?;
    let mut summary = Summary::default();
    let mut touched: HashSet<i64> = HashSet::new();
    let mut positions: HashMap<(i64, Format), NewPosition> = HashMap::new();
    let mut days: BTreeMap<(i64, &'static str, i64), Day> = BTreeMap::new();
    let mut cpw: HashMap<i64, f64> = HashMap::new();
    let mut totals: HashMap<i64, BookTotals> = HashMap::new();
    for p in plan(backup, &catalog) {
        let Some(i) = p.book else {
            continue;
        };
        let book = &catalog.books[i];
        let file = p.file;
        let last = file.last_read();
        if let Some(target) = p.target {
            if let Some(new) = moon_position(file, target)
                && positions
                    .get(&(book.id, target))
                    .is_none_or(|old| old.at < last)
            {
                positions.insert((book.id, target), NewPosition { at: last, ..new });
            }
            for note in &file.notes {
                if add_note(&tx, book.id, target, note, now, &mut summary)? {
                    touched.insert(book.id);
                }
            }
        }
        if let Some(format) = p.stats {
            cpw.entry(book.id)
                .or_insert_with(|| chars_per_word(book.language.as_deref(), &book.title));
            for day in &file.days {
                let key = (book.id, format.code(), day.day);
                match days.get_mut(&key) {
                    Some(same) => {
                        same.ms = (same.ms + day.ms).min(MAX_DAY_MS);
                        same.words += day.words;
                        same.percent = max_percent(same.percent, day.percent);
                    }
                    None => {
                        days.insert(key, *day);
                    }
                }
            }
        }
        let t = totals.entry(book.id).or_default();
        t.ms += file.read_ms();
        t.percent = t.percent.max(file.best_percent());
        t.last = t.last.max(last);
    }

    for ((book_id, format), new) in positions {
        let saved: Option<i64> = tx
            .prepare_cached(
                "SELECT updated_at FROM reading_progress WHERE book_id = ?1 AND format = ?2",
            )?
            .query_row(params![book_id, format.code()], |r| r.get(0))
            .optional()?;
        // Свою позицию не трогаем, если в BurmaReader читали в тот же день или позже.
        let ours_newer = match (saved, new.at) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(saved), Some(at)) => saved >= at - at.rem_euclid(DAY_SECS),
        };
        if ours_newer {
            summary.kept_positions += 1;
            continue;
        }
        tx.prepare_cached(
            "INSERT INTO reading_progress (book_id, format, position, percent, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(book_id, format) DO UPDATE SET position = excluded.position,
                 percent = excluded.percent, updated_at = excluded.updated_at",
        )?
        .execute(params![
            book_id,
            format.code(),
            new.position,
            new.percent,
            new.at.unwrap_or(now)
        ])?;
        summary.positions += 1;
        touched.insert(book_id);
    }

    // Начало дня — доля прочитанного к концу предыдущего дня той же книги.
    let mut previous: Option<((i64, &str), f64)> = None;
    for ((book_id, format, day), d) in &days {
        let start = match previous {
            Some((key, end)) if key == (*book_id, *format) => end,
            _ => 0.0,
        };
        let end = d.percent.unwrap_or(start);
        previous = Some(((*book_id, *format), end));
        let (chars, pages) = if Format::from_code(format).is_some_and(Format::is_paged) {
            (0, (d.words as f64 / WORDS_PER_PAGE).round() as i64)
        } else {
            let per_word = cpw.get(book_id).copied().unwrap_or(CHARS_PER_WORD);
            ((d.words as f64 * per_word).round() as i64, 0)
        };
        let started = session_start(*day);
        tx.prepare_cached(
            "DELETE FROM reading_sessions
             WHERE book_id = ?1 AND format = ?2 AND started_at = ?3 AND source = ?4",
        )?
        .execute(params![book_id, format, started, SESSION_SOURCE])?;
        tx.prepare_cached(
            "INSERT INTO reading_sessions (book_id, format, started_at, ended_at, active_ms,
                 start_percent, end_percent, bytes, chars, pages, book_bytes, source)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, 0, ?10)",
        )?
        .execute(params![
            book_id,
            format,
            started,
            started + d.ms / 1000,
            d.ms,
            start,
            end,
            chars,
            pages,
            SESSION_SOURCE
        ])?;
        summary.days += 1;
        touched.insert(*book_id);
    }

    for (book_id, t) in totals {
        let status = if t.percent >= FINISHED {
            ReadStatus::Read
        } else if t.ms >= STARTED_MS || t.percent >= 0.01 {
            ReadStatus::Reading
        } else {
            continue;
        };
        // Статус только повышается: «Прочитано» не становится «Читаю».
        if shelves::status(&tx, book_id)? < status
            && shelves::set_status(&tx, book_id, status, t.last.unwrap_or(now))?
        {
            summary.statuses += 1;
            touched.insert(book_id);
        }
    }
    tx.commit()?;
    summary.books = touched.len();
    Ok(summary)
}

/// Позиция чтения в формате target: у текста — место главы MoonReader (откроется по проценту),
/// у страниц — номер страницы.
fn moon_position(file: &MoonFile, target: Format) -> Option<NewPosition> {
    let percent = file.percent().unwrap_or(0.0);
    let position = if target.is_paged() {
        let page = file.position.map(|p| p.chapter).or(file.pdf_page)?;
        format!("{UNRESOLVED}{page}")
    } else {
        let p = file.position?;
        format!("{UNRESOLVED}{}@{}#{}", p.chapter, p.split, p.offset)
    };
    Some(NewPosition {
        position,
        percent,
        at: None,
    })
}

/// Переносит выделение или закладку; false — уже перенесено раньше.
fn add_note(
    conn: &Connection,
    book_id: i64,
    target: Format,
    note: &Note,
    now: i64,
    summary: &mut Summary,
) -> Result<bool> {
    let created = Some(note.time.div_euclid(1000))
        .filter(|&t| t > 0)
        .unwrap_or(now);
    let place = if target.is_paged() {
        format!("{UNRESOLVED}{}", note.chapter)
    } else {
        format!(
            "{UNRESOLVED}{}@{}#{}",
            note.chapter, note.split, note.offset
        )
    };
    let comment = text::non_empty(&note.note);
    if !is_bookmark(note, target) {
        let Some(highlighted) = reading::paragraphs(&note.original, reading::MAX_HIGHLIGHT) else {
            return Ok(false);
        };
        let repeated = conn
            .prepare_cached(
                "SELECT 1 FROM highlights WHERE book_id = ?1 AND created_at = ?2 AND text = ?3",
            )?
            .exists(params![book_id, created, highlighted])?;
        if repeated {
            summary.repeated += 1;
            return Ok(false);
        }
        reading::add_highlight(
            conn,
            book_id,
            target,
            &NewHighlight {
                position: place,
                percent: 0.0,
                color: color_name(note.color).to_string(),
                style: style_name(note).to_string(),
                text: highlighted,
                note: comment,
                chapter: None,
            },
            created,
        )?;
        summary.highlights += 1;
        return Ok(true);
    }
    // Закладка: начало страницы (или выделенный текст у PDF), заметка — её название.
    let excerpt_source = if note.original.trim().is_empty() {
        &note.bookmark
    } else {
        &note.original
    };
    let excerpt = reading::clip(excerpt_source, reading::MAX_EXCERPT);
    let repeated = conn
        .prepare_cached(
            "SELECT 1 FROM bookmarks WHERE book_id = ?1 AND created_at = ?2 AND excerpt IS ?3",
        )?
        .exists(params![book_id, created, excerpt])?;
    if repeated {
        summary.repeated += 1;
        return Ok(false);
    }
    reading::add_bookmark(
        conn,
        book_id,
        target,
        &NewBookmark {
            position: place,
            percent: 0.0,
            label: comment,
            excerpt,
        },
        created,
    )?;
    summary.bookmarks += 1;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_positions() {
        assert_eq!(
            parse_position("3@0#1520:42.5%"),
            Some(Position {
                chapter: 3,
                split: 0,
                offset: 1520,
                percent: 0.425
            })
        );
        let page = parse_position("12:30%").unwrap();
        assert_eq!((page.chapter, page.offset), (12, 0));
        assert!((page.percent - 0.3).abs() < 1e-9);
        assert_eq!(parse_position("1.27#38.8:842.1@false*12"), None);
        assert_eq!(parse_pdf_page("1.27#38.8:842.1@false*12"), Some(12));
        assert_eq!(parse_pdf_page("12:30%"), None);
    }

    #[test]
    fn parses_statistics_lines() {
        let day = parse_day("20420|1800000@3000 #12.0%").unwrap();
        assert_eq!((day.day, day.ms, day.words), (20420, 1_800_000, 3000));
        assert!((day.percent.unwrap() - 0.12).abs() < 1e-9);
        assert_eq!(parse_day("20420|0@0 #0%"), None, "день без чтения");
        assert_eq!(parse_day("мусор"), None);
        assert!(parse_day("20421|600000@100").unwrap().percent.is_none());
    }

    #[test]
    fn maps_colors_by_hue() {
        assert_eq!(color_name(1_996_532_479), "blue"); // 0x7700AAFF
        assert_eq!(color_name(-3_368_512), "pink"); // 0xFFCC99C0
        assert_eq!(color_name(-16_711_936), "green"); // 0xFF00FF00
        assert_eq!(color_name(0xFFFF_FF00_u32.into()), "yellow");
        assert_eq!(color_name(-7_829_368), "yellow", "серый"); // 0xFF888888
    }

    #[test]
    fn compares_titles_and_authors() {
        assert_eq!(
            title_key("Гарри  Поттер: и Методы — рационального мышления!"),
            "гарри поттер и методы рационального мышления"
        );
        assert_eq!(title_key("Ёжик"), title_key("ежик"));
        assert_eq!(author_words("Пушкин А. С."), vec!["пушкин"]);
        assert_eq!(stem("Книга.fb2.zip"), "Книга");
        assert_eq!(stem("Книга.FBZ"), "Книга");
        assert_eq!(stem("a.b.epub"), "a.b");
        assert_eq!(file_name("/sdcard/Книги/x.epub"), "x.epub");
    }

    #[test]
    fn estimates_characters_per_word() {
        assert!((chars_per_word(Some("ru"), "") - CHARS_PER_WORD_CYRILLIC).abs() < 1e-9);
        assert!((chars_per_word(Some("en-US"), "Война") - CHARS_PER_WORD).abs() < 1e-9);
        assert!((chars_per_word(None, "Война и мир") - CHARS_PER_WORD_CYRILLIC).abs() < 1e-9);
    }
}

//! Перенос из резервной копии MoonReader (tests/fixtures/moonreader.mrpro, её пишет make_fixtures).

use std::sync::atomic::AtomicBool;

use burmareader_lib::error::Error;
use burmareader_lib::formats::Format;
use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::Library;
use burmareader_lib::library::moon::{self, Backup};
use burmareader_lib::library::reading::{self, FoundPlace, PlaceKind};
use burmareader_lib::library::shelves::{self, ReadStatus};
use rusqlite::Connection;

mod common;

struct Quiet;

impl Observer for Quiet {
    fn progress(&mut self, _progress: &Progress) {}
    fn library_changed(&mut self) {}
}

/// Выделение из базы: книга, позиция, цвет, вид, текст, заметка, время создания.
type HighlightRow = (i64, String, String, String, String, Option<String>, i64);
/// Закладка из базы: книга, формат, позиция, название, отрывок.
type BookmarkRow = (i64, String, String, Option<String>, Option<String>);

/// Через 10 дней после последнего дня статистики в копии (день 20426).
const NOW: i64 = 20_436 * 86_400;

fn library() -> (tempfile::TempDir, tempfile::TempDir, Library) {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = Library::open(root.path(), cache.path()).unwrap();
    let src = common::book_folder(&common::LIBRARY_BOOKS);
    let summary = import::run(
        &lib,
        &[src.path().to_path_buf()],
        &AtomicBool::new(false),
        &mut Quiet,
    );
    assert_eq!(summary.progress.added, 7, "{summary:?}");
    (root, cache, lib)
}

fn book_id(conn: &Connection, title: &str) -> i64 {
    conn.query_row("SELECT id FROM books WHERE title = ?1", [title], |r| {
        r.get(0)
    })
    .unwrap()
}

fn backup() -> Backup {
    Backup::read(&common::fixtures().join("moonreader.mrpro")).unwrap()
}

#[test]
fn import_remembers_source_file_name() {
    let (_root, _cache, lib) = library();
    let key: String = lib
        .connect()
        .unwrap()
        .query_row(
            "SELECT f.source_key FROM formats f JOIN books b ON b.id = f.book_id
             WHERE b.title = 'Пикник на обочине'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(key, "fb2_zipped.fb2.zip");
}

#[test]
fn previews_matches_and_problems() {
    let (_root, _cache, lib) = library();
    let preview = lib.read(|c| moon::preview(c, &backup())).unwrap();
    let files: Vec<&str> = preview.books.iter().map(|b| b.file.as_str()).collect();
    assert_eq!(
        preview.books.len(),
        5,
        "только открытая книга не в счёт: {files:?}"
    );
    let book = |name: &str| preview.books.iter().find(|b| b.file == name).unwrap();

    let fbz = book("fb2_zipped.fb2.zip");
    assert_eq!(fbz.matched_by, Some("file"));
    assert_eq!(fbz.format.as_deref(), Some("FBZ"));
    assert_eq!(fbz.library_title.as_deref(), Some("Пикник на обочине"));
    assert_eq!((fbz.highlights, fbz.notes, fbz.bookmarks), (2, 1, 1));
    assert_eq!(fbz.read_ms, 5_400_000);
    assert!((fbz.percent.unwrap() - 0.425).abs() < 1e-9);

    let epub = book("Austen - Pride.epub");
    assert_eq!(epub.matched_by, Some("title"), "по названию и автору");
    assert_eq!(epub.format.as_deref(), Some("EPUB"));
    assert_eq!(epub.highlights, 1);

    let pdf = book("meta.pdf");
    assert_eq!(pdf.matched_by, Some("file"));
    assert_eq!(
        (pdf.highlights, pdf.bookmarks),
        (0, 1),
        "в PDF выделение — закладкой"
    );

    assert_eq!(book("Иванов_Тихий_сад.fb2").problem, Some("not_found"));
    assert_eq!(book("Справочник.djvu").problem, Some("unsupported_format"));
    // Найденные — первыми.
    assert!(preview.books[..3].iter().all(|b| b.book_id.is_some()));
}

#[test]
fn transfers_positions_marks_statistics_and_status() {
    let (_root, _cache, lib) = library();
    let mut conn = lib.connect().unwrap();
    let fbz = book_id(&conn, "Пикник на обочине");
    let epub = book_id(&conn, "Pride and Prejudice");
    let pdf = book_id(&conn, "Тестовый PDF");
    // EPUB читали в BurmaReader после MoonReader: своя позиция остаётся.
    reading::save_progress(&conn, epub, Format::Epub, "epubcfi(/6/2!/4)", 0.3, NOW).unwrap();

    let summary = moon::apply(&mut conn, &backup(), NOW).unwrap();
    assert_eq!(
        summary,
        moon::Summary {
            books: 3,
            positions: 2,
            kept_positions: 1,
            highlights: 3,
            bookmarks: 2,
            repeated: 0,
            days: 5,
            statuses: 3,
        }
    );

    let progress: (String, f64) = conn
        .query_row(
            "SELECT position, percent FROM reading_progress WHERE book_id = ?1 AND format = 'FBZ'",
            [fbz],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(progress.0, "moon:3@0#1520");
    assert!((progress.1 - 0.425).abs() < 1e-9);
    let kept: String = conn
        .query_row(
            "SELECT position FROM reading_progress WHERE book_id = ?1",
            [epub],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kept, "epubcfi(/6/2!/4)");
    let page: String = conn
        .query_row(
            "SELECT position FROM reading_progress WHERE book_id = ?1 AND format = 'PDF'",
            [pdf],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(page, "moon:0");

    let highlights: Vec<HighlightRow> = conn
        .prepare(
            "SELECT book_id, position, color, style, text, note, created_at FROM highlights
             ORDER BY created_at",
        )
        .unwrap()
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(highlights.len(), 3);
    assert_eq!(
        highlights[0],
        (
            fbz,
            "moon:1@0#120".into(),
            "blue".into(),
            "highlight".into(),
            "Текст".into(),
            None,
            1_764_500_000
        )
    );
    assert_eq!(
        (highlights[1].2.as_str(), highlights[1].5.as_deref()),
        ("pink", Some("Запомнить"))
    );
    assert_eq!(
        (
            highlights[2].0,
            highlights[2].2.as_str(),
            highlights[2].3.as_str()
        ),
        (epub, "green", "underline")
    );

    let bookmarks: Vec<BookmarkRow> = conn
        .prepare(
            "SELECT book_id, format, position, label, excerpt FROM bookmarks ORDER BY created_at",
        )
        .unwrap()
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        bookmarks,
        vec![
            (
                fbz,
                "FBZ".into(),
                "moon:2@0#0".into(),
                None,
                Some("Начало второй главы".into())
            ),
            (
                pdf,
                "PDF".into(),
                "moon:0".into(),
                Some("Формула".into()),
                Some("Test PDF".into())
            ),
        ]
    );

    // Дни статистики — сессии: полдень UTC, слова — знаки (кириллица 6,6 на слово, латиница 6),
    // у PDF — страницы (300 слов).
    let sessions: Vec<(String, i64, i64, f64, f64, i64, i64)> = conn
        .prepare(
            "SELECT format, started_at, active_ms, start_percent, end_percent, chars, pages
             FROM reading_sessions WHERE source = 'moon' ORDER BY started_at",
        )
        .unwrap()
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(sessions.len(), 5);
    assert_eq!(
        sessions[0],
        (
            "FBZ".into(),
            20_420 * 86_400 + 43_200,
            1_800_000,
            0.0,
            0.12,
            19_800,
            0
        )
    );
    assert!(
        (sessions[1].3 - 0.12).abs() < 1e-9,
        "начало дня — конец прошлого"
    );
    assert_eq!(sessions[3].5, 7_200, "Pride and Prejudice — английская");
    assert_eq!((sessions[4].0.as_str(), sessions[4].6), ("PDF", 10));

    // Статус: дочитанные — «Прочитано», начатая — «Читаю».
    assert_eq!(shelves::status(&conn, fbz).unwrap(), ReadStatus::Reading);
    assert_eq!(shelves::status(&conn, epub).unwrap(), ReadStatus::Read);
    assert_eq!(shelves::status(&conn, pdf).unwrap(), ReadStatus::Read);

    // Скорость в этой книге — только по своим сессиям; по книгам того же вида — и по перенесённым.
    let speed = reading::speed(&conn, fbz, Format::Fbz, NOW).unwrap();
    assert_eq!((speed.book_ms, speed.book_chars), (0, 0));
    assert_eq!((speed.all_chars, speed.all_ms), (59_400 + 7_200, 6_000_000));
    let read = reading::book_reading(&conn, fbz).unwrap().unwrap();
    assert_eq!(
        (read.own_ms, read.format_ms, read.chars),
        (0, 5_400_000, 59_400)
    );

    // Повторный перенос ничего не удваивает.
    let again = moon::apply(&mut conn, &backup(), NOW).unwrap();
    assert_eq!(
        again,
        moon::Summary {
            books: 3,
            positions: 0,
            kept_positions: 3,
            highlights: 0,
            bookmarks: 0,
            repeated: 5,
            days: 5,
            statuses: 0,
        }
    );
    let counts: (i64, i64, i64) = conn
        .query_row(
            "SELECT (SELECT count(*) FROM highlights), (SELECT count(*) FROM bookmarks),
                    (SELECT count(*) FROM reading_sessions)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(counts, (3, 2, 5));
}

#[test]
fn reader_resolves_imported_places() {
    let (_root, _cache, lib) = library();
    let mut conn = lib.connect().unwrap();
    let fbz = book_id(&conn, "Пикник на обочине");
    moon::apply(&mut conn, &backup(), NOW).unwrap();
    let ids: Vec<i64> = conn
        .prepare("SELECT id FROM highlights WHERE book_id = ?1 ORDER BY created_at")
        .unwrap()
        .query_map([fbz], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let bookmark: i64 = conn
        .query_row("SELECT id FROM bookmarks WHERE book_id = ?1", [fbz], |r| {
            r.get(0)
        })
        .unwrap();
    let places = [
        FoundPlace {
            kind: PlaceKind::Highlight,
            id: ids[0],
            position: Some("fb2v1:epubcfi(/6/2!/4/2,/1:0,/1:5)".into()),
            percent: 0.5,
            chapter: Some("Глава 1".into()),
        },
        FoundPlace {
            kind: PlaceKind::Highlight,
            id: ids[1],
            position: None,
            percent: 0.0,
            chapter: None,
        },
        FoundPlace {
            kind: PlaceKind::Bookmark,
            id: bookmark,
            position: Some("fb2v1:epubcfi(/6/2!/4/2/1:0)".into()),
            percent: 0.25,
            chapter: Some("Глава 2".into()),
        },
    ];
    assert_eq!(
        reading::resolve_imported(&mut conn, fbz, &places).unwrap(),
        3
    );
    let resolved: Vec<(String, f64, Option<String>)> = conn
        .prepare("SELECT position, percent, chapter FROM highlights WHERE book_id = ?1 ORDER BY created_at")
        .unwrap()
        .query_map([fbz], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        resolved,
        vec![
            (
                "fb2v1:epubcfi(/6/2!/4/2,/1:0,/1:5)".into(),
                0.5,
                Some("Глава 1".into())
            ),
            ("moonx:3@0#468".into(), 0.0, None),
        ]
    );
    let label: Option<String> = conn
        .query_row(
            "SELECT label FROM bookmarks WHERE id = ?1",
            [bookmark],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(label.as_deref(), Some("Глава 2"));
    // В списке читалки выделение без места — после найденных, хотя его процент меньше.
    let list: Vec<String> = reading::highlights(&conn, fbz, Format::Fbz)
        .unwrap()
        .into_iter()
        .map(|h| h.position)
        .collect();
    assert_eq!(
        list,
        ["fb2v1:epubcfi(/6/2!/4/2,/1:0,/1:5)", "moonx:3@0#468"]
    );
    // Найденное и потерянное второй раз не записывается.
    assert_eq!(
        reading::resolve_imported(&mut conn, fbz, &places).unwrap(),
        0
    );
}

#[test]
fn rejects_files_that_are_not_backups() {
    for name in ["epub2.epub", "broken.epub"] {
        let err = Backup::read(&common::fixtures().join(name)).unwrap_err();
        assert!(matches!(err, Error::MoonBackup(_)), "{name}: {err:?}");
        assert_eq!(err.code(), "moon_backup");
    }
}

//! Читалка: выбор формата, позиция и закладки, файлы книги по протоколу book://.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use burmareader_lib::book_files::{self, Source};
use burmareader_lib::formats::Format;
use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::Library;
use burmareader_lib::library::queries::{self, Sort};
use burmareader_lib::library::reading::{
    self, HighlightChanges, NewBookmark, NewHighlight, SessionData,
};
use burmareader_lib::open_with;
use burmareader_lib::reader::load_reader_book;
use tauri::http::{Method, StatusCode, header};

struct Quiet;

impl Observer for Quiet {
    fn progress(&mut self, _: &Progress) {}
    fn library_changed(&mut self) {}
}

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

/// Библиотека: EPUB, PDF и одна книга сразу в FB2 и FB2.ZIP.
fn library(root: &Path, cache: &Path) -> Library {
    let lib = Library::open(root, cache).unwrap();
    let src = tempfile::tempdir().unwrap();
    for name in ["epub3.epub", "meta.pdf"] {
        std::fs::copy(fixtures().join(name), src.path().join(name)).unwrap();
    }
    let fb2 = std::fs::read(fixtures().join("fb2_cp1251.fb2")).unwrap();
    std::fs::write(src.path().join("a.fb2"), &fb2).unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(src.path().join("b.fb2.zip")).unwrap());
    zip.start_file("b.fb2", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&fb2).unwrap();
    zip.finish().unwrap();
    let summary = import::run(
        &lib,
        &[src.path().to_path_buf()],
        &AtomicBool::new(false),
        &mut Quiet,
    );
    assert_eq!(summary.progress.failed, 0, "{summary:?}");
    lib
}

fn book_with(lib: &Library, formats: &str) -> i64 {
    lib.read(|c| queries::list_books(c, Sort::default(), "", 0, 100, None, false))
        .unwrap()
        .rows
        .into_iter()
        .find(|r| r.formats == formats)
        .unwrap_or_else(|| panic!("нет книги с форматами {formats}"))
        .id
}

#[test]
fn chooses_format_and_keeps_progress_per_format() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = library(root.path(), cache.path());
    let id = book_with(&lib, "FB2, FBZ");
    let choose = |requested: Option<&str>| lib.read(|c| reading::choose_format(c, id, requested));

    // Не читали — первый по порядку предпочтения.
    assert_eq!(choose(None).unwrap(), Format::Fb2);
    assert_eq!(choose(Some("FBZ")).unwrap(), Format::Fbz);
    assert_eq!(choose(Some("EPUB")).unwrap_err().code(), "not_found");

    let conn = lib.connect().unwrap();
    reading::save_progress(&conn, id, Format::Fbz, "epubcfi(/6/4!/4/2:10)", 0.25, 100).unwrap();
    // Читали FB2.ZIP — он и открывается.
    assert_eq!(choose(None).unwrap(), Format::Fbz);
    reading::save_progress(&conn, id, Format::Fb2, "epubcfi(/6/2!/4)", 0.5, 200).unwrap();
    assert_eq!(choose(None).unwrap(), Format::Fb2);
    // Повторное сохранение заменяет позицию, у второго формата — своя.
    reading::save_progress(&conn, id, Format::Fbz, "epubcfi(/6/8!/4)", 1.7, 300).unwrap();
    let fbz = lib
        .read(|c| reading::progress(c, id, Format::Fbz))
        .unwrap()
        .unwrap();
    assert_eq!(fbz.position, "epubcfi(/6/8!/4)");
    assert!(
        (fbz.percent - 1.0).abs() < f64::EPSILON,
        "доля ограничена 1"
    );
    let fb2 = lib
        .read(|c| reading::progress(c, id, Format::Fb2))
        .unwrap()
        .unwrap();
    assert_eq!(fb2.position, "epubcfi(/6/2!/4)");
    assert!(reading::save_progress(&conn, id, Format::Fb2, " ", 0.1, 400).is_err());
    assert!(reading::save_progress(&conn, id, Format::Fb2, "x", f64::NAN, 400).is_err());
}

#[test]
fn bookmarks_are_sorted_and_removed() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = library(root.path(), cache.path());
    let id = book_with(&lib, "EPUB");
    let conn = lib.connect().unwrap();
    let add = |position: &str, percent: f64, label: Option<&str>| {
        reading::add_bookmark(
            &conn,
            id,
            Format::Epub,
            &NewBookmark {
                position: position.into(),
                percent,
                label: label.map(Into::into),
                excerpt: Some("  Начало   страницы  ".into()),
            },
            42,
        )
        .unwrap()
    };
    let late = add("epubcfi(/6/10!/4)", 0.8, Some("Глава 5"));
    let early = add("epubcfi(/6/4!/4)", 0.1, None);
    assert_eq!(late.excerpt.as_deref(), Some("Начало страницы"));

    let list = lib
        .read(|c| reading::bookmarks(c, id, Format::Epub))
        .unwrap();
    assert_eq!(
        list.iter().map(|b| b.id).collect::<Vec<_>>(),
        [early.id, late.id]
    );
    assert_eq!(list[1].label.as_deref(), Some("Глава 5"));
    // У другого формата своих закладок нет.
    assert!(
        lib.read(|c| reading::bookmarks(c, id, Format::Pdf))
            .unwrap()
            .is_empty()
    );

    assert!(reading::remove_bookmark(&conn, early.id).unwrap());
    assert!(!reading::remove_bookmark(&conn, early.id).unwrap());
    let list = lib
        .read(|c| reading::bookmarks(c, id, Format::Epub))
        .unwrap();
    assert_eq!(list.len(), 1);
}

#[test]
fn highlights_keep_paragraphs_colors_and_notes() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = library(root.path(), cache.path());
    let id = book_with(&lib, "EPUB");
    let conn = lib.connect().unwrap();
    let new = |position: &str, percent: f64, text: &str| NewHighlight {
        position: position.into(),
        percent,
        color: "yellow".into(),
        style: "highlight".into(),
        text: text.into(),
        note: None,
        chapter: Some("  Глава   2 ".into()),
    };
    let late = reading::add_highlight(
        &conn,
        id,
        Format::Epub,
        &new(
            "epubcfi(/6/10!/4/2,/1:0,/1:20)",
            0.6,
            "  Первый   абзац \r\n\n  Второй абзац  ",
        ),
        10,
    )
    .unwrap();
    assert_eq!(late.text, "Первый абзац\nВторой абзац");
    assert_eq!(late.chapter.as_deref(), Some("Глава 2"));
    assert_eq!((late.created_at, late.updated_at), (10, 10));
    let early = reading::add_highlight(
        &conn,
        id,
        Format::Epub,
        &NewHighlight {
            note: Some("\n  заметка \n\n\n вторая строка ".into()),
            ..new("epubcfi(/6/4!/4/2,/1:0,/1:5)", 0.1, "Начало")
        },
        11,
    )
    .unwrap();
    assert_eq!(early.note.as_deref(), Some("заметка\n\n вторая строка"));

    // В порядке чтения; у другого формата своих выделений нет.
    let list = lib
        .read(|c| reading::highlights(c, id, Format::Epub))
        .unwrap();
    assert_eq!(
        list.iter().map(|h| h.id).collect::<Vec<_>>(),
        [early.id, late.id]
    );
    assert!(
        lib.read(|c| reading::highlights(c, id, Format::Pdf))
            .unwrap()
            .is_empty()
    );

    // Меняется только то, что передано; пустая заметка удаляет заметку.
    let changed = reading::update_highlight(
        &conn,
        late.id,
        &HighlightChanges {
            color: Some("green".into()),
            note: Some("Важно".into()),
            ..HighlightChanges::default()
        },
        20,
    )
    .unwrap();
    assert_eq!(
        (
            changed.color.as_str(),
            changed.style.as_str(),
            changed.note.as_deref(),
            changed.updated_at
        ),
        ("green", "highlight", Some("Важно"), 20)
    );
    assert_eq!((changed.text, changed.created_at), (late.text, 10));
    let cleared = reading::update_highlight(
        &conn,
        late.id,
        &HighlightChanges {
            style: Some("underline".into()),
            note: Some("  ".into()),
            ..HighlightChanges::default()
        },
        21,
    )
    .unwrap();
    assert_eq!(
        (cleared.color.as_str(), cleared.style.as_str(), cleared.note),
        ("green", "underline", None)
    );
    let kept = reading::update_highlight(
        &conn,
        early.id,
        &HighlightChanges {
            color: Some("blue".into()),
            ..HighlightChanges::default()
        },
        22,
    )
    .unwrap();
    assert_eq!(kept.note, early.note);

    // Неверные данные не записываются.
    let bad_color = NewHighlight {
        color: "Red; DROP".into(),
        ..new("epubcfi(/6/4!/4)", 0.2, "x")
    };
    let err = reading::add_highlight(&conn, id, Format::Epub, &bad_color, 30).unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    assert!(
        reading::add_highlight(
            &conn,
            id,
            Format::Epub,
            &new("epubcfi(/6/4!/4)", 0.2, " \n "),
            30
        )
        .is_err()
    );
    let empty_style = HighlightChanges {
        style: Some(String::new()),
        ..HighlightChanges::default()
    };
    assert!(reading::update_highlight(&conn, early.id, &empty_style, 30).is_err());

    // Выделения приходят читалке вместе с книгой.
    let book = load_reader_book(&lib, id, Format::Epub).unwrap();
    assert_eq!(book.highlights.len(), 2);

    assert!(reading::remove_highlight(&conn, early.id).unwrap());
    assert!(!reading::remove_highlight(&conn, early.id).unwrap());
    let gone = reading::update_highlight(&conn, early.id, &HighlightChanges::default(), 40);
    assert_eq!(gone.unwrap_err().code(), "not_found");
}

#[test]
fn reader_book_lists_epub_entries() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = library(root.path(), cache.path());
    let id = book_with(&lib, "EPUB");
    let book = load_reader_book(&lib, id, Format::Epub).unwrap();
    assert_eq!(book.format, "EPUB");
    assert_eq!(book.library, lib.id());
    assert!(book.size > 0);
    assert!(book.progress.is_none());
    assert!(
        book.entries
            .iter()
            .any(|e| e.name == "META-INF/container.xml" && e.size > 0)
    );
    let pdf = load_reader_book(&lib, book_with(&lib, "PDF"), Format::Pdf).unwrap();
    assert!(pdf.entries.is_empty());
    assert_eq!(
        load_reader_book(&lib, id, Format::Pdf).unwrap_err().code(),
        "not_found"
    );
}

#[test]
fn serves_book_files() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = library(root.path(), cache.path());
    let get = |path: String, range: Option<&str>| {
        book_files::respond(Source::Library(&lib), &Method::GET, &path, None, range)
    };
    let lib_id = lib.id().to_string();

    let epub = book_with(&lib, "EPUB");
    let file = book_files::format_path(&lib, epub, Format::Epub).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    let whole = get(format!("/{lib_id}/{epub}/EPUB"), None);
    assert_eq!(whole.status(), StatusCode::OK);
    assert_eq!(whole.body(), &bytes);
    assert_eq!(whole.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");

    let part = get(format!("/{lib_id}/{epub}/EPUB"), Some("bytes=10-19"));
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.body(), &bytes[10..20]);
    assert_eq!(
        part.headers()[header::CONTENT_RANGE],
        format!("bytes 10-19/{}", bytes.len()).as_str()
    );
    let beyond = get(
        format!("/{lib_id}/{epub}/EPUB"),
        Some(&format!("bytes={}-", bytes.len())),
    );
    assert_eq!(beyond.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    let container = get(
        format!("/{lib_id}/{epub}/EPUB/META-INF/container.xml"),
        None,
    );
    assert_eq!(container.status(), StatusCode::OK);
    assert!(String::from_utf8_lossy(container.body()).contains("rootfile"));
    assert_eq!(
        get(format!("/{lib_id}/{epub}/EPUB/nope.xhtml"), None).status(),
        StatusCode::NOT_FOUND
    );
    // Другая библиотека (окно читалки пережило смену библиотеки) — книги нет.
    assert_eq!(
        get(format!("/other/{epub}/EPUB"), None).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(format!("/{lib_id}/{epub}/PDF"), None).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get("/garbage".into(), None).status(),
        StatusCode::BAD_REQUEST
    );

    // FB2.ZIP отдаётся распакованным FB2.
    let fb2 = book_with(&lib, "FB2, FBZ");
    let unzipped = get(format!("/{lib_id}/{fb2}/FBZ"), None);
    assert_eq!(unzipped.status(), StatusCode::OK);
    assert_eq!(
        unzipped.body(),
        &std::fs::read(fixtures().join("fb2_cp1251.fb2")).unwrap()
    );

    let preflight = book_files::respond(
        Source::Library(&lib),
        &Method::OPTIONS,
        &format!("/{lib_id}/{epub}/EPUB"),
        None,
        None,
    );
    assert_eq!(preflight.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        preflight.headers()[header::ACCESS_CONTROL_ALLOW_HEADERS],
        "Range"
    );
}

/// EPUB с одним большим файлом XHTML: 40 глав с заголовками h2.
fn big_epub(path: &Path) {
    let mut html = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Большая глава</title></head><body>
"#,
    );
    for ch in 0..40 {
        html.push_str(&format!("<h2 id=\"ch{ch}\">Глава {ch}</h2>\n"));
        for _ in 0..20 {
            html.push_str(&format!("<p>{}</p>\n", "текст ".repeat(60)));
        }
    }
    html.push_str("</body></html>");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let files = [
        ("mimetype", "application/epub+zip".to_string()),
        (
            "META-INF/container.xml",
            r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.to_string(),
        ),
        (
            "OEBPS/content.opf",
            r#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="uid">big-1</dc:identifier><dc:title>Большая глава</dc:title><dc:creator>Автор Тестов</dc:creator><dc:language>ru</dc:language></metadata><manifest><item id="big" href="big.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="big"/></spine></package>"#.to_string(),
        ),
        ("OEBPS/big.xhtml", html),
    ];
    for (name, text) in files {
        zip.start_file(name, stored).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn serves_epub_pieces_and_fb2_sections() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = library(root.path(), cache.path());
    let src = tempfile::tempdir().unwrap();
    big_epub(&src.path().join("big.epub"));
    let summary = import::run(
        &lib,
        &[src.path().to_path_buf()],
        &AtomicBool::new(false),
        &mut Quiet,
    );
    assert_eq!(summary.progress.added, 1, "{summary:?}");
    let lib_id = lib.id().to_string();
    let get = |path: String, query: Option<&str>| {
        book_files::respond(Source::Library(&lib), &Method::GET, &path, query, None)
    };

    // Большой файл EPUB: читалка узнаёт о частях из reader_book и берёт их по одной.
    let big = lib
        .read(|c| queries::list_books(c, Sort::default(), "Большая", 0, 10, None, false))
        .unwrap()
        .rows[0]
        .id;
    let book = load_reader_book(&lib, big, Format::Epub).unwrap();
    assert_eq!(book.splits.len(), 1);
    let split = &book.splits[0];
    assert_eq!(split.name, "OEBPS/big.xhtml");
    assert_eq!(split.info.container, [4], "дети body");
    assert!(split.info.pieces.len() >= 2);
    let path = format!("/{lib_id}/{big}/EPUB/OEBPS/big.xhtml");
    let second = get(path.clone(), Some("piece=1"));
    assert_eq!(second.status(), StatusCode::OK);
    assert_eq!(
        second.headers()[header::CONTENT_TYPE],
        "application/xhtml+xml"
    );
    let text = String::from_utf8_lossy(second.body());
    let first_heading = (split.info.pieces[1].start as usize - 2) / 2 / 21;
    assert!(
        text.contains(&format!("<h2 id=\"ch{first_heading}\">")),
        "{first_heading}"
    );
    assert!(text.contains(r#"<h2 style="display:none!important" id="ch0"/>"#));
    let anchors: std::collections::HashMap<String, usize> =
        serde_json::from_slice(get(path.clone(), Some("anchors")).body()).unwrap();
    assert_eq!(anchors["ch0"], 0);
    assert_eq!(anchors[&format!("ch{first_heading}")], 1);
    assert_eq!(
        get(path.clone(), Some("piece=99")).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(path.clone(), Some("piece=x")).status(),
        StatusCode::BAD_REQUEST
    );
    // Небольшая книга не делится.
    let small = load_reader_book(&lib, book_with(&lib, "EPUB"), Format::Epub).unwrap();
    assert!(small.splits.is_empty());

    // FB2: разделы XHTML от ядра.
    let fb2 = book_with(&lib, "FB2, FBZ");
    let manifest = load_reader_book(&lib, fb2, Format::Fb2)
        .unwrap()
        .fb2
        .unwrap();
    assert!(!manifest.sections.is_empty());
    let section = get(format!("/{lib_id}/{fb2}/FB2/~s/0"), None);
    assert_eq!(section.status(), StatusCode::OK);
    assert!(String::from_utf8_lossy(section.body()).contains("<html xmlns="));
    let past = format!("/{lib_id}/{fb2}/FBZ/~s/{}", manifest.sections.len());
    assert_eq!(get(past, None).status(), StatusCode::NOT_FOUND);
    assert_eq!(
        get(format!("/{lib_id}/{fb2}/FB2/~b/nope"), None).status(),
        StatusCode::NOT_FOUND
    );
}

fn session(
    id: Option<i64>,
    start_ms: i64,
    minutes: i64,
    percents: (f64, f64),
    bytes: i64,
    chars: i64,
    pages: i64,
) -> SessionData {
    SessionData {
        id,
        started_at: start_ms,
        ended_at: start_ms + minutes * 60_000 + 30_000,
        active_ms: minutes * 60_000,
        start_percent: percents.0,
        end_percent: percents.1,
        bytes,
        chars,
        pages,
        book_bytes: 100_000,
    }
}

#[test]
fn records_sessions_speed_and_statistics() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = library(root.path(), cache.path());
    let epub = book_with(&lib, "EPUB");
    let pdf = book_with(&lib, "PDF");
    let fb2 = book_with(&lib, "FB2, FBZ");
    let conn = lib.connect().unwrap();
    // Полдень по UTC: сессии в одно и то же время суток попадают в соседние местные дни.
    let day = 86_400_000_i64;
    let now = 1_764_590_400_000 + 12 * 3_600_000;
    let now_s = now / 1000;
    let save =
        |book: i64, format: Format, s: &SessionData| reading::save_session(&conn, book, format, s);

    let first = save(
        epub,
        Format::Epub,
        &session(None, now - 2 * day, 20, (0.0, 0.2), 20_000, 9_000, 12),
    )
    .unwrap();
    // Продолжение той же сессии — та же запись.
    let again = save(
        epub,
        Format::Epub,
        &session(
            Some(first),
            now - 2 * day,
            30,
            (0.0, 0.3),
            30_000,
            13_500,
            18,
        ),
    )
    .unwrap();
    assert_eq!(first, again);
    save(
        epub,
        Format::Epub,
        &session(None, now - day, 30, (0.3, 0.99), 50_000, 22_000, 30),
    )
    .unwrap();
    save(
        pdf,
        Format::Pdf,
        &session(None, now, 10, (0.0, 0.1), 5_000, 0, 5),
    )
    .unwrap();
    // Номер, которого нет (запись удалили), — новая сессия.
    let fresh = save(
        fb2,
        Format::Fb2,
        &session(Some(9_999), now - 10 * day, 5, (0.0, 0.05), 3_000, 1_500, 2),
    )
    .unwrap();
    assert_ne!(fresh, 9_999);
    assert_eq!(
        save(
            424_242,
            Format::Epub,
            &session(None, now, 1, (0.0, 0.1), 0, 0, 0)
        )
        .unwrap_err()
        .code(),
        "not_found"
    );
    let mut backwards = session(None, now, 1, (0.0, 0.1), 0, 0, 0);
    backwards.ended_at = backwards.started_at - 1;
    assert!(save(epub, Format::Epub, &backwards).is_err());

    // Скорость: эта книга и книги того же вида (текст или PDF).
    let speed = lib
        .read(|c| reading::speed(c, epub, Format::Epub, now_s))
        .unwrap();
    assert_eq!(
        (
            speed.book_bytes,
            speed.book_chars,
            speed.book_pages,
            speed.book_ms
        ),
        (80_000, 35_500, 48, 60 * 60_000)
    );
    assert_eq!((speed.all_chars, speed.all_ms), (37_000, 65 * 60_000));
    let speed = lib
        .read(|c| reading::speed(c, pdf, Format::Pdf, now_s))
        .unwrap();
    assert_eq!(
        (speed.book_pages, speed.all_pages, speed.all_ms),
        (5, 5, 10 * 60_000)
    );

    // Чтение книги для панели подробностей.
    assert_eq!(lib.read(|c| reading::book_reading(c, epub)).unwrap(), None);
    reading::save_progress(&conn, epub, Format::Epub, "epubcfi(/6/4!/4)", 0.99, now_s).unwrap();
    let r = lib
        .read(|c| reading::book_reading(c, epub))
        .unwrap()
        .unwrap();
    assert_eq!(
        (r.sessions, r.ms, r.format.as_str(), r.bytes, r.book_bytes),
        (2, 60 * 60_000, "EPUB", 80_000, 100_000)
    );
    assert!(r.finished);
    assert_eq!(r.first_read, Some((now - 2 * day) / 1000));

    // Статистика за всё время.
    let st = lib.read(|c| reading::stats(c, 0, now_s)).unwrap();
    assert_eq!((st.sessions, st.books, st.finished), (4, 3, 1));
    assert_eq!(
        (st.text_chars, st.text_ms, st.pdf_pages, st.pdf_ms),
        (37_000, 65 * 60_000, 5, 10 * 60_000)
    );
    // Сегодня, вчера и позавчера — серия 3 дня.
    assert_eq!((st.streak, st.best_streak), (3, 3));
    let local_day = |ms: i64| -> String {
        conn.query_row(
            "SELECT date(?1, 'unixepoch', 'localtime')",
            [ms / 1000],
            |r| r.get(0),
        )
        .unwrap()
    };
    let days: Vec<(String, i64)> = st.days.iter().map(|d| (d.day.clone(), d.ms)).collect();
    assert_eq!(
        days,
        vec![
            (local_day(now - 10 * day), 5 * 60_000),
            (local_day(now - 2 * day), 30 * 60_000),
            (local_day(now - day), 30 * 60_000),
            (local_day(now), 10 * 60_000),
        ]
    );
    assert_eq!(
        st.top.iter().map(|b| b.id).collect::<Vec<_>>(),
        vec![epub, pdf, fb2]
    );
    assert!(st.top[0].finished && !st.top[0].authors.is_empty());
    assert_eq!(st.top[0].percent, Some(0.99));

    // За последние полтора дня: вчерашняя и сегодняшняя сессии.
    let st = lib
        .read(|c| reading::stats(c, now_s - 36 * 3600, now_s))
        .unwrap();
    assert_eq!((st.sessions, st.books, st.finished), (2, 2, 1));
    // Через два дня без чтения серия обрывается, лучшая остаётся.
    let later = lib
        .read(|c| reading::stats(c, 0, now_s + 3 * 86_400))
        .unwrap();
    assert_eq!((later.streak, later.best_streak), (0, 3));

    // Время чтения не больше времени сессии.
    let mut long = session(None, now - 20 * day, 1, (0.0, 0.0), 0, 0, 0);
    long.active_ms = 10 * 3_600_000;
    let id = save(fb2, Format::Fb2, &long).unwrap();
    let active: i64 = conn
        .query_row(
            "SELECT active_ms FROM reading_sessions WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(active, 91_000);
}

#[test]
fn finds_opened_files_in_library() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = library(root.path(), cache.path());
    let find = |path: &Path, format: Format| {
        let meta = burmareader_lib::formats::parse_meta(path, format).unwrap();
        lib.read(|c| open_with::find(c, &lib, path, format, &meta))
            .unwrap()
    };
    let epub = fixtures().join("epub3.epub");
    let id = find(&epub, Format::Epub).expect("исходный файл импорта");
    assert!(find(&fixtures().join("meta.pdf"), Format::Pdf).is_some());

    // Файл в папке библиотеки.
    let file = lib
        .read(|c| reading::format_file(c, id, Format::Epub))
        .unwrap()
        .unwrap();
    let inside = lib.book_dir(&file.dir).join(&file.file_name);
    assert_eq!(find(&inside, Format::Epub), Some(id));

    // Та же книга под другим именем — по названию и авторам.
    let other = tempfile::tempdir().unwrap();
    let renamed = other.path().join("другое имя.epub");
    std::fs::copy(&epub, &renamed).unwrap();
    assert_eq!(find(&renamed, Format::Epub), Some(id));

    // Другая книга.
    assert_eq!(find(&fixtures().join("epub2.epub"), Format::Epub), None);
}

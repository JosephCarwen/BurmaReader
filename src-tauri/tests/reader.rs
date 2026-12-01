//! Читалка: выбор формата, позиция и закладки, файлы книги по протоколу book://.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use burmareader_lib::book_files;
use burmareader_lib::formats::Format;
use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::Library;
use burmareader_lib::library::queries::{self, Sort};
use burmareader_lib::library::reading::{self, NewBookmark};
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
        book_files::respond(&lib, &Method::GET, &path, None, range)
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
        &lib,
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
        book_files::respond(&lib, &Method::GET, &path, query, None)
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

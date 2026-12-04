//! Конвертация FB2 ⇄ EPUB: каждый вход — в каждый выход на тестовых книгах; результат открывается
//! нашим же разбором (метаданные, обложка, оглавление и сноски сохраняются); преобразование книг
//! библиотеки добавляет им новый формат.

mod common;

use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use burmareader_lib::convert;
use burmareader_lib::error::Error;
use burmareader_lib::formats::embed::{CoverImage, Metadata};
use burmareader_lib::formats::fb2_html::{self, TocEntry};
use burmareader_lib::formats::{self, Format};
use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::convert as library_convert;
use burmareader_lib::library::queries::{self, Sort};
use burmareader_lib::library::{Library, now, shelves};
use burmareader_lib::text;
use quick_xml::events::Event;

const INPUTS: [(&str, Format); 8] = [
    ("convert.fb2", Format::Fb2),
    ("convert.epub", Format::Epub),
    ("fb2_utf8.fb2", Format::Fb2),
    ("fb2_cp1251.fb2", Format::Fb2),
    ("fb2_zipped.fb2.zip", Format::Fbz),
    ("epub2.epub", Format::Epub),
    ("epub3.epub", Format::Epub),
    ("epub_guide_cover.epub", Format::Epub),
];

fn fixture(name: &str) -> PathBuf {
    common::fixtures().join(name)
}

fn meta() -> Metadata {
    Metadata {
        title: "Новое название".into(),
        authors: vec![("Автор Авторов".into(), "Авторов, Автор".into())],
        series: Some("Серия".into()),
        series_index: Some(3.0),
        tags: vec!["Тег".into()],
        language: Some("ru".into()),
        ..Metadata::default()
    }
}

fn cover() -> CoverImage {
    let img = image::RgbImage::from_pixel(30, 40, image::Rgb([200, 100, 50]));
    let mut png = Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    CoverImage::new(png.into_inner()).unwrap()
}

fn extension(format: Format) -> &'static str {
    match format {
        Format::Epub => "epub",
        Format::Fb2 => "fb2",
        other => panic!("нет выхода {other:?}"),
    }
}

/// Документ — правильный XML: теги закрыты по порядку, сущности только XML.
fn well_formed(name: &str, text: &str) {
    let mut reader = quick_xml::Reader::from_str(text);
    let mut depth = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Start(_)) => depth += 1,
            Ok(Event::End(_)) => depth -= 1,
            Ok(Event::GeneralRef(r)) => {
                let entity: &str = &r;
                let known = r.resolve_char_ref().ok().flatten().is_some()
                    || matches!(entity, "amp" | "lt" | "gt" | "quot" | "apos");
                assert!(known, "{name}: сущность &{entity};");
            }
            Ok(_) => {}
            Err(e) => panic!("{name}: {e} (позиция {})", reader.buffer_position()),
        }
    }
    assert_eq!(depth, 0, "{name}: незакрытые элементы");
}

fn entries(path: &Path) -> Vec<(String, Vec<u8>)> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut file = zip.by_index(i).unwrap();
            let mut data = Vec::new();
            file.read_to_end(&mut data).unwrap();
            (file.name().unwrap().to_string(), data)
        })
        .collect()
}

fn check_file(path: &Path, format: Format) {
    let name = path.display().to_string();
    match format {
        Format::Fb2 => well_formed(&name, &fs::read_to_string(path).unwrap()),
        _ => {
            let files = entries(path);
            assert_eq!(files[0].0, "mimetype", "{name}: mimetype первым");
            assert_eq!(files[0].1, b"application/epub+zip");
            for (file, data) in &files {
                if [".xhtml", ".opf", ".ncx", ".xml"]
                    .iter()
                    .any(|e| file.ends_with(e))
                {
                    well_formed(
                        &format!("{name}/{file}"),
                        std::str::from_utf8(data).unwrap(),
                    );
                }
            }
        }
    }
}

/// Оглавление FB2 так, как его видит читалка: подпись с отступом по уровню.
fn fb2_toc(entries: &[TocEntry], depth: usize, out: &mut Vec<String>) {
    for e in entries {
        out.push(format!("{}{}", "  ".repeat(depth), text::clean(&e.label)));
        fb2_toc(&e.subitems, depth + 1, out);
    }
}

fn fb2_labels(bytes: &[u8]) -> Vec<String> {
    let book = fb2_html::convert(bytes, "b").unwrap();
    let mut out = Vec::new();
    fb2_toc(&book.manifest.toc, 0, &mut out);
    out
}

fn epub_labels(items: &[convert::TocItem], depth: usize, out: &mut Vec<String>) {
    for item in items {
        out.push(format!("{}{}", "  ".repeat(depth), item.label));
        epub_labels(&item.children, depth + 1, out);
    }
}

#[test]
fn converts_every_input_to_every_output() {
    let dir = tempfile::tempdir().unwrap();
    let cover = cover();
    for (name, from) in INPUTS {
        for to in convert::TARGETS {
            if !convert::can_convert(from, to) {
                continue;
            }
            let what = format!("{name} → {to:?}");
            let bytes = convert::convert(&fixture(name), from, to, &meta(), Some(&cover))
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            let path = dir.path().join(format!("{name}.{}", extension(to)));
            fs::write(&path, &bytes).unwrap();
            check_file(&path, to);
            let parsed = formats::parse(&path, to).unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert_eq!(
                parsed.meta.title.as_deref(),
                Some("Новое название"),
                "{what}"
            );
            assert_eq!(
                parsed.meta.authors.first().map(|a| a.name.as_str()),
                Some("Автор Авторов"),
                "{what}"
            );
            assert_eq!(parsed.meta.series.as_deref(), Some("Серия"), "{what}");
            assert_eq!(parsed.meta.language.as_deref(), Some("ru"), "{what}");
            assert_eq!(
                parsed.cover.as_deref(),
                Some(cover.bytes.as_slice()),
                "{what}: обложка"
            );
            // Книгу открывает читалка.
            match to {
                Format::Fb2 => drop(fb2_html::convert(&bytes, "b").unwrap()),
                _ => drop(convert::read(&path, to).unwrap()),
            }
        }
    }
}

#[test]
fn fb2_to_epub_keeps_sections_notes_and_images() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.epub");
    let bytes = convert::convert(
        &fixture("convert.fb2"),
        Format::Fb2,
        Format::Epub,
        &meta(),
        None,
    )
    .unwrap();
    fs::write(&path, bytes).unwrap();
    let book = convert::read(&path, Format::Epub).unwrap();
    let mut labels = Vec::new();
    epub_labels(&book.toc, 0, &mut labels);
    assert_eq!(
        labels,
        [
            "Иван Тестовый Книга для конвертации",
            "Часть первая",
            "  Глава 1 Начало",
            "  Глава 2",
            "Часть вторая",
            "Примечания",
        ]
    );
    let files = entries(&path);
    let file = |name: &str| {
        let (_, data) = files.iter().find(|(n, _)| n == name).unwrap();
        String::from_utf8(data.clone()).unwrap()
    };
    let opf = file("OEBPS/content.opf");
    assert!(
        opf.contains(r#"<itemref idref="part0004" linear="no"/>"#),
        "{opf}"
    );
    assert!(opf.contains(r#"properties="nav""#), "{opf}");
    let text = file("OEBPS/text/part0002.xhtml");
    assert!(
        text.contains(r##"<a class="a" href="part0004.xhtml#n1" epub:type="noteref">[1]</a>"##),
        "{text}"
    );
    assert!(text.contains(r#"<img src="../images/pic.png"/>"#), "{text}");
    let notes = file("OEBPS/text/part0004.xhtml");
    assert!(
        notes.contains(r#"<section class="section" id="n1" epub:type="footnote">"#),
        "{notes}"
    );
    assert!(files.iter().any(|(n, _)| n == "OEBPS/images/pic.png"));
    assert!(file("OEBPS/toc.ncx").contains("<text>Глава 1 Начало</text>"));
}

#[test]
fn fb2_epub_fb2_round_trip_keeps_structure() {
    let dir = tempfile::tempdir().unwrap();
    let epub = dir.path().join("book.epub");
    let original = fs::read(fixture("convert.fb2")).unwrap();
    let bytes = convert::convert(
        &fixture("convert.fb2"),
        Format::Fb2,
        Format::Epub,
        &meta(),
        None,
    )
    .unwrap();
    fs::write(&epub, bytes).unwrap();
    let fb2 = convert::convert(&epub, Format::Epub, Format::Fb2, &meta(), None).unwrap();
    assert_eq!(fb2_labels(&fb2), fb2_labels(&original));
    let text = String::from_utf8(fb2).unwrap();
    for part in [
        "<body>\n<title>\n<p>Иван Тестовый</p>\n<p>Книга для конвертации</p>\n</title>\n<epigraph>\n<p>Эпиграф книги.</p>\n<text-author>Неизвестный</text-author>\n</epigraph>",
        // id остаются только у целей ссылок.
        "<section>\n<title>\n<p>Глава 1</p>\n<p>Начало</p>\n</title>\n<epigraph>\n<p>Эпиграф главы.</p>\n</epigraph>",
        "<p>Первый абзац с <emphasis>курсивом</emphasis>, <strong>жирным</strong> и сноской<a l:href=\"#n1\" type=\"note\">[1]</a>.</p>",
        "<p>Ссылка на <a l:href=\"#ch2\">вторую главу</a> и <a l:href=\"https://example.com/\">сайт</a>.</p>\n<empty-line/>",
        "<poem>\n<title>\n<p>Стихи</p>\n</title>\n<stanza>\n<v>Строка один,</v>\n<v>строка два.</v>\n</stanza>\n<stanza>\n<v>Вторая строфа.</v>\n</stanza>\n<text-author>Поэт</text-author>\n</poem>",
        "<cite>\n<p>Цитата.</p>\n<text-author>Автор цитаты</text-author>\n</cite>",
        "<image l:href=\"#pic.png\"/>\n<subtitle>* * *</subtitle>",
        "<td align=\"right\">1</td>",
        "<section id=\"ch2\">",
        "<body name=\"notes\">\n<title>\n<p>Примечания</p>\n</title>\n<section id=\"n1\">\n<title>\n<p>1</p>\n</title>\n<p>Первая сноска.</p>\n</section>",
        "<p>Вторая сноска.</p>\n<p>Её второй абзац.</p>",
        "<binary id=\"pic.png\" content-type=\"image/png\">",
    ] {
        assert!(text.contains(part), "нет {part:?} в\n{text}");
    }
}

#[test]
fn epub_to_fb2_moves_notes_and_keeps_formatting() {
    let fb2 = convert::convert(
        &fixture("convert.epub"),
        Format::Epub,
        Format::Fb2,
        &meta(),
        None,
    )
    .unwrap();
    assert_eq!(
        fb2_labels(&fb2),
        ["Глава 1", "  Раздел 1.1", "Глава 2", "Примечания"]
    );
    let text = String::from_utf8(fb2).unwrap();
    for part in [
        "Текст <emphasis>курсивом</emphasis>, <strong>жирным</strong> и сноска<a l:href=\"#fn1\" type=\"note\"><sup>1</sup></a>.",
        "<p>Строка один</p>\n<p>строка два</p>\n<image l:href=\"#pic.png\"/>",
        "<cite>\n<p>Цитата.</p>\n</cite>",
        "<section id=\"s1\">\n<title>\n<p>Раздел 1.1</p>\n</title>",
        "Текст раздела &amp; продолжение\u{a0}— с неразрывным пробелом.",
        "<p>• Первый пункт</p>\n<p>• Второй пункт</p>",
        "<p>Ссылка на <a l:href=\"#s1\">раздел 1.1</a> и <a l:href=\"https://example.com/\">сайт</a>.</p>",
        "<tr>\n<th>Ключ</th>\n<th>Значение</th>\n</tr>",
        "<p><code>код \u{a0}с \u{a0}пробелами</code></p>",
        "<body name=\"notes\">\n<title>\n<p>Примечания</p>\n</title>\n<section id=\"fn1\">\n<title>\n<p>1</p>\n</title>\n<p>Текст сноски.</p>\n</section>",
        // Обложки у библиотеки нет — своя обложка книги.
        "<coverpage>",
    ] {
        assert!(text.contains(part), "нет {part:?} в\n{text}");
    }
}

#[test]
fn converts_only_text_formats() {
    let pdf = convert::convert(
        &fixture("meta.pdf"),
        Format::Pdf,
        Format::Epub,
        &meta(),
        None,
    );
    assert!(matches!(pdf, Err(Error::UnsupportedFormat)));
    let same = convert::convert(
        &fixture("convert.epub"),
        Format::Epub,
        Format::Epub,
        &meta(),
        None,
    );
    assert!(matches!(same, Err(Error::UnsupportedFormat)));
}

struct Quiet;

impl Observer for Quiet {
    fn progress(&mut self, _: &Progress) {}
    fn library_changed(&mut self) {}
}

/// Библиотека из книг LIBRARY_BOOKS: три EPUB, два FB2, FB2.ZIP и PDF.
fn library() -> (Library, tempfile::TempDir, tempfile::TempDir) {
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
    (lib, root, cache)
}

fn count(lib: &Library, query: &str) -> i64 {
    lib.read(|c| queries::count_matching(c, query)).unwrap()
}

#[test]
fn library_books_get_new_format_and_keep_old() {
    let (lib, _root, _cache) = library();
    let all = lib
        .read(|c| queries::book_ids(c, Sort::default(), "", 0, 100))
        .unwrap();
    let marks = |lib: &Library| lib.read(|c| shelves::marks(c, &all)).unwrap().convert;
    assert_eq!(marks(&lib), [("EPUB", 3), ("FB2", 4)]);

    // Отменённое задание ничего не добавляет.
    let none =
        library_convert::convert_books(&lib, &all, Format::Epub, now(), &|| true, &mut |_, _| {
            Ok(())
        })
        .unwrap();
    assert_eq!(none.converted, 0);
    assert_eq!(count(&lib, "format:epub"), 3);

    let mut ticks = Vec::new();
    let to_epub = library_convert::convert_books(
        &lib,
        &all,
        Format::Epub,
        now(),
        &|| false,
        &mut |done, total| {
            ticks.push((done, total));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(
        to_epub,
        library_convert::ConvertResult {
            format: "EPUB",
            converted: 3,
            existing: 3,
            unsupported: 1,
            ..Default::default()
        }
    );
    assert_eq!(ticks.first(), Some(&(0, 3)));
    assert_eq!(ticks.last(), Some(&(3, 3)));
    assert_eq!(count(&lib, "format:epub"), 6);
    assert_eq!(count(&lib, "format:fb2"), 2, "исходный формат остаётся");

    let to_fb2 =
        library_convert::convert_books(&lib, &all, Format::Fb2, now(), &|| false, &mut |_, _| {
            Ok(())
        })
        .unwrap();
    assert_eq!(
        (
            to_fb2.converted,
            to_fb2.existing,
            to_fb2.unsupported,
            to_fb2.failed
        ),
        (4, 2, 1, 0)
    );
    assert_eq!(marks(&lib), [("EPUB", 0), ("FB2", 0)]);

    // Новые файлы лежат в папке книги и открываются как книги с метаданными библиотеки.
    for id in &all {
        let details = lib.read(|c| queries::book_details(c, *id)).unwrap();
        let dir = lib.book_dir(&details.path);
        for f in &details.formats {
            let format = Format::from_code(&f.format).unwrap();
            if format == Format::Pdf {
                continue;
            }
            let path = dir.join(&f.file_name);
            let parsed =
                formats::parse(&path, format).unwrap_or_else(|e| panic!("{path:?}: {e:?}"));
            assert_eq!(
                parsed.meta.title.as_deref(),
                Some(details.title.as_str()),
                "{path:?}"
            );
        }
    }
}

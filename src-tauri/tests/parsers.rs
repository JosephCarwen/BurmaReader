//! Разбор тестовых книг из tests/fixtures (пересоздать: cargo run --example make_fixtures).

use std::path::PathBuf;

use burmareader_lib::formats::{self, Author, Format};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn parse(name: &str) -> formats::ParsedBook {
    let path = fixture(name);
    let format = Format::detect(&path).expect("known format");
    formats::parse(&path, format).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn author(name: &str, sort: &str) -> Author {
    Author {
        name: name.into(),
        sort: Some(sort.into()),
    }
}

#[test]
fn epub2_metadata_and_cover() {
    let book = parse("epub2.epub");
    let m = &book.meta;
    assert_eq!(m.title.as_deref(), Some("Капитанская дочка"));
    assert_eq!(
        m.authors,
        vec![author(
            "Александр Сергеевич Пушкин",
            "Пушкин, Александр Сергеевич"
        )]
    );
    assert_eq!(m.tags, vec!["Классика", "Роман"]);
    assert_eq!(
        m.description.as_deref(),
        Some("Береги честь смолоду.\n\nВторой & абзац.")
    );
    assert_eq!(m.publisher.as_deref(), Some("Азбука"));
    assert_eq!(m.language.as_deref(), Some("ru"));
    assert_eq!(m.published.as_deref(), Some("1836-12-22"));
    assert_eq!(m.isbn.as_deref(), Some("9785389010068"));
    assert_eq!(m.series.as_deref(), Some("Повести Пушкина"));
    assert_eq!(m.series_index, Some(2.0));
    assert_eq!(m.rating, Some(4));
    assert!(
        book.cover
            .as_deref()
            .is_some_and(|c| c.starts_with(b"\x89PNG")),
        "PNG cover"
    );
}

#[test]
fn epub3_refines_collections_and_cover_image() {
    let book = parse("epub3.epub");
    let m = &book.meta;
    assert_eq!(m.title.as_deref(), Some("Pride and Prejudice"));
    assert_eq!(
        m.authors,
        vec![author("Jane Austen", "Austen, Jane")],
        "illustrator is not an author"
    );
    assert_eq!(m.series.as_deref(), Some("Classics Collection"));
    assert_eq!(m.series_index, Some(3.0));
    assert_eq!(m.isbn.as_deref(), Some("9780141439518"));
    assert_eq!(m.language.as_deref(), Some("en"));
    assert!(
        book.cover
            .as_deref()
            .is_some_and(|c| c.starts_with(&[0xFF, 0xD8])),
        "JPEG cover"
    );
}

#[test]
fn epub_cover_from_guide_page() {
    let book = parse("epub_guide_cover.epub");
    assert_eq!(book.meta.title.as_deref(), Some("Только guide"));
    assert_eq!(book.meta.authors[0].name, formats::UNKNOWN_AUTHOR);
    assert!(
        book.cover
            .as_deref()
            .is_some_and(|c| c.starts_with(b"\x89PNG"))
    );
}

#[test]
fn fb2_utf8_full_description() {
    let book = parse("fb2_utf8.fb2");
    let m = &book.meta;
    assert_eq!(m.title.as_deref(), Some("Понедельник начинается в субботу"));
    assert_eq!(
        m.authors,
        vec![
            author(
                "Аркадий Натанович Стругацкий",
                "Стругацкий, Аркадий Натанович"
            ),
            author("Борис Стругацкий", "Стругацкий, Борис"),
        ],
        "document-info author is not a book author"
    );
    assert_eq!(m.tags, vec!["Фэнтези", "unknown_code"]);
    assert_eq!(
        m.description.as_deref(),
        Some("Сказка для научных сотрудников\n\nмладшего возраста & старше.")
    );
    assert_eq!(m.published.as_deref(), Some("1965-01-01"));
    assert_eq!(m.language.as_deref(), Some("ru"));
    assert_eq!(m.series.as_deref(), Some("НИИЧАВО"));
    assert_eq!(m.series_index, Some(1.0));
    assert_eq!(m.publisher.as_deref(), Some("Детская литература"));
    assert_eq!(m.isbn.as_deref(), Some("9785170908317"));
    assert!(
        book.cover
            .as_deref()
            .is_some_and(|c| c.starts_with(b"\x89PNG"))
    );
}

#[test]
fn fb2_windows_1251() {
    let book = parse("fb2_cp1251.fb2");
    assert_eq!(book.meta.title.as_deref(), Some("Трудно быть богом"));
    assert_eq!(book.meta.authors[0].name, "Аркадий Стругацкий");
    assert_eq!(book.meta.tags, vec!["Социальная фантастика"]);
    assert!(book.cover.is_none());
}

#[test]
fn fb2_in_zip() {
    let book = parse("fb2_zipped.fb2.zip");
    assert_eq!(book.meta.title.as_deref(), Some("Пикник на обочине"));
    assert_eq!(book.meta.authors[0].name, "Борис Стругацкий");
}

#[test]
fn pdf_info_dictionary() {
    let book = parse("meta.pdf");
    let m = &book.meta;
    assert_eq!(m.title.as_deref(), Some("Тестовый PDF"));
    let names: Vec<&str> = m.authors.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, vec!["Иван Иванов", "Пётр Петров"]);
    assert_eq!(m.tags, vec!["physics", "math"]);
    assert_eq!(m.description.as_deref(), Some("A test document"));
    assert_eq!(m.published.as_deref(), Some("2011-05-03"));
}

#[cfg(windows)]
#[test]
fn pdf_cover_is_rendered_first_page() {
    let book = parse("meta.pdf");
    let cover = book.cover.expect("first page rendered");
    let image = image::load_from_memory(&cover).expect("valid image");
    assert_eq!(image.height(), 600);
}

#[test]
fn broken_file_is_an_error_not_a_panic() {
    let path = fixture("broken.epub");
    let err = formats::parse(&path, Format::Epub).unwrap_err();
    assert_eq!(err.code(), "invalid_book");
}

#[test]
fn mobi6_exth_metadata_and_cover() {
    let book = parse("mobi6.mobi");
    let m = &book.meta;
    assert_eq!(m.title.as_deref(), Some("Зимнее утро"));
    let names: Vec<&str> = m.authors.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["Александр Пушкин", "Иван Петров", "Пётр Иванов"]
    );
    assert_eq!(m.authors[0].sort.as_deref(), Some("Пушкин, Александр"));
    assert_eq!(m.tags, vec!["Поэзия", "Классика", "Русская"]);
    assert_eq!(
        m.description.as_deref(),
        Some("Стихи & проза.\n\nВторой абзац.")
    );
    assert_eq!(m.publisher.as_deref(), Some("Азбука"));
    assert_eq!(m.language.as_deref(), Some("ru"));
    assert_eq!(m.published.as_deref(), Some("1829-11-03"));
    assert_eq!(m.isbn.as_deref(), Some("9785389010068"));
    assert!(
        book.cover
            .as_deref()
            .is_some_and(|c| c.starts_with(b"\x89PNG")),
        "cover is image record 0 (EXTH 201)"
    );
}

#[test]
fn kf8_header_windows_1252_and_thumbnail() {
    let book = parse("kf8.azw3");
    assert_eq!(book.meta.title.as_deref(), Some("Café Society"));
    assert_eq!(book.meta.authors[0].name, "Zoë Smith");
    assert_eq!(
        book.meta.language.as_deref(),
        Some("en"),
        "from MOBI locale"
    );
    assert!(
        book.cover
            .as_deref()
            .is_some_and(|c| c.starts_with(&[0xFF, 0xD8])),
        "thumbnail (EXTH 202) when there is no cover"
    );
}

#[test]
fn mobi_with_drm_and_palm_text_are_rejected() {
    let drm = formats::parse(&fixture("drm.mobi"), Format::Mobi).unwrap_err();
    assert_eq!(drm.code(), "drm");
    let palm = formats::parse(&fixture("palmdoc.prc"), Format::Prc).unwrap_err();
    assert_eq!(palm.code(), "unsupported_format");
}

#[test]
fn cbz_comic_info_and_front_cover() {
    let book = parse("comic.cbz");
    let m = &book.meta;
    assert_eq!(m.title.as_deref(), Some("Ёжик в тумане"));
    assert_eq!(m.series.as_deref(), Some("Сказки"));
    assert_eq!(m.series_index, Some(2.0));
    assert_eq!(m.authors[0].name, "Сергей Козлов");
    assert_eq!(m.tags, vec!["Сказка", "Детям"]);
    assert_eq!(m.published.as_deref(), Some("1975"));
    // Обложка — вторая страница по порядку (2.png), а не первая в архиве (10.jpg).
    assert!(
        book.cover
            .as_deref()
            .is_some_and(|c| c.starts_with(b"\x89PNG"))
    );

    let file = std::fs::File::open(fixture("comic.cbz")).unwrap();
    let zip = zip::ZipArchive::new(file).unwrap();
    let pages: Vec<String> = formats::cbz::pages(&zip)
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(pages, vec!["pages/1.jpg", "pages/2.png", "pages/10.jpg"]);
}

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

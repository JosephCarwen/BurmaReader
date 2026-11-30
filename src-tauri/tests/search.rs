//! Поиск и сортировка на тестовых книгах из tests/fixtures.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::Library;
use burmareader_lib::library::queries::{self, Sort, SortColumn};

struct Quiet;

impl Observer for Quiet {
    fn progress(&mut self, _: &Progress) {}
    fn library_changed(&mut self) {}
}

struct Fixture {
    lib: Library,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

fn library() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = Library::open(root.path(), cache.path()).unwrap();
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures");
    let summary = import::run(&lib, &[fixtures], &AtomicBool::new(false), &mut Quiet);
    assert_eq!(summary.progress.added, 7, "{summary:?}");
    Fixture {
        lib,
        _dirs: (root, cache),
    }
}

fn titles(f: &Fixture, query: &str, sort: Sort) -> Vec<String> {
    f.lib
        .read(|c| queries::list_books(c, sort, query, 0, 100, None, false))
        .unwrap()
        .rows
        .into_iter()
        .map(|r| r.title)
        .collect()
}

fn count(f: &Fixture, query: &str) -> i64 {
    f.lib.read(|c| queries::count_matching(c, query)).unwrap()
}

#[test]
fn search_terms() {
    let f = library();
    let cases: &[(&str, i64)] = &[
        ("", 7),
        ("стругацк", 3),
        ("пикник", 1),
        ("капитан", 1),
        ("стругацкий понедельник", 1),
        ("\"на обочине\"", 1),
        ("author:стругацкий", 3),
        ("author:\"=Борис Стругацкий\"", 2),
        ("автор:\"=борис стругацкий\"", 2),
        ("-author:стругацк", 4),
        ("author:пётр", 1),
        ("петр", 1),
        ("tag:фантаст", 1),
        ("tag:\"=Фэнтези\"", 1),
        ("series:ниич", 1),
        ("-series:ниич", 6),
        ("format:fb2", 2),
        ("format:fb2.zip", 1),
        ("-format:epub", 4),
        ("rating:4", 1),
        ("rating:>=1", 1),
        ("rating:0", 6),
        ("language:ru", 3),
        ("isbn:978-5-389", 1),
        ("title:дочка", 1),
        ("title:стругацкий", 0),
        ("description:береги", 1),
        ("publisher:азбук", 1),
        ("format:pdf tag:math", 1),
        ("ничего-такого-нет", 0),
        ("— …", 7),
    ];
    for (query, expected) in cases {
        assert_eq!(count(&f, query), *expected, "query {query:?}");
    }
}

#[test]
fn sort_orders() {
    let f = library();
    let asc = |column| Sort {
        column,
        descending: false,
    };
    assert_eq!(
        titles(&f, "", asc(SortColumn::Title)),
        vec![
            "Pride and Prejudice",
            "Капитанская дочка",
            "Пикник на обочине",
            "Понедельник начинается в субботу",
            "Тестовый PDF",
            "Только guide",
            "Трудно быть богом",
        ]
    );
    assert_eq!(
        titles(&f, "author:стругацк", asc(SortColumn::Authors)),
        vec![
            "Трудно быть богом",
            "Понедельник начинается в субботу",
            "Пикник на обочине"
        ],
        "Стругацкий, Аркадий < Стругацкий, Аркадий Натанович < Стругацкий, Борис"
    );
    let by_series = titles(&f, "", asc(SortColumn::Series));
    assert_eq!(
        &by_series[..3],
        &[
            "Pride and Prejudice",
            "Понедельник начинается в субботу",
            "Капитанская дочка"
        ]
    );
    let mut desc = titles(
        &f,
        "",
        Sort {
            column: SortColumn::Title,
            descending: true,
        },
    );
    desc.reverse();
    assert_eq!(desc, titles(&f, "", asc(SortColumn::Title)));
}

/// Страницы по курсору (keyset) совпадают со страницами по OFFSET для всех столбцов и направлений.
#[test]
fn keyset_pages_match_offset_pages() {
    let f = library();
    let columns = [
        SortColumn::Title,
        SortColumn::Authors,
        SortColumn::Series,
        SortColumn::Rating,
        SortColumn::Tags,
        SortColumn::Formats,
        SortColumn::Size,
        SortColumn::Added,
        SortColumn::Publisher,
        SortColumn::Published,
        SortColumn::Language,
    ];
    for column in columns {
        for descending in [false, true] {
            let sort = Sort { column, descending };
            let all: Vec<i64> = f
                .lib
                .read(|c| queries::book_ids(c, sort, "", 0, 100))
                .unwrap();
            assert_eq!(all.len(), 7);
            let mut paged = Vec::new();
            let mut cursor = None;
            for page in 0..3 {
                let p = f
                    .lib
                    .read(|c| {
                        queries::list_books(c, sort, "", page * 3, 3, cursor.as_ref(), page == 0)
                    })
                    .unwrap();
                if page == 0 {
                    assert_eq!(p.total, Some(7));
                }
                paged.extend(p.rows.iter().map(|r| r.id));
                cursor = p.next;
            }
            assert_eq!(paged, all, "{column:?} desc={descending}");
        }
    }
}

#[test]
fn ids_respect_search() {
    let f = library();
    let ids = f
        .lib
        .read(|c| queries::book_ids(c, Sort::default(), "author:стругацк", 0, 100))
        .unwrap();
    assert_eq!(ids.len(), 3);
    let page = f
        .lib
        .read(|c| queries::list_books(c, Sort::default(), "author:стругацк", 0, 2, None, true))
        .unwrap();
    assert_eq!(page.total, Some(3));
    assert_eq!(page.rows.len(), 2);
}

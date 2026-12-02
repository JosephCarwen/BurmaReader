//! Импорт тестовых книг во временную библиотеку.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::queries::{self, Sort};
use burmareader_lib::library::{Library, write};

mod common;

#[derive(Default)]
struct Recorder {
    progress_events: usize,
    changed_events: usize,
}

impl Observer for Recorder {
    fn progress(&mut self, _progress: &Progress) {
        self.progress_events += 1;
    }
    fn library_changed(&mut self) {
        self.changed_events += 1;
    }
}

#[test]
fn imports_folder_dedups_and_deletes() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let library_dir = root.path().join("Библиотека");
    let lib = Library::open(&library_dir, cache.path()).unwrap();
    let cancel = AtomicBool::new(false);

    // Первый импорт: 7 книг, broken.epub — ошибка.
    let src = common::book_folder(&[&common::LIBRARY_BOOKS[..], &["broken.epub"]].concat());
    let mut recorder = Recorder::default();
    let summary = import::run(&lib, &[src.path().to_path_buf()], &cancel, &mut recorder);
    let p = &summary.progress;
    assert_eq!(p.total, 8, "{summary:?}");
    assert_eq!(p.processed, 8);
    assert_eq!(p.added, 7, "{summary:?}");
    assert_eq!(p.failed, 1);
    assert_eq!(summary.errors.len(), 1);
    assert!(summary.errors[0].path.ends_with("broken.epub"));
    assert!(recorder.progress_events >= 2 && recorder.changed_events >= 1);

    let total = lib.read(queries::count_books).unwrap();
    assert_eq!(total, 7);

    // Строки таблицы в порядке названия.
    let rows = lib
        .read(|c| queries::list_books(c, Sort::default(), "", 0, 100, None, false))
        .unwrap()
        .rows;
    let titles: Vec<&str> = rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(
        titles.first(),
        Some(&"Pride and Prejudice"),
        "Latin before Cyrillic"
    );
    let pushkin = rows
        .iter()
        .find(|r| r.title == "Капитанская дочка")
        .unwrap();
    assert_eq!(pushkin.authors, "Александр Сергеевич Пушкин");
    assert_eq!(pushkin.series.as_deref(), Some("Повести Пушкина"));
    assert_eq!(pushkin.tags, "Классика, Роман");
    assert_eq!(pushkin.formats, "EPUB");
    assert_eq!(pushkin.cover, Some(1));

    // Файлы и обложки на месте, миниатюра в кэше.
    let details = lib.read(|c| queries::book_details(c, pushkin.id)).unwrap();
    let dir = lib.book_dir(&details.path);
    assert!(
        details
            .path
            .starts_with("Александр Сергеевич Пушкин/Капитанская дочка (")
    );
    assert!(dir.join(&details.formats[0].file_name).is_file());
    assert!(dir.join("cover.png").is_file());
    assert!(lib.thumb_path(pushkin.id).is_file());

    // Повторный импорт: всё — дубликаты, кроме битого файла.
    let again = import::run(
        &lib,
        &[src.path().to_path_buf()],
        &cancel,
        &mut Recorder::default(),
    );
    assert_eq!(again.progress.duplicates, 7, "{again:?}");
    assert_eq!(again.progress.added, 0);
    assert_eq!(lib.read(queries::count_books).unwrap(), 7);

    // Дерево фильтров.
    let tree = lib.read(|c| queries::filter_tree(c, "")).unwrap();
    let authors = tree.iter().find(|c| c.key == "authors").unwrap();
    let boris = authors
        .items
        .iter()
        .find(|i| i.name == "Борис Стругацкий")
        .unwrap();
    assert_eq!(boris.count, 2);
    let formats = tree.iter().find(|c| c.key == "formats").unwrap();
    assert!(
        formats
            .items
            .iter()
            .any(|i| i.name == "FBZ" && i.count == 1)
    );

    // Удаление: книга и её «осиротевшие» серия и автор уходят из базы.
    let mut conn = lib.connect().unwrap();
    let dirs = write::delete_books(&mut conn, &lib, &[pushkin.id]).unwrap();
    assert_eq!(dirs, vec![dir]);
    assert_eq!(lib.read(queries::count_books).unwrap(), 6);
    assert!(!lib.thumb_path(pushkin.id).exists());
    let tree = lib.read(|c| queries::filter_tree(c, "")).unwrap();
    let series = tree.iter().find(|c| c.key == "series").unwrap();
    assert!(!series.items.iter().any(|i| i.name == "Повести Пушкина"));
}

#[test]
fn imports_mobi_azw3_and_cbz() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = Library::open(root.path(), cache.path()).unwrap();
    let src = common::book_folder(&[
        "mobi6.mobi",
        "kf8.azw3",
        "comic.cbz",
        "drm.mobi",
        "palmdoc.prc",
    ]);
    let summary = import::run(
        &lib,
        &[src.path().to_path_buf()],
        &AtomicBool::new(false),
        &mut Recorder::default(),
    );
    assert_eq!(summary.progress.added, 3, "{summary:?}");
    // Книга с DRM и текст Palm без MOBI — свои ошибки, а не «битый файл».
    let mut errors: Vec<(String, &str)> = summary
        .errors
        .iter()
        .map(|e| {
            let name = Path::new(&e.path).file_name().unwrap();
            (name.to_string_lossy().into_owned(), e.code)
        })
        .collect();
    errors.sort();
    assert_eq!(
        errors,
        vec![
            ("drm.mobi".to_string(), "drm"),
            ("palmdoc.prc".to_string(), "unsupported_format"),
        ]
    );

    let rows = lib
        .read(|c| queries::list_books(c, Sort::default(), "", 0, 100, None, false))
        .unwrap()
        .rows;
    let mut books: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| (r.title.as_str(), r.formats.as_str()))
        .collect();
    books.sort();
    assert_eq!(
        books,
        vec![
            ("Café Society", "AZW3"),
            ("Ёжик в тумане", "CBZ"),
            ("Зимнее утро", "MOBI"),
        ]
    );
    // Обложки: у MOBI — из EXTH, у AZW3 — миниатюра, у CBZ — страница FrontCover.
    for row in &rows {
        assert!(row.cover.is_some(), "{}", row.title);
        assert!(lib.thumb_path(row.id).is_file(), "{}", row.title);
        let details = lib.read(|c| queries::book_details(c, row.id)).unwrap();
        let file = lib
            .book_dir(&details.path)
            .join(&details.formats[0].file_name);
        assert!(file.is_file(), "{}", file.display());
    }
    let comic = rows.iter().find(|r| r.formats == "CBZ").unwrap();
    assert_eq!(comic.authors, "Сергей Козлов");
    assert_eq!(comic.series.as_deref(), Some("Сказки"));
}

#[test]
fn refuses_calibre_library() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("metadata.db"), b"calibre").unwrap();
    let err = Library::open(root.path(), cache.path())
        .err()
        .expect("must refuse");
    assert_eq!(err.code(), "calibre_library");
}

#[test]
fn merges_new_format_into_existing_book() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = Library::open(root.path(), cache.path()).unwrap();
    let cancel = AtomicBool::new(false);
    let src = tempfile::tempdir().unwrap();
    // Та же книга в двух форматах: FB2 и FB2.ZIP с одинаковыми названием и автором.
    std::fs::copy(
        common::fixtures().join("fb2_cp1251.fb2"),
        src.path().join("a.fb2"),
    )
    .unwrap();
    let zipped = std::fs::read(common::fixtures().join("fb2_cp1251.fb2")).unwrap();
    {
        use std::io::Write;
        let mut zip =
            zip::ZipWriter::new(std::fs::File::create(src.path().join("b.fb2.zip")).unwrap());
        zip.start_file("b.fb2", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&zipped).unwrap();
        zip.finish().unwrap();
    }
    let summary = import::run(
        &lib,
        &[src.path().to_path_buf()],
        &cancel,
        &mut Recorder::default(),
    );
    assert_eq!(
        (summary.progress.added, summary.progress.merged),
        (1, 1),
        "{summary:?}"
    );
    let rows = lib
        .read(|c| queries::list_books(c, Sort::default(), "", 0, 10, None, false))
        .unwrap()
        .rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].formats, "FB2, FBZ");
}

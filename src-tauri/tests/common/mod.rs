//! Общее для тестов библиотеки: тестовые книги из tests/fixtures.

#![allow(dead_code)]

use std::path::PathBuf;

pub fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

/// Семь книг, на которых построены проверки библиотеки (импорт, поиск, редактор, свои столбцы).
/// Остальные файлы в fixtures — для разбора форматов: с ними изменились бы числа и порядок книг.
pub const LIBRARY_BOOKS: [&str; 7] = [
    "epub2.epub",
    "epub3.epub",
    "epub_guide_cover.epub",
    "fb2_cp1251.fb2",
    "fb2_utf8.fb2",
    "fb2_zipped.fb2.zip",
    "meta.pdf",
];

/// Временная папка с копиями тестовых книг: импорт папки, как при перетаскивании.
pub fn book_folder(names: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in names {
        std::fs::copy(fixtures().join(name), dir.path().join(name)).unwrap();
    }
    dir
}

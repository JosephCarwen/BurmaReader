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

/// Строки сервера для телефона, как их передаёт интерфейс.
pub fn server_labels() -> burmareader_lib::server::Labels {
    let s = |v: &str| v.to_string();
    burmareader_lib::server::Labels {
        language: s("ru"),
        catalog: s("Библиотека"),
        new_books: s("Новые книги"),
        reading: s("Читаю"),
        all_books: s("Все книги"),
        authors: s("Авторы"),
        series: s("Серии"),
        tags: s("Теги"),
        shelves: s("Полки"),
        search: s("Поиск"),
        search_description: s("Поиск книг"),
        search_results: s("Поиск: {query}"),
        books_count: s("Книг: {count}"),
        search_placeholder: s("Название, автор"),
        search_button: s("Найти"),
        nothing: s("Ничего не найдено"),
        previous: s("Назад"),
        next: s("Дальше"),
        page: s("Страница {page} из {pages}"),
    }
}

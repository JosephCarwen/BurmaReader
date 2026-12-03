//! Замер переноса из MoonReader: разбор резервной копии и сопоставление её книг с библиотекой
//! (библиотека не меняется).
//!
//! cargo run --release --example bench_moon -- <копия.mrpro> <папка библиотеки>

use std::path::PathBuf;
use std::time::Instant;

use burmareader_lib::library::Library;
use burmareader_lib::library::moon::{self, Backup};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let backup_path = PathBuf::from(args.next().ok_or("нужен путь к копии .mrpro")?);
    let library = PathBuf::from(args.next().ok_or("нужна папка библиотеки")?);
    let cache = tempfile::tempdir()?;
    let lib = Library::open(&library, cache.path())?;

    let started = Instant::now();
    let backup = Backup::read(&backup_path)?;
    let read = started.elapsed();
    let started = Instant::now();
    let preview = moon::preview(&lib.connect()?, &backup)?;
    let matched = started.elapsed();

    let books = &preview.books;
    let found = books.iter().filter(|b| b.book_id.is_some()).count();
    let count = |problem: &str| books.iter().filter(|b| b.problem == Some(problem)).count();
    let highlights: usize = books.iter().map(|b| b.highlights).sum();
    let bookmarks: usize = books.iter().map(|b| b.bookmarks).sum();
    let hours = books.iter().map(|b| b.read_ms).sum::<i64>() as f64 / 3_600_000.0;
    println!("разбор копии: {read:.1?}, сопоставление: {matched:.1?}");
    println!(
        "книг с данными: {}, найдено в библиотеке: {found}, нет в библиотеке: {}, \
         формат не поддерживается: {}, только статистика: {}",
        books.len(),
        count("not_found"),
        count("unsupported_format"),
        count("stats_only")
    );
    println!("выделений: {highlights}, закладок: {bookmarks}, чтения: {hours:.1} ч");
    Ok(())
}

//! Время ответа сервера для телефона на готовой библиотеке:
//!
//!     cargo run --release --example bench_server -- <папка библиотеки> [повторов]
//!
//! Запросы идут по TCP к серверу на 127.0.0.1, как от телефона: время — от подключения до
//! последнего байта ответа. Каталог OPDS, страница, обложки и файлы берутся из самой библиотеки;
//! синхронизация позиций MoonReader (WebDAV) пишет в копию базы во временной папке.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use burmareader_lib::error::Result;
use burmareader_lib::formats::Format;
use burmareader_lib::library::{Library, now, reading};
use burmareader_lib::server::{Config, Host, Labels, Server};

/// Позиций MoonReader в папке синхронизации.
const POSITIONS: usize = 200;

struct BenchHost(Arc<Library>);

impl Host for BenchHost {
    fn library(&self) -> Result<Arc<Library>> {
        Ok(self.0.clone())
    }

    fn reading_changed(&self, _book_id: i64, _status_changed: bool) {}
}

fn labels() -> Labels {
    let s = |v: &str| v.to_string();
    Labels {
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

fn start(lib: Arc<Library>) -> std::io::Result<Server> {
    let config = Config {
        password: None,
        labels: Arc::new(labels()),
    };
    let addr: SocketAddr = "127.0.0.1:0".parse().expect("address");
    Server::start(addr, config, Arc::new(BenchHost(lib)))
}

/// Запрос с отдельным подключением: код ответа и тело.
fn request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> (u16, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).expect("connect");
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).expect("write");
    stream.write_all(body).expect("write");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read");
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("response head");
    let status = std::str::from_utf8(&raw[9..12])
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (status, raw.split_off(split + 4))
}

/// Процентное кодирование сегмента пути или значения параметра.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

/// Медиана и максимум.
fn stats(mut samples: Vec<f64>) -> (f64, f64) {
    samples.sort_by(f64::total_cmp);
    (samples[samples.len() / 2], samples[samples.len() - 1])
}

fn row(name: &str, (med, max): (f64, f64), size: usize) {
    println!(
        "  {name:<40} {med:>7.2} / {max:>7.2}   {:>6} КБ",
        size.div_ceil(1024)
    );
}

/// GET: прогрев, затем повторы.
fn get(addr: SocketAddr, name: &str, path: &str, runs: usize) -> Vec<u8> {
    let (status, body) = request(addr, "GET", path, &[], b"");
    assert_eq!(status, 200, "{path}");
    let samples = (0..runs)
        .map(|_| {
            let start = Instant::now();
            let (status, _) = request(addr, "GET", path, &[], b"");
            assert_eq!(status, 200, "{path}");
            ms(start)
        })
        .collect();
    row(name, stats(samples), body.len());
    body
}

/// Первый адрес с этим началом в ответе.
fn first_href(body: &[u8], prefix: &str) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    let start = text.find(&format!("href=\"{prefix}"))? + "href=\"".len();
    let end = text[start..].find('"')? + start;
    Some(text[start..end].replace("&amp;", "&"))
}

fn top(conn: &rusqlite::Connection, sql: &str) -> rusqlite::Result<i64> {
    conn.query_row(sql, [], |r| r.get(0))
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(
        args.get(1)
            .ok_or("usage: bench_server <library dir> [runs]")?,
    );
    let runs: usize = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(20);
    // Миниатюры — из кэша библиотеки для замеров (gen_library), если он есть.
    let own_cache = PathBuf::from(format!("{}-cache", dir.display()));
    let cache = if own_cache.is_dir() {
        own_cache
    } else {
        std::env::temp_dir().join("burmareader-bench-server")
    };
    let lib = Arc::new(Library::open(&dir, &cache)?);
    let conn = lib.connect()?;
    let total = top(&conn, "SELECT count(*) FROM books")?;
    let server = start(lib.clone())?;
    let addr = server.local_addr();
    println!("книг: {total}, повторов: {runs}; мс: медиана / максимум, размер ответа");

    println!("\nкаталог OPDS:");
    get(addr, "корень", "/opds", runs);
    get(addr, "новые книги, стр. 1", "/opds/new", runs);
    let deep = (total / 50).max(1);
    get(
        addr,
        &format!("все книги, стр. {deep}"),
        &format!("/opds/all?page={deep}"),
        runs,
    );
    get(addr, "читаю", "/opds/reading", runs);
    let authors = get(addr, "авторы (буквы)", "/opds/authors", runs);
    if let Some(href) = first_href(&authors, "/opds/authors?letter=") {
        get(addr, "авторы на первую букву", &href, runs);
    }
    let author = top(
        &conn,
        "SELECT author_id FROM book_authors GROUP BY author_id ORDER BY count(*) DESC LIMIT 1",
    )?;
    get(
        addr,
        "книги автора (самого плодовитого)",
        &format!("/opds/author/{author}"),
        runs,
    );
    get(addr, "серии (буквы)", "/opds/series", runs);
    let series = top(
        &conn,
        "SELECT series_id FROM books WHERE series_id IS NOT NULL
         GROUP BY series_id ORDER BY count(*) DESC LIMIT 1",
    )?;
    get(addr, "книги серии", &format!("/opds/series/{series}"), runs);
    get(addr, "теги", "/opds/tags", runs);
    let tag = top(
        &conn,
        "SELECT tag_id FROM book_tags GROUP BY tag_id ORDER BY count(*) DESC LIMIT 1",
    )?;
    get(
        addr,
        "книги тега (самого частого), стр. 1",
        &format!("/opds/tag/{tag}"),
        runs,
    );
    for q in ["север", "author:иван", "tag:драконы rating:>=4"] {
        get(
            addr,
            &format!("поиск «{q}»"),
            &format!("/opds/search?q={}", encode(q)),
            runs,
        );
    }

    println!("\nстраница для браузера:");
    get(addr, "новые книги", "/", runs);
    get(addr, "по названию, стр. 100", "/?sort=title&page=100", runs);
    get(
        addr,
        "поиск «север»",
        &format!("/?q={}", encode("север")),
        runs,
    );

    println!("\nфайлы:");
    let (book, file_name): (i64, String) = conn.query_row(
        "SELECT f.book_id, f.file_name FROM formats f JOIN covers c ON c.book_id = f.book_id
         WHERE f.format = 'EPUB' ORDER BY f.book_id LIMIT 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    get(addr, "миниатюра", &format!("/thumb/{book}"), runs);
    get(addr, "обложка", &format!("/cover/{book}"), runs);
    get(
        addr,
        "книга EPUB",
        &format!("/book/{book}/EPUB/{}", encode(&file_name)),
        runs,
    );
    server.stop();

    println!("\nсинхронизация позиций MoonReader ({POSITIONS} книг, копия базы):");
    let copy = tempfile::tempdir()?;
    let start_copy = Instant::now();
    let target = copy.path().join("burmareader.db");
    conn.execute("VACUUM INTO ?1", [&*target.to_string_lossy()])?;
    println!(
        "  (копия базы: {:.1} с)",
        start_copy.elapsed().as_secs_f64()
    );
    let copy_lib = Arc::new(Library::open(copy.path(), &copy.path().join("cache"))?);
    let copy_conn = copy_lib.connect()?;
    let server = start(copy_lib.clone())?;
    let addr = server.local_addr();
    let books: Vec<(i64, String)> = copy_conn
        .prepare("SELECT book_id, file_name FROM formats WHERE format = 'EPUB' ORDER BY book_id LIMIT ?1")?
        .query_map([POSITIONS as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let folder = "/dav/Apps/Books/.Moon+/Cache";
    let (status, _) = request(addr, "MKCOL", folder, &[], b"");
    assert_eq!(status, 201, "MKCOL");
    let po = |name: &str| format!("{folder}/{}", encode(&format!("{name}.po")));
    let position = |i: usize| format!("1703471974608*{}@0#{}:{}.0%", i % 7 + 1, i * 10, i % 90 + 5);

    // Первая позиция книги с телефона: книга ищется по имени файла, позиция сохраняется.
    let mut samples = Vec::new();
    for (i, (_, name)) in books.iter().enumerate() {
        let start = Instant::now();
        let (status, _) = request(addr, "PUT", &po(name), &[], position(i).as_bytes());
        samples.push(ms(start));
        assert_eq!(status, 201, "{name}");
    }
    row("PUT новой позиции", stats(samples), 0);
    // Новое место той же книги.
    let mut samples = Vec::new();
    for (i, (_, name)) in books.iter().enumerate() {
        let start = Instant::now();
        let (status, _) = request(addr, "PUT", &po(name), &[], position(i + 3).as_bytes());
        samples.push(ms(start));
        assert_eq!(status, 204, "{name}");
    }
    row("PUT другого места", stats(samples), 0);
    // Телефон прислал то же место: файл не переписывается.
    let mut samples = Vec::new();
    for (i, (_, name)) in books.iter().enumerate() {
        let start = Instant::now();
        let (status, _) = request(addr, "PUT", &po(name), &[], position(i + 3).as_bytes());
        samples.push(ms(start));
        assert_eq!(status, 204, "{name}");
    }
    row("PUT того же места", stats(samples), 0);

    // На компьютере читали половину книг: при обращении телефона их файлы переписываются.
    let later = now() + 60;
    for (i, (id, _)) in books.iter().enumerate().step_by(2) {
        let moon = format!("{}@0#{}", i % 7 + 2, i);
        reading::save_progress_moon(
            &copy_conn,
            *id,
            Format::Epub,
            "epubcfi(/6/8!/4/2/1:0)",
            0.5,
            Some(&moon),
            later,
        )?;
    }
    let start = Instant::now();
    let (status, listing) = request(
        addr,
        "PROPFIND",
        &format!("{folder}/"),
        &[("Depth", "1")],
        b"",
    );
    assert_eq!(status, 207, "PROPFIND");
    let first = ms(start);
    println!(
        "  {:<40} {first:>7.2}             {:>6} КБ",
        format!("PROPFIND папки, {} позиций новее", POSITIONS.div_ceil(2)),
        listing.len().div_ceil(1024)
    );
    let samples = (0..runs)
        .map(|_| {
            let start = Instant::now();
            let (status, _) = request(
                addr,
                "PROPFIND",
                &format!("{folder}/"),
                &[("Depth", "1")],
                b"",
            );
            assert_eq!(status, 207, "PROPFIND");
            ms(start)
        })
        .collect();
    row("PROPFIND папки", stats(samples), listing.len());
    get(addr, "GET позиции", &po(&books[0].1), runs);
    server.stop();
    Ok(())
}

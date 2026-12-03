//! Сервер для телефона: каталог OPDS, страница, скачивание, пароль и синхронизация позиций
//! MoonReader через WebDAV — настоящими запросами по TCP к серверу на 127.0.0.1.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use burmareader_lib::error::Result;
use burmareader_lib::formats::Format;
use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::shelves::{self, ReadStatus};
use burmareader_lib::library::{Library, reading};
use burmareader_lib::server::{Config, Host, Labels, Server};
use rusqlite::Connection;

mod common;

struct Quiet;

impl Observer for Quiet {
    fn progress(&mut self, _progress: &Progress) {}
    fn library_changed(&mut self) {}
}

struct TestHost {
    lib: Arc<Library>,
    changed: Mutex<Vec<(i64, bool)>>,
}

impl Host for TestHost {
    fn library(&self) -> Result<Arc<Library>> {
        Ok(self.lib.clone())
    }

    fn reading_changed(&self, book_id: i64, status_changed: bool) {
        self.changed.lock().unwrap().push((book_id, status_changed));
    }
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

struct Fixture {
    _root: tempfile::TempDir,
    _cache: tempfile::TempDir,
    host: Arc<TestHost>,
    server: Server,
}

impl Fixture {
    fn new(password: Option<&str>) -> Self {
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
        let host = Arc::new(TestHost {
            lib: Arc::new(lib),
            changed: Mutex::new(Vec::new()),
        });
        let config = Config {
            password: password.map(str::to_string),
            labels: Arc::new(labels()),
        };
        let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let server = Server::start(addr, config, host.clone()).unwrap();
        Self {
            _root: root,
            _cache: cache,
            host,
            server,
        }
    }

    fn conn(&self) -> Connection {
        self.host.lib.connect().unwrap()
    }

    fn get(&self, path: &str) -> Reply {
        self.send("GET", path, &[], b"")
    }

    fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Reply {
        let addr = self.server.local_addr();
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
            body.len()
        );
        for (name, value) in headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body).unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("response head");
        let head = String::from_utf8(raw[..split].to_vec()).unwrap();
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .unwrap()
            .split(' ')
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
            .collect();
        Reply {
            status,
            headers,
            body: raw[split + 4..].to_vec(),
        }
    }
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn text(&self) -> String {
        String::from_utf8(self.body.clone()).unwrap()
    }
}

/// XML разбирается без ошибок; возвращает текст.
fn well_formed(reply: &Reply) -> String {
    let text = reply.text();
    let mut reader = quick_xml::Reader::from_str(&text);
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("{e}: {text}"),
        }
    }
    text
}

/// Значения атрибута href у ссылок с этим rel.
fn hrefs(xml: &str, rel: &str) -> Vec<String> {
    let marker = format!("rel=\"{rel}\" href=\"");
    xml.match_indices(&marker)
        .map(|(i, _)| {
            let rest = &xml[i + marker.len()..];
            rest[..rest.find('"').unwrap()].replace("&amp;", "&")
        })
        .collect()
}

fn book_with(conn: &Connection, format: &str) -> (i64, String, String) {
    conn.query_row(
        "SELECT b.id, b.title, f.file_name FROM books b JOIN formats f ON f.book_id = b.id
         WHERE f.format = ?1 ORDER BY b.id LIMIT 1",
        [format],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .unwrap()
}

fn progress(conn: &Connection, book: i64, format: &str) -> Option<(String, f64, Option<String>)> {
    conn.query_row(
        "SELECT position, percent, moon FROM reading_progress WHERE book_id = ?1 AND format = ?2",
        rusqlite::params![book, format],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .ok()
}

#[test]
fn opds_catalog_lists_and_serves_books() {
    let f = Fixture::new(None);
    let root = f.get("/opds");
    assert_eq!(root.status, 200);
    assert!(
        root.header("content-type")
            .unwrap()
            .starts_with("application/atom+xml")
    );
    let xml = well_formed(&root);
    let sections = hrefs(&xml, "subsection");
    for href in ["/opds/new", "/opds/all", "/opds/authors"] {
        assert!(sections.iter().any(|s| s == href), "{href}: {xml}");
    }

    let new = well_formed(&f.get("/opds/new"));
    assert_eq!(new.matches("<entry>").count(), 7, "{new}");
    assert!(new.contains("<opensearch:totalResults>7</opensearch:totalResults>"));
    let downloads = hrefs(&new, "http://opds-spec.org/acquisition");
    assert_eq!(downloads.len(), 7);

    // Файл книги — байт в байт, с именем файла из библиотеки.
    let conn = f.conn();
    let (id, _, file_name) = book_with(&conn, "EPUB");
    let href = downloads
        .iter()
        .find(|h| h.starts_with(&format!("/book/{id}/EPUB/")))
        .unwrap();
    let file = f.get(href);
    assert_eq!(file.status, 200);
    assert_eq!(file.header("content-type"), Some("application/epub+zip"));
    assert!(
        file.header("content-disposition")
            .unwrap()
            .contains("filename*=UTF-8''")
    );
    let dir: String = conn
        .query_row("SELECT path FROM books WHERE id = ?1", [id], |r| r.get(0))
        .unwrap();
    let original = std::fs::read(f.host.lib.book_dir(&dir).join(&file_name)).unwrap();
    assert_eq!(file.body, original);
    assert_eq!(f.get(&format!("/book/{id}/PDF/x.pdf")).status, 404);

    // Обложка и миниатюра.
    let covers = hrefs(&new, "http://opds-spec.org/image/thumbnail");
    assert!(!covers.is_empty());
    let thumb = f.get(&covers[0]);
    assert_eq!(
        (thumb.status, thumb.header("content-type")),
        (200, Some("image/webp"))
    );
    let cover = f.get(&hrefs(&new, "http://opds-spec.org/image")[0]);
    assert_eq!(cover.status, 200);
    assert!(cover.header("content-type").unwrap().starts_with("image/"));

    // Авторы — список, затем книги автора.
    let authors = well_formed(&f.get("/opds/authors"));
    let first = hrefs(&authors, "subsection")
        .into_iter()
        .find(|h| h.starts_with("/opds/author/"))
        .unwrap();
    let books = well_formed(&f.get(&first));
    assert!(books.matches("<entry>").count() >= 1);

    // Поиск — тот же синтаксис, что в строке поиска.
    let (_, title, _) = book_with(&conn, "PDF");
    let word = title.split_whitespace().next().unwrap();
    let found = well_formed(&f.get(&format!(
        "/opds/search?q={}",
        burmareader_lib::server::http::encode_param(word)
    )));
    assert!(
        found.contains(&format!("<title>{title}</title>")),
        "{found}"
    );
    let opensearch = f.get("/opds/opensearch.xml");
    assert!(well_formed(&opensearch).contains(&format!(
        "http://{}/opds/search?q={{searchTerms}}",
        f.server.local_addr()
    )));
    assert_eq!(f.get("/opds/author/999999").status, 404);
}

#[test]
fn web_page_lists_and_searches() {
    let f = Fixture::new(None);
    let page = f.get("/");
    assert_eq!(page.status, 200);
    let html = page.text();
    assert!(html.contains("Книг: 7"), "{html}");
    assert_eq!(html.matches("<li>").count(), 7);
    let (_, title, _) = book_with(&f.conn(), "FB2");
    let found = f
        .get(&format!(
            "/?q={}",
            burmareader_lib::server::http::encode_param(&title)
        ))
        .text();
    assert!(found.contains(&title), "{found}");
    assert_eq!(f.send("POST", "/", &[], b"x").status, 405);
}

#[test]
fn password_protects_everything() {
    let f = Fixture::new(Some("секрет"));
    let denied = f.get("/opds");
    assert_eq!(denied.status, 401);
    assert!(
        denied
            .header("www-authenticate")
            .unwrap()
            .starts_with("Basic")
    );
    use base64::Engine;
    let auth = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode("moon:секрет")
    );
    assert_eq!(
        f.send("GET", "/opds", &[("Authorization", &auth)], b"")
            .status,
        200
    );
    assert_eq!(
        f.send(
            "PROPFIND",
            "/dav/",
            &[("Authorization", &auth), ("Depth", "1")],
            b""
        )
        .status,
        207
    );
    // Новый пароль действует сразу, без перезапуска.
    f.server.configure(Config {
        password: None,
        labels: Arc::new(labels()),
    });
    assert_eq!(f.get("/opds").status, 200);
}

const CACHE: &str = "/dav/Apps/Books/.Moon+/Cache";

#[test]
fn webdav_folder_keeps_files() {
    let f = Fixture::new(None);
    let options = f.send("OPTIONS", "/dav/", &[], b"");
    assert_eq!((options.status, options.header("dav")), (200, Some("1")));
    assert_eq!(f.send("MKCOL", "/dav/Apps", &[], b"").status, 201);
    assert_eq!(f.send("MKCOL", "/dav/Apps", &[], b"").status, 405);
    // «Заметки: «1».an»: в именах файлов телефона бывают знаки, запрещённые в Windows.
    let name = "/dav/Apps/Books/.Moon+/Cache/%D0%97%D0%B0%D0%BC%D0%B5%D1%82%D0%BA%D0%B8%3A%20%C2%AB1%C2%BB.an";
    let put = f.send("PUT", name, &[], b"data");
    assert_eq!(put.status, 201);
    let etag = put.header("etag").unwrap().to_string();
    let listing = well_formed(&f.send(
        "PROPFIND",
        "/dav/Apps/Books/.Moon+/Cache/",
        &[("Depth", "1")],
        b"",
    ));
    assert!(
        listing.contains("<D:href>/dav/Apps/Books/.Moon%2B/Cache/</D:href>"),
        "{listing}"
    );
    assert!(
        listing.contains("<D:displayname>Заметки: «1».an</D:displayname>"),
        "{listing}"
    );
    assert!(listing.contains("<D:getcontentlength>4</D:getcontentlength>"));
    let got = f.get(name);
    assert_eq!((got.status, got.body.as_slice()), (200, &b"data"[..]));
    assert_eq!(
        f.send("GET", name, &[("If-None-Match", &etag)], b"").status,
        304
    );
    assert_eq!(
        f.send("PUT", name, &[("If-Match", "\"other\"")], b"new")
            .status,
        412
    );
    let moved = f.send(
        "MOVE",
        name,
        &[(
            "Destination",
            &format!("http://{}{CACHE}/b.an", f.server.local_addr()),
        )],
        b"",
    );
    assert_eq!(moved.status, 201);
    assert_eq!(f.get(name).status, 404);
    assert_eq!(f.get(&format!("{CACHE}/b.an")).body, b"data");
    assert_eq!(f.send("DELETE", "/dav/Apps", &[], b"").status, 204);
    assert_eq!(
        f.send("PROPFIND", "/dav/Apps", &[("Depth", "0")], b"")
            .status,
        404
    );
    // Адрес без /dav/: MoonReader пишет прямо в /Apps/….
    assert_eq!(f.send("PUT", "/Apps/x.po", &[], b"1").status, 201);
    assert_eq!(f.get("/dav/Apps/x.po").body, b"1");
    assert_eq!(f.send("PROPFIND", "/", &[("Depth", "1")], b"").status, 207);
}

#[test]
fn moonreader_positions_sync_both_ways() {
    let f = Fixture::new(None);
    let conn = f.conn();
    let (id, _, _) = book_with(&conn, "EPUB");
    let source: String = conn
        .query_row(
            "SELECT source_key FROM formats WHERE book_id = ?1 AND format = 'EPUB'",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    let po = format!(
        "{CACHE}/{}.po",
        burmareader_lib::server::http::encode_segment(&source)
    );

    // Телефон → библиотека: место в главе и процент, статус «Читаю».
    assert_eq!(
        f.send("PUT", &po, &[], b"1703471974608*2@0#150:42.5%")
            .status,
        201
    );
    let (position, percent, moon) = progress(&conn, id, "EPUB").unwrap();
    assert_eq!(position, "moon:2@0#150");
    assert!((percent - 0.425).abs() < 1e-9);
    assert_eq!(moon.as_deref(), Some("2@0#150"));
    assert_eq!(shelves::status(&conn, id).unwrap(), ReadStatus::Reading);
    assert_eq!(*f.host.changed.lock().unwrap(), [(id, true)]);
    // Файл позиции у себя телефон читает как есть.
    assert_eq!(f.get(&po).body, b"1703471974608*2@0#150:42.5%");

    // Тот же файл ещё раз — ничего не меняется.
    assert_eq!(
        f.send("PUT", &po, &[], b"1703471974608*2@0#150:42.5%")
            .status,
        204
    );
    assert_eq!(f.host.changed.lock().unwrap().len(), 1);

    // Библиотека → телефон: позиция читалки позже файла — файл переписан, метка та же.
    let later = burmareader_lib::library::now() + 60;
    reading::save_progress_moon(
        &conn,
        id,
        Format::Epub,
        "epubcfi(/6/8!/4/2)",
        0.5,
        Some("3@0#10"),
        later,
    )
    .unwrap();
    assert_eq!(f.get(&po).text(), "1703471974608*3@0#10:50.0%");
    let listing = well_formed(&f.send("PROPFIND", &format!("{CACHE}/"), &[("Depth", "1")], b""));
    assert!(listing.contains(".po</D:href>"), "{listing}");
    // Телефон вернул ту же позицию — это не новое чтение.
    assert_eq!(
        f.send("PUT", &po, &[], b"1703471974608*3@0#12:50.0%")
            .status,
        204
    );
    assert_eq!(f.host.changed.lock().unwrap().len(), 1);
    assert_eq!(progress(&conn, id, "EPUB").unwrap().0, "epubcfi(/6/8!/4/2)");

    // Дочитал на телефоне — «Прочитано».
    assert_eq!(
        f.send("PUT", &po, &[], b"1703471974608*9@0#40:100%").status,
        204
    );
    assert_eq!(shelves::status(&conn, id).unwrap(), ReadStatus::Read);
    assert_eq!(f.host.changed.lock().unwrap().last(), Some(&(id, true)));
}

#[test]
fn position_files_find_books_by_name() {
    let f = Fixture::new(None);
    let conn = f.conn();

    // Книга, скачанная из каталога: имя файла в библиотеке.
    let (epub, _, file_name) = book_with(&conn, "EPUB");
    let po = format!(
        "{CACHE}/{}.po",
        burmareader_lib::server::http::encode_segment(&file_name)
    );
    reading::save_progress_moon(
        &conn,
        epub,
        Format::Epub,
        "epubcfi(/6/4!/4/2)",
        0.2,
        Some("1@0#5"),
        1_000,
    )
    .unwrap();
    // Файла ещё нет, а позиция в библиотеке есть: телефон получит её.
    assert_eq!(f.get(&po).text(), "1000000*1@0#5:20.0%");

    // Другой формат той же книги (FB2 в библиотеке, EPUB на телефоне): только процент.
    let (fbz, title, _) = book_with(&conn, "FBZ");
    let other = format!(
        "{CACHE}/{}.po",
        burmareader_lib::server::http::encode_segment(&format!("{title}.epub"))
    );
    assert_eq!(f.send("PUT", &other, &[], b"5*3@0#7:61.0%").status, 201);
    let (position, percent, moon) = progress(&conn, fbz, "FBZ").unwrap();
    assert_eq!((position.as_str(), moon), ("moon:", None));
    assert!((percent - 0.61).abs() < 1e-9);
    // Позиция без места в книге в файл телефона не пишется.
    assert_eq!(f.get(&other).text(), "5*3@0#7:61.0%");

    // Неизвестная книга — просто файл.
    assert_eq!(
        f.send(
            "PUT",
            &format!("{CACHE}/nothing.epub.po"),
            &[],
            b"1*0@0#0:1.0%"
        )
        .status,
        201
    );
    assert_eq!(f.host.changed.lock().unwrap().len(), 1);
}

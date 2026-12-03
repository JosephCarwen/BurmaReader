//! Метаданные из интернета без интернета: источник «свой каталог OPDS» ищет в нашем же
//! сервере для телефона на 127.0.0.1 (остальные источники выключены).

use std::net::SocketAddr;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use burmareader_lib::error::Result;
use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::Library;
use burmareader_lib::online::{Candidate, Event, OnlineSettings, Query, Service, Source};
use burmareader_lib::server::{Config, Host, Server};
use rusqlite::Connection;

mod common;

struct Quiet;

impl Observer for Quiet {
    fn progress(&mut self, _progress: &Progress) {}
    fn library_changed(&mut self) {}
}

struct TestHost(Arc<Library>);

impl Host for TestHost {
    fn library(&self) -> Result<Arc<Library>> {
        Ok(self.0.clone())
    }

    fn reading_changed(&self, _book_id: i64, _status_changed: bool) {}
}

struct Fixture {
    _root: tempfile::TempDir,
    _cache: tempfile::TempDir,
    lib: Arc<Library>,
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
        let lib = Arc::new(lib);
        let config = Config {
            password: password.map(str::to_string),
            labels: Arc::new(common::server_labels()),
        };
        let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let server = Server::start(addr, config, Arc::new(TestHost(lib.clone()))).unwrap();
        Self {
            _root: root,
            _cache: cache,
            lib,
            server,
        }
    }

    fn conn(&self) -> Connection {
        self.lib.connect().unwrap()
    }

    /// Только свой каталог, по адресу (userinfo — логин и пароль).
    fn settings(&self, userinfo: &str) -> OnlineSettings {
        OnlineSettings {
            disabled: ["fantlab", "google", "openLibrary"]
                .map(String::from)
                .to_vec(),
            opds_url: format!("http://{userinfo}{}/opds", self.server.local_addr()),
        }
    }
}

/// Книга с обложкой: название и первый автор.
fn book_with_cover(conn: &Connection) -> (String, String) {
    conn.query_row(
        "SELECT b.title, a.name FROM books b
         JOIN covers c ON c.book_id = b.id
         JOIN book_authors ba ON ba.book_id = b.id AND ba.position = 0
         JOIN authors a ON a.id = ba.author_id
         ORDER BY b.id LIMIT 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap()
}

/// События поиска до конца.
fn search(service: &Service, settings: &OnlineSettings, query: Query) -> (u64, Vec<Event>) {
    let (tx, rx) = mpsc::channel();
    let started = service.start(settings, query, move |event| {
        let _ = tx.send(event);
    });
    assert_eq!(started.sources, [Source::Opds]);
    let mut events = Vec::new();
    loop {
        let event = rx
            .recv_timeout(Duration::from_secs(30))
            .expect("поиск не закончился");
        if matches!(event, Event::Done) {
            break;
        }
        events.push(event);
    }
    (started.id, events)
}

fn found(events: Vec<Event>) -> (Option<String>, Vec<Candidate>) {
    match events.as_slice() {
        [Event::Found { .. }] => match events.into_iter().next() {
            Some(Event::Found {
                source,
                name,
                candidates,
            }) => {
                assert_eq!(source, Source::Opds);
                (name, candidates)
            }
            _ => unreachable!(),
        },
        _ => panic!("ожидался один ответ каталога: {events:?}"),
    }
}

#[test]
fn finds_books_and_covers_in_own_catalog() {
    let f = Fixture::new(None);
    let (title, author) = book_with_cover(&f.conn());
    let service = Service::default();
    let query = Query {
        title: title.clone(),
        authors: vec![author.clone()],
        isbn: None,
    };
    let (id, events) = search(&service, &f.settings(""), query);
    let (name, candidates) = found(events);
    assert_eq!(name.as_deref(), Some("Библиотека"));
    let best = candidates.first().expect("книга не нашлась");
    assert_eq!(best.title, title);
    assert!(best.authors.contains(&author), "{best:?}");
    assert!(best.has_cover, "{best:?}");
    assert!(best.url.is_none() || best.url.as_deref().unwrap().starts_with("http://"));

    // Обложку скачивает ядро; второй раз — из памяти.
    let image = service.cover(id, best.key).unwrap();
    assert!(image.mime.starts_with("image/"));
    assert!(image.bytes.len() > 100);
    let again = service.cover(id, best.key).unwrap();
    assert!(Arc::ptr_eq(&image, &again));
    assert!(service.cover(id, 9999).is_err());

    // Закрытый поиск свои обложки забывает.
    service.close(id);
    assert!(service.cover(id, best.key).is_err());
}

#[test]
fn nothing_found_is_not_an_error() {
    let f = Fixture::new(None);
    let service = Service::default();
    let query = Query {
        title: "Нет такой книги ни в одной библиотеке".into(),
        authors: Vec::new(),
        isbn: None,
    };
    let (_, events) = search(&service, &f.settings(""), query);
    let (_, candidates) = found(events);
    assert!(candidates.is_empty(), "{candidates:?}");
}

#[test]
fn catalog_with_password() {
    let f = Fixture::new(Some("секрет"));
    let (title, author) = book_with_cover(&f.conn());
    let service = Service::default();
    let query = || Query {
        title: title.clone(),
        authors: vec![author.clone()],
        isbn: None,
    };

    // Логин и пароль — в адресе каталога (пароль в процентной записи).
    let (_, events) = search(
        &service,
        &f.settings("moon:%D1%81%D0%B5%D0%BA%D1%80%D0%B5%D1%82@"),
        query(),
    );
    let (_, candidates) = found(events);
    assert_eq!(
        candidates.first().map(|c| c.title.as_str()),
        Some(title.as_str())
    );

    // Без пароля — понятная ошибка.
    let (_, events) = search(&service, &f.settings(""), query());
    match events.as_slice() {
        [Event::Failed { source, error }] => {
            assert_eq!(*source, Source::Opds);
            assert_eq!(error.code(), "access_denied");
        }
        _ => panic!("ожидалась ошибка: {events:?}"),
    }
}

//! Сервер для телефона: каталог OPDS (opds.rs), страница для браузера (web.rs), файлы книг и
//! обложек (files.rs) и папка WebDAV для синхронизации позиций с MoonReader (dav.rs).
//!
//! Работает, только когда включён в настройках (service.rs), и принимает соединения
//! только из домашней сети (http::is_local_network). Пароль HTTP Basic — по галочке, имя
//! пользователя любое. У сервера своё соединение с базой: запросы телефона не ждут списков
//! интерфейса, а интерфейс — их.

mod dav;
mod files;
pub mod http;
mod opds;
pub mod service;
mod web;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use base64::Engine;
use rusqlite::Connection;
use serde::Deserialize;

use crate::error::Result;
use crate::library::Library;
use http::{Request, Response};

/// Что серверу нужно от программы (в тестах — своё).
pub trait Host: Send + Sync + 'static {
    /// Открытая библиотека.
    fn library(&self) -> Result<Arc<Library>>;
    /// С телефона пришла позиция книги (status_changed — изменился и статус чтения).
    fn reading_changed(&self, book_id: i64, status_changed: bool);
}

/// Строки для телефона (каталог и страница) — из интерфейса (src/lib/i18n), на его языке.
/// В шаблонах — {count}, {query}, {page}, {pages}.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Labels {
    pub language: String,
    pub catalog: String,
    pub new_books: String,
    pub reading: String,
    pub all_books: String,
    pub authors: String,
    pub series: String,
    pub tags: String,
    pub shelves: String,
    pub search: String,
    pub search_description: String,
    pub search_results: String,
    pub books_count: String,
    pub search_placeholder: String,
    pub search_button: String,
    pub nothing: String,
    pub previous: String,
    pub next: String,
    pub page: String,
}

/// Подставляет значения в шаблон строки: {имя} → значение.
pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (name, value) in values {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

#[derive(Clone)]
pub struct Config {
    /// Пароль HTTP Basic (None — без пароля).
    pub password: Option<String>,
    pub labels: Arc<Labels>,
}

/// Неверный пароль — ответ после паузы: подбирать его долго.
const WRONG_PASSWORD_DELAY: Duration = Duration::from_secs(1);

struct Context {
    config: RwLock<Config>,
    host: Arc<dyn Host>,
    /// Соединение с базой текущей библиотеки (id библиотеки и соединение).
    conn: Mutex<Option<(String, Connection)>>,
}

impl Context {
    fn with_conn<T>(
        &self,
        lib: &Library,
        f: impl FnOnce(&mut Connection) -> Result<T>,
    ) -> Result<T> {
        let mut slot = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let fresh = match slot.take() {
            Some((id, conn)) if id == lib.id() => (id, conn),
            _ => (lib.id().to_string(), lib.connect()?),
        };
        let (_, conn) = slot.insert(fresh);
        f(conn)
    }
}

pub struct Server {
    listener: http::Listener,
    context: Arc<Context>,
}

impl Server {
    /// Начинает принимать соединения на addr.
    pub fn start(addr: SocketAddr, config: Config, host: Arc<dyn Host>) -> std::io::Result<Self> {
        let context = Arc::new(Context {
            config: RwLock::new(config),
            host,
            conn: Mutex::new(None),
        });
        let handler = {
            let context = context.clone();
            Arc::new(move |req: Request| handle(&context, req))
        };
        let options = http::Options {
            max_body: crate::library::dav::MAX_FILE,
            allow: http::is_local_network,
        };
        let listener = http::serve(addr, options, handler)?;
        Ok(Self { listener, context })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.listener.local_addr()
    }

    /// Новый пароль и строки — сразу для всех соединений.
    pub fn configure(&self, config: Config) {
        *self
            .context
            .config
            .write()
            .unwrap_or_else(PoisonError::into_inner) = config;
    }

    pub fn stop(self) {
        self.listener.stop();
    }
}

/// Пароль из заголовка Authorization (Basic, имя любое) совпадает.
fn authorized(header: &str, password: &str) -> bool {
    let Some(encoded) = header
        .strip_prefix("Basic ")
        .or_else(|| header.strip_prefix("basic "))
    else {
        return false;
    };
    let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(encoded.trim()) else {
        return false;
    };
    let given = decoded
        .iter()
        .position(|&b| b == b':')
        .map_or(&decoded[..0], |i| &decoded[i + 1..]);
    // Сравнение без раннего выхода: время ответа не подсказывает, сколько знаков совпало.
    let expected = password.as_bytes();
    let mut diff = given.len() ^ expected.len();
    for (i, &b) in expected.iter().enumerate() {
        diff |= usize::from(b ^ given.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

fn handle(ctx: &Context, req: Request) -> Response {
    crate::activity::touch();
    let config = ctx
        .config
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if let Some(password) = &config.password {
        match req.header("Authorization").map(|h| authorized(h, password)) {
            Some(true) => {}
            given => {
                if given.is_some() {
                    std::thread::sleep(WRONG_PASSWORD_DELAY);
                }
                return Response::text(401, "password required").header(
                    "WWW-Authenticate",
                    "Basic realm=\"BurmaReader\", charset=\"UTF-8\"",
                );
            }
        }
    }
    let response = match ctx.host.library() {
        Ok(lib) => route(ctx, &lib, &config, &req),
        Err(_) => Response::text(503, "library unavailable"),
    };
    response.header("Server", "BurmaReader")
}

fn route(ctx: &Context, lib: &Library, config: &Config, req: &Request) -> Response {
    let path = req.path.as_str();
    if path == "/dav" || path.starts_with("/dav/") {
        return dav::handle(ctx, lib, req, "/dav");
    }
    // Адрес сервера без «/dav/»: MoonReader проверяет его запросом PROPFIND / и пишет в /Apps/….
    let dav_method = !matches!(req.method.as_str(), "GET" | "HEAD");
    if path == "/Apps" || path.starts_with("/Apps/") || (path == "/" && dav_method) {
        return dav::handle(ctx, lib, req, "");
    }
    if dav_method {
        return Response::new(405).header("Allow", "GET, HEAD, OPTIONS");
    }
    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let result = match segments.as_slice() {
        [""] | ["index.html"] => web::page(ctx, lib, &config.labels, req),
        ["opds", rest @ ..] => opds::handle(ctx, lib, &config.labels, req, rest),
        ["book", id, format, ..] => files::book(ctx, lib, id, format),
        ["cover", id] => files::cover(ctx, lib, id),
        ["thumb", id] => files::thumb(lib, id),
        _ => Ok(None),
    };
    match result {
        Ok(Some(response)) => response,
        Ok(None) => Response::text(404, "not found"),
        // Подробности (пути файлов) телефону не нужны.
        Err(e) => Response::text(500, e.code()),
    }
}

/// XML и HTML: экранирование и без знаков, запрещённых в XML 1.0 (бывают в описаниях книг).
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if c.is_control() || c == '\u{fffe}' || c == '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_basic_passwords() {
        let header = |s: &str| {
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(s)
            )
        };
        assert!(authorized(&header("moon:секрет"), "секрет"));
        assert!(authorized(&header(":секрет"), "секрет"));
        assert!(!authorized(&header("moon:секре"), "секрет"));
        assert!(!authorized(&header("moon:секрет1"), "секрет"));
        assert!(!authorized(&header("секрет"), "секрет"));
        assert!(!authorized("Bearer x", "секрет"));
        assert!(!authorized("Basic !!!", "секрет"));
    }

    #[test]
    fn escapes_markup() {
        assert_eq!(esc("a<b>&\"c'\u{1}\n"), "a&lt;b&gt;&amp;&quot;c&#39;\n");
        assert_eq!(
            fill(
                "Поиск: {query} ({count})",
                &[("query", "мир"), ("count", "3")]
            ),
            "Поиск: мир (3)"
        );
    }
}

//! Небольшой сервер HTTP/1.1 для сервера библиотеки (crate::server): поток приёма соединений и
//! поток на соединение, keep-alive, тело запроса по Content-Length или chunked, ответ — байты или
//! файл. Свой, а не крейт: нужны методы WebDAV, свои ограничения и остановка по команде.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

/// Строка запроса и заголовки вместе — не больше этого.
const MAX_HEAD: u64 = 64 << 10;
const MAX_HEADERS: usize = 100;
/// Соединений одновременно; лишние получают 503.
const MAX_CONNECTIONS: usize = 32;
/// Запросов в одном соединении.
const MAX_REQUESTS: usize = 1000;
/// Ожидание следующего запроса в открытом соединении.
const IDLE_TIMEOUT: Duration = Duration::from_secs(20);
/// Ожидание данных внутри запроса и отправки ответа.
const IO_TIMEOUT: Duration = Duration::from_secs(60);

pub struct Request {
    pub method: String,
    /// Путь из строки запроса как есть (с %XX), без части после «?».
    pub path: String,
    pub query: Option<String>,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub peer: IpAddr,
}

impl Request {
    /// Запрос для проверок без сети.
    pub fn new(method: &str, target: &str, headers: &[(&str, &str)], body: Vec<u8>) -> Self {
        let (path, query) = split_target(target);
        Self {
            method: method.to_string(),
            path,
            query,
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
            body,
            peer: IpAddr::V4(Ipv4Addr::LOCALHOST),
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Значение параметра запроса (после «?»), с раскодированными %XX и «+».
    pub fn param(&self, name: &str) -> Option<String> {
        self.query.as_deref()?.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode_component(key, true)? == name).then(|| decode_component(value, true))?
        })
    }
}

/// Раскодирует %XX (и «+» как пробел в параметрах); None — не UTF-8.
pub fn decode_component(s: &str, plus: bool) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(b) => {
                        out.push(b);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            b'+' if plus => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Кодирует часть пути для URL: всё, кроме букв и цифр ASCII и «-._~!$&'()*+,;=:@», — %XX.
pub fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~!$'()*+,;=:@".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Кодирует значение параметра запроса.
pub fn encode_param(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn split_target(target: &str) -> (String, Option<String>) {
    // Абсолютная форма (http://адрес/путь) — у запросов через прокси.
    let target = match target.find("://") {
        Some(i) if !target[..i].contains('/') => {
            let rest = &target[i + 3..];
            rest.find('/').map_or("/", |j| &rest[j..])
        }
        _ => target,
    };
    let target = target.split('#').next().unwrap_or(target);
    match target.split_once('?') {
        Some((path, query)) => (path.to_string(), Some(query.to_string())),
        None => (target.to_string(), None),
    }
}

pub enum Body {
    Empty,
    Bytes(Vec<u8>),
    /// Файл целиком (длина — размер на момент открытия).
    File(File, u64),
}

impl Body {
    fn len(&self) -> u64 {
        match self {
            Self::Empty => 0,
            Self::Bytes(b) => b.len() as u64,
            Self::File(_, len) => *len,
        }
    }
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Body,
}

impl Response {
    pub fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Body::Empty,
        }
    }

    pub fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    pub fn bytes(status: u16, content_type: &str, body: Vec<u8>) -> Self {
        Self::new(status)
            .header("Content-Type", content_type)
            .with_body(Body::Bytes(body))
    }

    pub fn text(status: u16, text: &str) -> Self {
        Self::bytes(
            status,
            "text/plain; charset=utf-8",
            text.as_bytes().to_vec(),
        )
    }

    pub fn with_body(mut self, body: Body) -> Self {
        self.body = body;
        self
    }

    /// Значение заголовка ответа (для проверок).
    pub fn get(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Тело-байты (для проверок).
    pub fn body_bytes(&self) -> &[u8] {
        match &self.body {
            Body::Bytes(b) => b,
            _ => &[],
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        207 => "Multi-Status",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        507 => "Insufficient Storage",
        _ => "Unknown",
    }
}

pub type Handler = dyn Fn(Request) -> Response + Send + Sync;

pub struct Options {
    /// Предел тела запроса.
    pub max_body: u64,
    /// Можно ли принимать соединение с этого адреса.
    pub allow: fn(IpAddr) -> bool,
}

/// Работающий сервер; остановка — stop() или drop.
pub struct Listener {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    open: Arc<Open>,
    thread: Option<JoinHandle<()>>,
}

/// Открытые соединения. Остановка их закрывает: иначе соединение keep-alive отвечало бы и после
/// выключения сервера или смены порта, пока не замолчит.
#[derive(Default)]
struct Open {
    next: AtomicU64,
    streams: Mutex<HashMap<u64, TcpStream>>,
}

impl Open {
    fn add(&self, stream: &TcpStream) -> Option<u64> {
        let stream = stream.try_clone().ok()?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, stream);
        Some(id)
    }

    fn remove(&self, id: u64) {
        self.streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }

    fn close_all(&self) {
        let streams =
            std::mem::take(&mut *self.streams.lock().unwrap_or_else(PoisonError::into_inner));
        for stream in streams.into_values() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

impl Listener {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        self.stop.store(true, Ordering::SeqCst);
        // Поток ждёт в accept: будим его соединением с самим собой.
        let wake = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), self.addr.port());
        let _ = TcpStream::connect_timeout(&wake, Duration::from_secs(1));
        let _ = thread.join();
        // Соединения ждут следующего запроса или отправляют ответ: обрываем.
        self.open.close_all();
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Начинает принимать соединения на addr.
pub fn serve(addr: SocketAddr, options: Options, handler: Arc<Handler>) -> io::Result<Listener> {
    let listener = TcpListener::bind(addr)?;
    let local = listener.local_addr()?;
    let stop = Arc::new(AtomicBool::new(false));
    let open = Arc::new(Open::default());
    let options = Arc::new(options);
    let thread = std::thread::Builder::new().name("server".into()).spawn({
        let (stop, open) = (stop.clone(), open.clone());
        move || accept(&listener, &options, &handler, &stop, &open)
    })?;
    Ok(Listener {
        addr: local,
        stop,
        open,
        thread: Some(thread),
    })
}

/// Соединение в работе: по завершении (и при панике обработчика) уменьшает счётчик и убирает
/// соединение из открытых.
struct Active {
    count: Arc<AtomicUsize>,
    open: Arc<Open>,
    id: Option<u64>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.count.fetch_sub(1, Ordering::SeqCst);
        if let Some(id) = self.id {
            self.open.remove(id);
        }
    }
}

fn accept(
    listener: &TcpListener,
    options: &Arc<Options>,
    handler: &Arc<Handler>,
    stop: &Arc<AtomicBool>,
    open: &Arc<Open>,
) {
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let stream = match stream {
            Ok(s) => s,
            Err(_) => {
                // Например, кончились дескрипторы: не крутимся вхолостую.
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        let Ok(peer) = stream.peer_addr() else {
            continue;
        };
        if !(options.allow)(peer.ip()) {
            let _ = stream.shutdown(Shutdown::Both);
            continue;
        }
        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::SeqCst);
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
            let mut stream = stream;
            let _ = write_response(&mut stream, Response::text(503, "busy"), false, false);
            continue;
        }
        let guard = Active {
            count: active.clone(),
            open: open.clone(),
            id: open.add(&stream),
        };
        let (options, handler, stop) = (options.clone(), handler.clone(), stop.clone());
        let spawned = std::thread::Builder::new()
            .name("server-conn".into())
            .spawn(move || {
                let _guard = guard;
                connection(stream, peer.ip(), &options, handler.as_ref(), &stop);
            });
        // Поток не создался — guard уже отпущен вместе с замыканием.
        drop(spawned);
    }
}

enum ReadError {
    /// Соединение закрыто или молчит.
    Closed,
    /// Запрос не по правилам (ответ — 400).
    Bad(u16),
}

impl From<io::Error> for ReadError {
    fn from(_: io::Error) -> Self {
        Self::Closed
    }
}

struct Head {
    method: String,
    target: String,
    http10: bool,
    headers: Vec<(String, String)>,
}

impl Head {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn has_token(&self, name: &str, token: &str) -> bool {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .flat_map(|(_, v)| v.split(','))
            .any(|t| t.trim().eq_ignore_ascii_case(token))
    }

    fn keep_alive(&self) -> bool {
        if self.http10 {
            self.has_token("Connection", "keep-alive")
        } else {
            !self.has_token("Connection", "close")
        }
    }
}

fn connection(
    stream: TcpStream,
    peer: IpAddr,
    options: &Options,
    handler: &Handler,
    stop: &AtomicBool,
) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::with_capacity(16 << 10, read_half);
    let mut writer = stream;
    for _ in 0..MAX_REQUESTS {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let _ = reader.get_ref().set_read_timeout(Some(IDLE_TIMEOUT));
        let head = match read_head(&mut reader) {
            Ok(head) => head,
            Err(ReadError::Closed) => break,
            Err(ReadError::Bad(status)) => {
                let _ = write_response(
                    &mut writer,
                    Response::text(status, "bad request"),
                    false,
                    false,
                );
                break;
            }
        };
        // Сервер остановили, пока соединение ждало запроса.
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let _ = reader.get_ref().set_read_timeout(Some(IO_TIMEOUT));
        let keep_alive = head.keep_alive();
        let body = match read_body(&mut reader, &mut writer, &head, options.max_body) {
            Ok(body) => body,
            Err(ReadError::Closed) => break,
            Err(ReadError::Bad(status)) => {
                let _ = write_response(
                    &mut writer,
                    Response::text(status, "bad request"),
                    false,
                    false,
                );
                break;
            }
        };
        let is_head = head.method == "HEAD";
        let (path, query) = split_target(&head.target);
        let request = Request {
            method: head.method,
            path,
            query,
            headers: head.headers,
            body,
            peer,
        };
        let response = catch_unwind(AssertUnwindSafe(|| handler(request)))
            .unwrap_or_else(|_| Response::text(500, "internal error"));
        if write_response(&mut writer, response, is_head, keep_alive).is_err() || !keep_alive {
            break;
        }
    }
    let _ = writer.flush();
    let _ = writer.shutdown(Shutdown::Both);
}

/// Строка с переводом строки, не длиннее остатка предела.
fn read_line(reader: &mut BufReader<TcpStream>, budget: &mut u64) -> Result<String, ReadError> {
    let mut line = Vec::new();
    let read = reader.by_ref().take(*budget).read_until(b'\n', &mut line)?;
    if read == 0 {
        return Err(ReadError::Closed);
    }
    *budget -= read as u64;
    if line.last() != Some(&b'\n') {
        // Предел кончился посреди строки.
        return Err(ReadError::Bad(431));
    }
    line.pop();
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    String::from_utf8(line).map_err(|_| ReadError::Bad(400))
}

fn read_head(reader: &mut BufReader<TcpStream>) -> Result<Head, ReadError> {
    let mut budget = MAX_HEAD;
    // Пустые строки перед запросом допустимы (RFC 9112, 2.2).
    let mut line = read_line(reader, &mut budget)?;
    while line.is_empty() {
        line = read_line(reader, &mut budget)?;
    }
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ReadError::Bad(400));
    };
    let http10 = match version {
        "HTTP/1.1" => false,
        "HTTP/1.0" => true,
        _ => return Err(ReadError::Bad(505)),
    };
    if method.is_empty()
        || !method.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-')
        || target.is_empty()
    {
        return Err(ReadError::Bad(400));
    }
    let mut headers = Vec::new();
    loop {
        let line = read_line(reader, &mut budget)?;
        if line.is_empty() {
            break;
        }
        if headers.len() >= MAX_HEADERS {
            return Err(ReadError::Bad(431));
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(ReadError::Bad(400));
        };
        if name.is_empty() || name.ends_with([' ', '\t']) || name.starts_with([' ', '\t']) {
            return Err(ReadError::Bad(400));
        }
        headers.push((name.to_string(), value.trim().to_string()));
    }
    Ok(Head {
        method: method.to_ascii_uppercase(),
        target: target.to_string(),
        http10,
        headers,
    })
}

fn read_body(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    head: &Head,
    max: u64,
) -> Result<Vec<u8>, ReadError> {
    let chunked = match head.header("Transfer-Encoding") {
        None => false,
        Some(te)
            if te
                .rsplit(',')
                .next()
                .is_some_and(|t| t.trim().eq_ignore_ascii_case("chunked")) =>
        {
            true
        }
        Some(_) => return Err(ReadError::Bad(501)),
    };
    let length = if chunked {
        None
    } else {
        let mut lengths = head
            .headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("Content-Length"))
            .map(|(_, v)| v.trim().parse::<u64>());
        match lengths.next() {
            None => Some(0),
            Some(Ok(n)) if lengths.all(|m| m.as_ref().ok() == Some(&n)) => Some(n),
            Some(_) => return Err(ReadError::Bad(400)),
        }
    };
    if length == Some(0) {
        return Ok(Vec::new());
    }
    if length.is_some_and(|n| n > max) {
        return Err(ReadError::Bad(413));
    }
    if !head.http10 && head.has_token("Expect", "100-continue") {
        writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    }
    let mut body = Vec::new();
    if let Some(n) = length {
        reader.by_ref().take(n).read_to_end(&mut body)?;
        if body.len() as u64 != n {
            return Err(ReadError::Closed);
        }
        return Ok(body);
    }
    loop {
        let mut budget = 1024;
        let line = read_line(reader, &mut budget)?;
        let size = line.split(';').next().unwrap_or("").trim();
        let size = u64::from_str_radix(size, 16).map_err(|_| ReadError::Bad(400))?;
        if size == 0 {
            // Заголовки после тела не нужны — пропускаются.
            let mut budget = MAX_HEAD;
            while !read_line(reader, &mut budget)?.is_empty() {}
            return Ok(body);
        }
        if body.len() as u64 + size > max {
            return Err(ReadError::Bad(413));
        }
        let before = body.len();
        reader.by_ref().take(size).read_to_end(&mut body)?;
        if (body.len() - before) as u64 != size {
            return Err(ReadError::Closed);
        }
        let mut budget = 2;
        if !read_line(reader, &mut budget)?.is_empty() {
            return Err(ReadError::Bad(400));
        }
    }
}

fn write_response(
    writer: &mut TcpStream,
    response: Response,
    is_head: bool,
    keep_alive: bool,
) -> io::Result<()> {
    let Response {
        status,
        headers,
        body,
    } = response;
    let mut head = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (name, value) in &headers {
        // Перевод строки в значении разорвал бы ответ.
        let value: String = value
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        head.push_str(name);
        head.push_str(": ");
        head.push_str(&value);
        head.push_str("\r\n");
    }
    let bodiless = status == 204 || status == 304 || (100..200).contains(&status);
    if !bodiless {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str(if keep_alive {
        "Connection: keep-alive\r\n"
    } else {
        "Connection: close\r\n"
    });
    head.push_str("\r\n");
    writer.write_all(head.as_bytes())?;
    if !is_head && !bodiless {
        match body {
            Body::Empty => {}
            Body::Bytes(bytes) => writer.write_all(&bytes)?,
            Body::File(file, len) => {
                let copied = io::copy(
                    &mut BufReader::with_capacity(64 << 10, file).take(len),
                    writer,
                )?;
                if copied != len {
                    // Файл стал короче, чем обещано в Content-Length: соединение не продолжить.
                    return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
                }
            }
        }
    }
    writer.flush()
}

/// Адрес домашней сети (или этого компьютера): только такие соединения принимаются.
pub fn is_local_network(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_local_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_local_v4(v4);
            }
            let first = v6.segments()[0];
            v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

fn is_local_v4(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_loopback() || ip.is_link_local()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_network_addresses() {
        for ip in [
            "192.168.1.5",
            "10.0.0.1",
            "172.16.4.4",
            "127.0.0.1",
            "169.254.1.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.0.2",
        ] {
            assert!(is_local_network(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "100.64.0.1",
            "172.32.0.1",
            "2001:db8::1",
            "::ffff:8.8.8.8",
        ] {
            assert!(!is_local_network(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn decodes_and_encodes_urls() {
        assert_eq!(
            decode_component("%D0%9A%D0%BD%D0%B8%D0%B3%D0%B0+1", true).as_deref(),
            Some("Книга 1")
        );
        assert_eq!(decode_component("a+b%2B", false).as_deref(), Some("a+b+"));
        assert_eq!(decode_component("100%", false).as_deref(), Some("100%"));
        assert_eq!(decode_component("%FF", false), None);
        assert_eq!(
            encode_segment(".Moon+ Книга?.po"),
            ".Moon+%20%D0%9A%D0%BD%D0%B8%D0%B3%D0%B0%3F.po"
        );
        assert_eq!(encode_param("a b&c"), "a%20b%26c");
        let r = Request::new(
            "GET",
            "/opds/search?q=%D0%BC%D0%B8%D1%80+%2B&page=2",
            &[],
            Vec::new(),
        );
        assert_eq!(r.path, "/opds/search");
        assert_eq!(r.param("q").as_deref(), Some("мир +"));
        assert_eq!(r.param("page").as_deref(), Some("2"));
        assert_eq!(r.param("x"), None);
        assert_eq!(
            split_target("http://192.168.1.2:8181/dav/a?b=1").0,
            "/dav/a"
        );
    }

    #[test]
    fn stopping_closes_open_connections() {
        let handler: Arc<Handler> = Arc::new(|_: Request| Response::text(200, "ok"));
        let options = Options {
            max_body: 1024,
            allow: is_local_network,
        };
        let listener = serve("127.0.0.1:0".parse().unwrap(), options, handler).unwrap();
        let mut stream = TcpStream::connect(listener.local_addr()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let request = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
        stream.write_all(request).unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 1024];
        while !got.ends_with(b"ok") {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0, "соединение закрылось раньше ответа");
            got.extend_from_slice(&buf[..n]);
        }
        assert!(got.starts_with(b"HTTP/1.1 200"));
        listener.stop();
        // Тот же keep-alive после остановки: соединение закрыто, ответа нет.
        let _ = stream.write_all(request);
        let mut rest = Vec::new();
        let read = stream.read_to_end(&mut rest);
        assert!(
            read.is_err() || rest.is_empty(),
            "{}",
            String::from_utf8_lossy(&rest)
        );
    }
}

//! Папка WebDAV для MoonReader (синхронизация через WebDAV): файлы — library::dav (в базе
//! библиотеки), позиции чтения «*.po» — library::moon_sync. Поддерживается то, что нужно клиентам
//! синхронизации: OPTIONS, PROPFIND (глубина 0 и 1), GET, HEAD, PUT, DELETE, MKCOL, MOVE, COPY.

use std::fmt::Write as _;

use rusqlite::Connection;

use super::http::{Request, Response, decode_component};
use super::{Context, esc};
use crate::error::Result;
use crate::library::dav::{self, Entry, Mkcol, Put, Transfer};
use crate::library::moon_sync::{self, ORIGIN_CLIENT};
use crate::library::{Library, now_ms};
use crate::time::{http_date, parse_http_date};

const ALLOW: &str = "OPTIONS, GET, HEAD, PUT, DELETE, PROPFIND, MKCOL, MOVE, COPY";

pub(super) fn options() -> Response {
    Response::new(200)
        .header("DAV", "1")
        .header("Allow", ALLOW)
        .header("MS-Author-Via", "DAV")
}

/// Путь в папке по пути запроса после приставки; None — не UTF-8, «..» или «/» внутри части.
fn dav_path(raw: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in raw.split('/') {
        let part = decode_component(part, false)?;
        if part.contains('/') {
            return None;
        }
        parts.push(part);
    }
    dav::normalize(&parts.join("/"))
}

/// Часть пути для ссылки: всё, кроме букв, цифр и «-._~», — %XX («+» тоже: клиенты на Java
/// раскодируют его как пробел).
fn encode_strict(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn href(prefix: &str, path: &str, is_dir: bool) -> String {
    let parts: Vec<String> = path
        .split('/')
        .filter(|p| !p.is_empty())
        .map(encode_strict)
        .collect();
    let mut out = format!("{prefix}/{}", parts.join("/"));
    if is_dir && !path.is_empty() {
        out.push('/');
    }
    out
}

pub(super) fn handle(ctx: &Context, lib: &Library, req: &Request, prefix: &str) -> Response {
    if req.method == "OPTIONS" {
        return options();
    }
    let Some(path) = req.path.strip_prefix(prefix).and_then(dav_path) else {
        return Response::text(400, "bad path");
    };
    let result = ctx.with_conn(lib, |conn| match req.method.as_str() {
        "PROPFIND" => propfind(conn, req, prefix, &path),
        "GET" | "HEAD" => get(conn, req, &path),
        "PUT" => put(ctx, conn, req, &path),
        "DELETE" => delete(conn, &path),
        "MKCOL" => mkcol(conn, req, &path),
        "MOVE" | "COPY" => transfer(ctx, conn, req, prefix, &path),
        _ => Ok(Response::new(405).header("Allow", ALLOW)),
    });
    result.unwrap_or_else(|e| Response::text(500, e.code()))
}

fn is_position(path: &str) -> bool {
    moon_sync::book_file_name(path).is_some()
}

fn propfind(conn: &mut Connection, req: &Request, prefix: &str, path: &str) -> Result<Response> {
    // Глубина по умолчанию — infinity; отвечаем на один уровень, как многие серверы.
    let children = req.header("Depth").map(str::trim) != Some("0");
    if is_position(path) {
        moon_sync::prepare(conn, path)?;
    }
    let Some(entry) = dav::stat(conn, path)? else {
        return Ok(Response::text(404, "not found"));
    };
    let mut entries = vec![entry];
    if entries[0].is_dir && children {
        moon_sync::prepare_dir(conn, path)?;
        entries.extend(dav::list(conn, path)?);
    }
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<D:multistatus xmlns:D=\"DAV:\">\n",
    );
    for e in &entries {
        write_entry(&mut xml, prefix, e);
    }
    xml.push_str("</D:multistatus>\n");
    Ok(Response::bytes(
        207,
        "application/xml; charset=utf-8",
        xml.into_bytes(),
    ))
}

fn write_entry(xml: &mut String, prefix: &str, e: &Entry) {
    let _ = write!(
        xml,
        "<D:response><D:href>{}</D:href><D:propstat><D:prop><D:displayname>{}</D:displayname>",
        esc(&href(prefix, &e.path, e.is_dir)),
        esc(e.name())
    );
    if e.is_dir {
        xml.push_str("<D:resourcetype><D:collection/></D:resourcetype>");
    } else {
        let _ = write!(
            xml,
            "<D:resourcetype/><D:getcontentlength>{}</D:getcontentlength>\
             <D:getcontenttype>application/octet-stream</D:getcontenttype>",
            e.size
        );
    }
    let _ = writeln!(
        xml,
        "<D:getlastmodified>{}</D:getlastmodified><D:getetag>{}</D:getetag></D:prop>\
         <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
        http_date(e.modified.div_euclid(1000)),
        esc(&e.etag)
    );
}

/// Метка из списка If-Match / If-None-Match совпадает («*» — любая).
fn etag_matches(list: &str, etag: &str) -> bool {
    list.split(',')
        .map(str::trim)
        .any(|t| t == "*" || t == etag || t.strip_prefix("W/") == Some(etag))
}

fn not_modified(req: &Request, e: &Entry) -> bool {
    if let Some(list) = req.header("If-None-Match") {
        return etag_matches(list, &e.etag);
    }
    req.header("If-Modified-Since")
        .and_then(parse_http_date)
        .is_some_and(|since| e.modified.div_euclid(1000) <= since)
}

fn get(conn: &mut Connection, req: &Request, path: &str) -> Result<Response> {
    if is_position(path) {
        moon_sync::prepare(conn, path)?;
    }
    let Some(entry) = dav::stat(conn, path)? else {
        return Ok(Response::text(404, "not found"));
    };
    if entry.is_dir {
        let mut text = String::new();
        for e in dav::list(conn, path)? {
            text.push_str(e.name());
            if e.is_dir {
                text.push('/');
            }
            text.push('\n');
        }
        return Ok(Response::text(200, &text));
    }
    let modified = http_date(entry.modified.div_euclid(1000));
    if not_modified(req, &entry) {
        return Ok(Response::new(304)
            .header("ETag", entry.etag)
            .header("Last-Modified", modified));
    }
    let Some((entry, data)) = dav::read(conn, path)? else {
        return Ok(Response::text(404, "not found"));
    };
    Ok(Response::bytes(200, "application/octet-stream", data)
        .header("ETag", entry.etag)
        .header("Last-Modified", modified))
}

fn put(ctx: &Context, conn: &mut Connection, req: &Request, path: &str) -> Result<Response> {
    let existing = dav::read(conn, path)?;
    let is_dir = existing.is_none() && dav::stat(conn, path)?.is_some();
    if path.is_empty() || is_dir {
        return Ok(Response::new(405).header("Allow", ALLOW));
    }
    let current = existing.as_ref().map(|(e, _)| e.etag.as_str());
    if let Some(list) = req.header("If-Match")
        && !current.is_some_and(|tag| etag_matches(list, tag))
    {
        return Ok(Response::new(412));
    }
    if let Some(list) = req.header("If-None-Match")
        && current.is_some_and(|tag| etag_matches(list, tag))
    {
        return Ok(Response::new(412));
    }
    // То же содержимое — ничего не меняется (и время файла: своя более поздняя позиция остаётся
    // новее и перепишет файл при следующем чтении).
    if let Some((entry, data)) = &existing
        && *data == req.body
    {
        return Ok(Response::new(204).header("ETag", entry.etag.clone()));
    }
    let now = now_ms();
    let (status, entry) = match dav::put(conn, path, &req.body, now, Some(ORIGIN_CLIENT))? {
        Put::Created(e) => (201, e),
        Put::Replaced(e) => (204, e),
        Put::IsDir => return Ok(Response::new(405).header("Allow", ALLOW)),
        Put::ParentIsFile => return Ok(Response::new(409)),
        Put::Full => return Ok(Response::new(507)),
    };
    if is_position(path) {
        let previous = existing.as_ref().map(|(_, data)| data.as_slice());
        if let Some(synced) = moon_sync::on_put(conn, path, previous, now)? {
            ctx.host
                .reading_changed(synced.book_id, synced.status_changed);
        }
    }
    Ok(Response::new(status).header("ETag", entry.etag))
}

fn delete(conn: &mut Connection, path: &str) -> Result<Response> {
    if path.is_empty() {
        return Ok(Response::new(403));
    }
    Ok(Response::new(if dav::delete(conn, path, now_ms())? {
        204
    } else {
        404
    }))
}

fn mkcol(conn: &mut Connection, req: &Request, path: &str) -> Result<Response> {
    if !req.body.is_empty() {
        return Ok(Response::new(415));
    }
    if path.is_empty() {
        return Ok(Response::new(405).header("Allow", ALLOW));
    }
    Ok(match dav::mkcol(conn, path, now_ms())? {
        Mkcol::Created => Response::new(201),
        Mkcol::Exists => Response::new(405).header("Allow", ALLOW),
        Mkcol::ParentIsFile => Response::new(409),
    })
}

/// Путь в папке по заголовку Destination (полный адрес или путь от корня).
fn destination(header: &str, prefix: &str) -> Option<String> {
    let value = header.trim();
    let path = match value.find("://") {
        Some(i) => {
            let rest = &value[i + 3..];
            &rest[rest.find('/').unwrap_or(rest.len())..]
        }
        None => value,
    };
    let path = path.split(['?', '#']).next().unwrap_or("");
    let rest = path.strip_prefix(prefix)?;
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    dav_path(rest)
}

fn transfer(
    ctx: &Context,
    conn: &mut Connection,
    req: &Request,
    prefix: &str,
    from: &str,
) -> Result<Response> {
    let Some(to) = req
        .header("Destination")
        .and_then(|d| destination(d, prefix))
    else {
        return Ok(Response::text(400, "bad destination"));
    };
    let overwrite = !req
        .header("Overwrite")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("F"));
    let keep = req.method == "COPY";
    let previous = if is_position(&to) {
        dav::read(conn, &to)?.map(|(_, data)| data)
    } else {
        None
    };
    let now = now_ms();
    let status = match dav::transfer(conn, from, &to, overwrite, keep, now)? {
        Transfer::Created => 201,
        Transfer::Replaced => 204,
        Transfer::NotFound => 404,
        Transfer::Exists => 412,
        Transfer::Invalid => 403,
        Transfer::ParentIsFile => 409,
        Transfer::Full => 507,
    };
    if matches!(status, 201 | 204)
        && is_position(&to)
        && let Some(synced) = moon_sync::on_put(conn, &to, previous.as_deref(), now)?
    {
        ctx.host
            .reading_changed(synced.book_id, synced.status_changed);
    }
    Ok(Response::new(status))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_request_paths() {
        assert_eq!(
            dav_path("/Apps/Books/.Moon+/Cache/%D0%9C%D0%B8%D1%80.epub.po").as_deref(),
            Some("Apps/Books/.Moon+/Cache/Мир.epub.po")
        );
        assert_eq!(dav_path("/a%2Fb"), None);
        assert_eq!(dav_path("/a/../b"), None);
        assert_eq!(dav_path("").as_deref(), Some(""));
        assert_eq!(
            href("/dav", "Apps/.Moon+/Мир 1.po", false),
            "/dav/Apps/.Moon%2B/%D0%9C%D0%B8%D1%80%201.po"
        );
        assert_eq!(href("/dav", "Apps", true), "/dav/Apps/");
        assert_eq!(href("/dav", "", true), "/dav/");
        assert_eq!(href("", "", true), "/");
        assert_eq!(
            destination("http://192.168.1.2:8181/dav/a/b%20c.po", "/dav").as_deref(),
            Some("a/b c.po")
        );
        assert_eq!(destination("/dav/x", "/dav").as_deref(), Some("x"));
        assert_eq!(destination("/davx/y", "/dav"), None);
        assert_eq!(destination("/Apps/x", "").as_deref(), Some("Apps/x"));
        assert!(etag_matches("\"a\", W/\"b\"", "\"b\""));
        assert!(!etag_matches("\"a\"", "\"b\""));
    }
}

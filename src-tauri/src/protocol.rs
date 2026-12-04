//! Протоколы: `cover://` — миниатюры обложек из кэша (в WebView2 — http://cover.localhost/<id>),
//! `book://` — файлы книг для читалки (см. book_files).

use std::fs;
use std::io::ErrorKind;

use tauri::http::{Request, Response, header};
use tauri::{AppHandle, Manager, Runtime, UriSchemeContext, UriSchemeResponder};

use crate::book_files;
use crate::covers;
use crate::error::Result;
use crate::library::{Library, queries};
use crate::state::AppState;

pub fn cover<R: Runtime>(
    ctx: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    crate::activity::touch();
    let app = ctx.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        responder.respond(respond(&app, request.uri().path()));
    });
}

pub fn book<R: Runtime>(
    ctx: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    crate::activity::touch();
    let app = ctx.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let range = request
            .headers()
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok());
        let path = request.uri().path();
        let response = if crate::open_with::is_external(path) {
            book_files::respond(
                book_files::Source::External,
                request.method(),
                path,
                request.uri().query(),
                range,
            )
        } else {
            match app.state::<AppState>().library() {
                Ok(lib) => book_files::respond(
                    book_files::Source::Library(&lib),
                    request.method(),
                    path,
                    request.uri().query(),
                    range,
                ),
                Err(_) => Response::builder()
                    .status(503)
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(Vec::new())
                    .unwrap_or_default(),
            }
        };
        responder.respond(response);
    });
}

fn respond<R: Runtime>(app: &AppHandle<R>, path: &str) -> Response<Vec<u8>> {
    if let Some(rest) = path.strip_prefix("/online/") {
        return online_cover(app, rest);
    }
    let id = path.trim_start_matches('/').parse::<i64>().ok();
    let lib = app.state::<AppState>().library().ok();
    let thumbnail = id
        .zip(lib)
        .and_then(|(id, lib)| load_thumbnail(&lib, id).ok().flatten());
    let builder = Response::builder().header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
    let response = match thumbnail {
        // В URL есть версия обложки, поэтому кэшировать можно бессрочно.
        Some(bytes) => builder
            .status(200)
            .header(header::CONTENT_TYPE, "image/webp")
            .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
            .body(bytes),
        None => builder.status(404).body(Vec::new()),
    };
    response.unwrap_or_else(|_| Response::new(Vec::new()))
}

/// Обложка кандидата из поиска в интернете (crate::online): `/online/<поиск>/<номер>`.
fn online_cover<R: Runtime>(app: &AppHandle<R>, rest: &str) -> Response<Vec<u8>> {
    let image = rest
        .split_once('/')
        .and_then(|(search, key)| Some((search.parse().ok()?, key.parse().ok()?)))
        .and_then(|(search, key)| app.state::<AppState>().online.cover(search, key).ok());
    let builder = Response::builder().header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
    let response = match image {
        Some(image) => builder
            .status(200)
            .header(header::CONTENT_TYPE, image.mime)
            .header(header::CACHE_CONTROL, "private, max-age=3600")
            .body(image.bytes.clone()),
        None => builder.status(404).body(Vec::new()),
    };
    response.unwrap_or_else(|_| Response::new(Vec::new()))
}

/// Миниатюра из кэша; если кэш очищен — пересоздаётся из оригинала в папке книги.
pub(crate) fn load_thumbnail(lib: &Library, id: i64) -> Result<Option<Vec<u8>>> {
    let path = lib.thumb_path(id);
    match fs::read(&path) {
        Ok(bytes) => return Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let Some((dir, file)) = lib.read(|c| queries::cover_file(c, id))? else {
        return Ok(None);
    };
    let original = fs::read(lib.book_dir(&dir).join(file))?;
    let thumbnail = covers::prepare(original)?.thumbnail;
    fs::write(&path, &thumbnail)?;
    Ok(Some(thumbnail))
}

//! Файлы для телефона: книги (скачивание из каталога и со страницы), обложки и миниатюры.

use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;
use std::time::UNIX_EPOCH;

use rusqlite::{OptionalExtension, params};

use super::Context;
use super::http::{Body, Response, encode_segment};
use crate::error::Result;
use crate::formats::Format;
use crate::library::{Library, queries};
use crate::time::http_date;

/// Ссылки на обложки в каталоге — с версией обложки (?v=): кэшировать можно бессрочно.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// Тип файла книги для читалок.
pub(super) fn book_mime(format: Format) -> &'static str {
    match format {
        Format::Epub => "application/epub+zip",
        Format::Fb2 => "application/x-fictionbook+xml",
        Format::Fbz => "application/fb2+zip",
        Format::Pdf => "application/pdf",
        Format::Mobi | Format::Prc => "application/x-mobipocket-ebook",
        Format::Azw3 => "application/x-mobi8-ebook",
        Format::Azw => "application/vnd.amazon.ebook",
        Format::Cbz => "application/vnd.comicbook+zip",
    }
}

/// Тип картинки по расширению файла обложки.
pub(super) fn image_mime(file_name: &str) -> &'static str {
    let extension = file_name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match extension.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        _ => "application/octet-stream",
    }
}

/// Адрес файла книги. Имя файла в конце адреса — им читалка на телефоне назовёт файл, а по имени
/// файла MoonReader и сервер находят книгу при синхронизации позиций (library/moon_sync.rs).
pub(super) fn book_href(id: i64, format: Format, file_name: &str) -> String {
    format!("/book/{id}/{}/{}", format.code(), encode_segment(file_name))
}

/// Content-Disposition: имя файла в filename* (RFC 8187), а простое filename — только у имени из
/// ASCII: читалка, не знающая filename*, назвала бы файл «_____.epub» вместо имени из адреса.
pub(super) fn disposition(name: &str) -> String {
    let mut out = String::from("attachment");
    if name
        .bytes()
        .all(|b| (0x20..0x7f).contains(&b) && b != b'"' && b != b'\\')
    {
        out.push_str(&format!("; filename=\"{name}\""));
    }
    out.push_str("; filename*=UTF-8''");
    for &b in name.as_bytes() {
        if b.is_ascii_alphanumeric() || b"!#$&+-.^_\x60|~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn parse_id(s: &str) -> Option<i64> {
    s.parse().ok().filter(|id| *id > 0)
}

/// Открытый файл, его размер и время изменения (секунды Unix); None — файла нет.
fn open(path: &Path) -> Result<Option<(File, u64, Option<i64>)>> {
    match File::open(path) {
        Ok(file) => {
            let meta = file.metadata()?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_secs()).ok());
            Ok(Some((file, meta.len(), modified)))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// /book/<id>/<ФОРМАТ>/<имя файла>: имя в адресе только для читалки, файл — по id и формату.
pub(super) fn book(
    ctx: &Context,
    lib: &Library,
    id: &str,
    format: &str,
) -> Result<Option<Response>> {
    let (Some(id), Some(format)) = (
        parse_id(id),
        Format::from_code(&format.to_ascii_uppercase()),
    ) else {
        return Ok(None);
    };
    let found: Option<(String, String)> = ctx.with_conn(lib, |c| {
        Ok(c.prepare_cached(
            "SELECT b.path, f.file_name FROM formats f JOIN books b ON b.id = f.book_id
             WHERE f.book_id = ?1 AND f.format = ?2",
        )?
        .query_row(params![id, format.code()], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
    })?;
    let Some((dir, name)) = found else {
        return Ok(None);
    };
    let Some((file, len, modified)) = open(&lib.book_dir(&dir).join(&name))? else {
        return Ok(None);
    };
    let mut response = Response::new(200)
        .header("Content-Type", book_mime(format))
        .header("Content-Disposition", disposition(&name))
        .with_body(Body::File(file, len));
    if let Some(modified) = modified {
        response = response.header("Last-Modified", http_date(modified));
    }
    Ok(Some(response))
}

/// /cover/<id>: оригинал обложки из папки книги.
pub(super) fn cover(ctx: &Context, lib: &Library, id: &str) -> Result<Option<Response>> {
    let Some(id) = parse_id(id) else {
        return Ok(None);
    };
    let Some((dir, name)) = ctx.with_conn(lib, |c| queries::cover_file(c, id))? else {
        return Ok(None);
    };
    let Some((file, len, _)) = open(&lib.book_dir(&dir).join(&name))? else {
        return Ok(None);
    };
    Ok(Some(
        Response::new(200)
            .header("Content-Type", image_mime(&name))
            .header("Cache-Control", IMMUTABLE)
            .with_body(Body::File(file, len)),
    ))
}

/// /thumb/<id>: миниатюра обложки из кэша (WebP, как в списке программы).
pub(super) fn thumb(lib: &Library, id: &str) -> Result<Option<Response>> {
    let Some(id) = parse_id(id) else {
        return Ok(None);
    };
    Ok(crate::protocol::load_thumbnail(lib, id)?
        .map(|bytes| Response::bytes(200, "image/webp", bytes).header("Cache-Control", IMMUTABLE)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_downloaded_files() {
        assert_eq!(
            disposition("Dune - Frank Herbert.epub"),
            "attachment; filename=\"Dune - Frank Herbert.epub\"; filename*=UTF-8''Dune%20-%20Frank%20Herbert.epub"
        );
        assert_eq!(
            disposition("Мир; «1».fb2"),
            "attachment; filename*=UTF-8''%D0%9C%D0%B8%D1%80%3B%20%C2%AB1%C2%BB.fb2"
        );
        assert_eq!(
            book_href(7, Format::Fbz, "Мир 1.fb2.zip"),
            "/book/7/FBZ/%D0%9C%D0%B8%D1%80%201.fb2.zip"
        );
        assert_eq!(image_mime("cover.JPG"), "image/jpeg");
    }
}

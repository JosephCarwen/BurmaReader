//! Файлы книг для читалки (протокол `book://`, в WebView2 — http://book.localhost).
//!
//! - `/<библиотека>/<id>/<формат>` — файл книги; поддерживается заголовок Range (PDF читается
//!   кусками); у FB2.ZIP отдаётся уже распакованный FB2;
//! - `/<библиотека>/<id>/EPUB/<путь>` — отдельный файл из архива EPUB (распаковывает ядро, а не JS);
//!   большой файл XHTML отдаётся и частями: `?piece=<n>`, а `?anchors` — в какой части какой id
//!   (см. formats::xhtml_split);
//! - `/<библиотека>/<id>/FB2/~s/<n>` и `/~b/<id>` (и у FBZ) — раздел книги FB2, переведённый
//!   в XHTML, и картинка из неё (см. formats::fb2_html);
//! - `/<библиотека>/<id>/CBZ/<путь>` — страница комикса из архива; MOBI, AZW3, AZW и PRC отдаются
//!   файлом целиком (их разбирает foliate-js).
//!
//! id библиотеки в пути: после смены библиотеки окно читалки не получит чужую книгу с тем же id.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use rayon::prelude::*;
use serde::Serialize;
use tauri::http::{Method, Response, StatusCode, header};
use zip::ZipArchive;

use crate::error::{Error, Result};
use crate::formats::fb2_html::{self, Fb2Book};
use crate::formats::xhtml_split::{self, SPLIT_BYTES, Split, SplitInfo};
use crate::formats::{Format, epub};
use crate::library::{Library, reading};
use crate::open_with;

/// Откуда файл книги: открытая библиотека или файл, открытый «Открыть с помощью» без импорта
/// (crate::open_with, в адресе вместо id библиотеки — `open_with::LIBRARY`).
#[derive(Clone, Copy)]
pub enum Source<'a> {
    Library(&'a Library),
    External,
}

impl Source<'_> {
    pub fn id(&self) -> &str {
        match self {
            Self::Library(lib) => lib.id(),
            Self::External => open_with::LIBRARY,
        }
    }

    fn path(&self, id: i64, format: Format) -> Result<PathBuf> {
        match self {
            Self::Library(lib) => format_path(lib, id, format),
            Self::External => open_with::path(id, format),
        }
    }
}

/// Предел для одного файла из архива и для FB2 из FB2.ZIP.
const MAX_ENTRY_BYTES: u64 = 512 << 20;
/// Сколько последних книг держать в памяти разобранными (окна читалки берут их части по одной).
const CACHE_BOOKS: usize = 3;

#[cfg(windows)]
const ORIGIN: &str = "http://book.localhost";
#[cfg(not(windows))]
const ORIGIN: &str = "book://localhost";

/// Книга в кэше и состояние её файла: изменённый файл разбирается заново.
#[derive(Debug, Clone, PartialEq)]
struct BookKey {
    library: String,
    id: i64,
    format: Format,
    len: u64,
    modified: Option<SystemTime>,
}

impl BookKey {
    fn new(src: Source<'_>, id: i64, format: Format, path: &Path) -> Result<Self> {
        let meta = fs::metadata(path)?;
        Ok(Self {
            library: src.id().to_string(),
            id,
            format,
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }

    fn same_book(&self, other: &Self) -> bool {
        self.library == other.library && self.id == other.id && self.format == other.format
    }
}

/// Последние открытые книги в разобранном виде.
struct BookCache<T> {
    entries: Mutex<Vec<(BookKey, Arc<T>)>>,
}

impl<T> BookCache<T> {
    const fn new() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
        }
    }

    fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn get_or_load(&self, key: BookKey, load: impl FnOnce() -> Result<T>) -> Result<Arc<T>> {
        {
            let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(pos) = entries.iter().position(|(k, _)| *k == key) {
                let entry = entries.remove(pos);
                let value = entry.1.clone();
                entries.insert(0, entry);
                return Ok(value);
            }
        }
        let value = Arc::new(load()?);
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|(k, _)| !k.same_book(&key));
        entries.insert(0, (key, value.clone()));
        entries.truncate(CACHE_BOOKS);
        Ok(value)
    }
}

static FB2_CACHE: BookCache<Fb2Book> = BookCache::new();
static SPLIT_CACHE: BookCache<EpubSplits> = BookCache::new();

/// Освобождает разобранные книги (когда закрыто последнее окно читалки).
pub fn clear_caches() {
    FB2_CACHE.clear();
    SPLIT_CACHE.clear();
}

/// Книга FB2 (или FB2.ZIP), переведённая в XHTML.
pub fn fb2_book(src: Source<'_>, id: i64, format: Format) -> Result<Arc<Fb2Book>> {
    let path = src.path(id, format)?;
    FB2_CACHE.get_or_load(BookKey::new(src, id, format, &path)?, || {
        let bytes = if format == Format::Fbz {
            unzip_fb2(&path)?
        } else {
            fs::read(&path)?
        };
        let base = format!("{ORIGIN}/{}/{id}/{}", src.id(), format.code());
        fb2_html::convert(&bytes, &base)
    })
}

/// Большие файлы XHTML книги EPUB, поделённые на части (см. formats::xhtml_split).
#[derive(Default)]
pub struct EpubSplits {
    docs: HashMap<String, (Vec<u8>, Split)>,
}

/// Поделённый файл для читалки: какие части и где в нём контейнер.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SplitEntry {
    pub name: String,
    #[serde(flatten)]
    pub info: SplitInfo,
}

impl EpubSplits {
    pub fn entries(&self) -> Vec<SplitEntry> {
        let mut entries: Vec<SplitEntry> = self
            .docs
            .iter()
            .map(|(name, (_, split))| SplitEntry {
                name: name.clone(),
                info: split.info.clone(),
            })
            .collect();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        entries
    }
}

fn is_html(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".xhtml", ".html", ".htm"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// Большие файлы XHTML книги EPUB, поделённые на части. Книга без больших файлов не читается.
pub fn epub_splits(src: Source<'_>, id: i64, entries: &[ArchiveEntry]) -> Result<Arc<EpubSplits>> {
    let big = entries
        .iter()
        .any(|e| e.size > SPLIT_BYTES as u64 && is_html(&e.name));
    if !big {
        return Ok(Arc::default());
    }
    split_cache(src, id, Some(entries))
}

fn split_cache(
    src: Source<'_>,
    id: i64,
    entries: Option<&[ArchiveEntry]>,
) -> Result<Arc<EpubSplits>> {
    let path = src.path(id, Format::Epub)?;
    SPLIT_CACHE.get_or_load(BookKey::new(src, id, Format::Epub, &path)?, || {
        let listed;
        let entries = match entries {
            Some(entries) => entries,
            None => {
                listed = epub_entries(&path)?;
                &listed
            }
        };
        let names: Vec<&str> = entries
            .iter()
            .filter(|e| e.size > SPLIT_BYTES as u64 && is_html(&e.name))
            .map(|e| e.name.as_str())
            .collect();
        let docs = names
            .par_iter()
            .filter_map(|&name| {
                let mut zip = ZipArchive::new(BufReader::new(File::open(&path).ok()?)).ok()?;
                let bytes = epub::read_entry(&mut zip, name, MAX_ENTRY_BYTES).ok()??;
                let split = xhtml_split::analyze(&bytes)?;
                Some((name.to_string(), (bytes, split)))
            })
            .collect();
        Ok(EpubSplits { docs })
    })
}

/// Файл в архиве EPUB: путь и размер после распаковки.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ArchiveEntry {
    pub name: String,
    pub size: u64,
}

/// Путь к файлу формата книги на диске.
pub fn format_path(lib: &Library, id: i64, format: Format) -> Result<PathBuf> {
    let file = lib
        .read(|c| reading::format_file(c, id, format))?
        .ok_or(Error::NotFound)?;
    Ok(lib.book_dir(&file.dir).join(file.file_name))
}

/// Страницы комикса CBZ по порядку чтения (из центрального каталога, без распаковки).
pub fn cbz_pages(path: &Path) -> Result<Vec<ArchiveEntry>> {
    let zip = ZipArchive::new(BufReader::new(File::open(path)?))?;
    Ok(crate::formats::cbz::pages(&zip)
        .into_iter()
        .map(|p| ArchiveEntry {
            name: p.name,
            size: p.size,
        })
        .collect())
}

/// Список файлов EPUB (из центрального каталога, без распаковки).
pub fn epub_entries(path: &Path) -> Result<Vec<ArchiveEntry>> {
    let zip = ZipArchive::new(BufReader::new(File::open(path)?))?;
    let mut entries = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        let entry = zip.by_index_data(i)?;
        let name = entry.name()?;
        if !name.ends_with('/') {
            entries.push(ArchiveEntry {
                name: name.into_owned(),
                size: entry.size(),
            });
        }
    }
    Ok(entries)
}

/// Ответ протокола на запрос `method path` с необязательным заголовком Range.
pub fn respond(
    src: Source<'_>,
    method: &Method,
    path: &str,
    query: Option<&str>,
    range: Option<&str>,
) -> Response<Vec<u8>> {
    let builder = Response::builder()
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::CACHE_CONTROL, "no-store");
    if method == Method::OPTIONS {
        // Предварительный запрос CORS перед fetch с заголовком Range.
        return builder
            .status(StatusCode::NO_CONTENT)
            .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD")
            .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range")
            .header(header::ACCESS_CONTROL_MAX_AGE, "86400")
            .body(Vec::new())
            .unwrap_or_default();
    }
    let response = match serve(src, path, query, range) {
        Ok(body) => {
            let builder = builder
                .header(header::CONTENT_TYPE, body.content_type)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(
                    header::ACCESS_CONTROL_EXPOSE_HEADERS,
                    "Content-Range, Content-Length",
                );
            let builder = match body.range {
                Some((start, end, total)) => builder.status(StatusCode::PARTIAL_CONTENT).header(
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{end}/{total}"),
                ),
                None => builder.status(StatusCode::OK),
            };
            builder.body(if method == Method::HEAD {
                Vec::new()
            } else {
                body.bytes
            })
        }
        Err(Failure::Unsatisfiable(total)) => builder
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{total}"))
            .body(Vec::new()),
        Err(Failure::Error(e)) => {
            let status = match &e {
                Error::NotFound => StatusCode::NOT_FOUND,
                Error::Io(io) if io.kind() == std::io::ErrorKind::NotFound => StatusCode::NOT_FOUND,
                Error::InvalidInput(_) | Error::UnsupportedFormat => StatusCode::BAD_REQUEST,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            builder
                .status(status)
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .body(e.code().as_bytes().to_vec())
        }
    };
    response.unwrap_or_default()
}

struct Body {
    bytes: Vec<u8>,
    content_type: &'static str,
    /// Отданный диапазон: начало, конец (включительно) и размер файла.
    range: Option<(u64, u64, u64)>,
}

enum Failure {
    /// Диапазон вне файла; в ответе — размер файла.
    Unsatisfiable(u64),
    Error(Error),
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Self::Error(e)
    }
}

impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        Self::Error(e.into())
    }
}

fn serve(
    src: Source<'_>,
    path: &str,
    query: Option<&str>,
    range: Option<&str>,
) -> Result<Body, Failure> {
    let (library, id, format, entry) =
        parse_path(path).ok_or(Error::InvalidInput("path".into()))?;
    if library != src.id() {
        return Err(Error::NotFound.into());
    }
    let file = src.path(id, format)?;
    if let Some(entry) = entry {
        if matches!(format, Format::Fb2 | Format::Fbz) {
            return fb2_part(src, id, format, &entry);
        }
        if !matches!(format, Format::Epub | Format::Cbz) {
            return Err(Error::NotFound.into());
        }
        if let Some(query) = query.filter(|q| !q.is_empty())
            && format == Format::Epub
        {
            return epub_part(src, id, &entry, query);
        }
        let mut zip = ZipArchive::new(BufReader::new(File::open(&file)?)).map_err(Error::from)?;
        let bytes = epub::read_entry(&mut zip, &entry, MAX_ENTRY_BYTES)?.ok_or(Error::NotFound)?;
        return Ok(Body {
            bytes,
            content_type: entry_type(&entry),
            range: None,
        });
    }
    if format == Format::Fbz {
        return Ok(Body {
            bytes: unzip_fb2(&file)?,
            content_type: book_type(format),
            range: None,
        });
    }
    let mut f = File::open(&file)?;
    let total = f.metadata()?.len();
    let Some(requested) = range.and_then(|r| parse_range(r, total)) else {
        let mut bytes = Vec::with_capacity(usize::try_from(total).unwrap_or(0));
        f.read_to_end(&mut bytes)?;
        return Ok(Body {
            bytes,
            content_type: book_type(format),
            range: None,
        });
    };
    let (start, end) = requested.ok_or(Failure::Unsatisfiable(total))?;
    f.seek(SeekFrom::Start(start))?;
    let len = end - start + 1;
    let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    f.take(len).read_to_end(&mut bytes)?;
    Ok(Body {
        bytes,
        content_type: book_type(format),
        range: Some((start, end, total)),
    })
}

/// Часть большого файла EPUB (`?piece=<n>`) или в какой части какой id (`?anchors`).
fn epub_part(src: Source<'_>, id: i64, entry: &str, query: &str) -> Result<Body, Failure> {
    let splits = split_cache(src, id, None)?;
    let (bytes, split) = splits.docs.get(entry).ok_or(Error::NotFound)?;
    if query == "anchors" {
        return Ok(Body {
            bytes: serde_json::to_vec(&split.anchors()).unwrap_or_default(),
            content_type: "application/json",
            range: None,
        });
    }
    let piece = query
        .strip_prefix("piece=")
        .and_then(|k| k.parse().ok())
        .ok_or_else(|| Error::InvalidInput("query".into()))?;
    Ok(Body {
        bytes: split.piece(bytes, piece).ok_or(Error::NotFound)?,
        content_type: entry_type(entry),
        range: None,
    })
}

/// Раздел (`~s/<n>`) или картинка (`~b/<id>`) книги FB2.
fn fb2_part(src: Source<'_>, id: i64, format: Format, part: &str) -> Result<Body, Failure> {
    let book = fb2_book(src, id, format)?;
    if let Some(index) = part.strip_prefix("~s/") {
        let index: usize = index.parse().map_err(|_| Error::NotFound)?;
        let html = book.sections.get(index).ok_or(Error::NotFound)?;
        return Ok(Body {
            bytes: html.as_bytes().to_vec(),
            content_type: "application/xhtml+xml; charset=utf-8",
            range: None,
        });
    }
    let binary = part
        .strip_prefix("~b/")
        .and_then(|name| book.binaries.get(name))
        .ok_or(Error::NotFound)?;
    Ok(Body {
        bytes: binary.data.clone(),
        content_type: image_type(&binary.content_type),
        range: None,
    })
}

/// Тип картинки из FB2 (там бывает что угодно) — из известных, иначе JPEG.
fn image_type(declared: &str) -> &'static str {
    match declared.trim().to_ascii_lowercase().as_str() {
        "image/png" => "image/png",
        "image/gif" => "image/gif",
        "image/webp" => "image/webp",
        "image/svg+xml" => "image/svg+xml",
        _ => "image/jpeg",
    }
}

/// FB2 из архива FB2.ZIP.
fn unzip_fb2(path: &Path) -> Result<Vec<u8>> {
    let mut zip = ZipArchive::new(BufReader::new(File::open(path)?))?;
    let index = (0..zip.len())
        .find(|&i| {
            zip.name_for_index(i)
                .and_then(std::result::Result::ok)
                .is_some_and(|n| n.to_lowercase().ends_with(".fb2"))
        })
        .ok_or_else(|| Error::InvalidBook("no .fb2 file in the archive".into()))?;
    let entry = zip.by_index(index)?;
    let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
    entry.take(MAX_ENTRY_BYTES).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// `/lib/12/EPUB/OEBPS/a%20b.xhtml` → ("lib", 12, EPUB, Some("OEBPS/a b.xhtml")).
fn parse_path(path: &str) -> Option<(&str, i64, Format, Option<String>)> {
    let mut parts = path.trim_start_matches('/').splitn(4, '/');
    let library = parts.next().filter(|l| !l.is_empty())?;
    let id = parts.next()?.parse().ok()?;
    let format = Format::from_code(parts.next()?)?;
    let entry = match parts.next() {
        None | Some("") => None,
        Some(raw) => Some(percent_decode(raw)?),
    };
    Some((library, id, format, entry))
}

/// Раскодирует %XX (UTF-8). None — испорченная последовательность.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Один диапазон из заголовка Range: начало и конец включительно.
/// None — заголовок не разобран (отдаём файл целиком); Some(None) — диапазон вне файла.
fn parse_range(header: &str, total: u64) -> Option<Option<(u64, u64)>> {
    let spec = header.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start, end) = spec.split_once('-')?;
    let (start, end) = (start.trim(), end.trim());
    let last = total.checked_sub(1);
    let range = if start.is_empty() {
        // «bytes=-500» — последние 500 байтов.
        let suffix: u64 = end.parse().ok()?;
        last.filter(|_| suffix > 0)
            .map(|last| (total.saturating_sub(suffix), last))
    } else {
        let start: u64 = start.parse().ok()?;
        let end = if end.is_empty() {
            last
        } else {
            let end: u64 = end.parse().ok()?;
            last.map(|last| end.min(last))
        };
        end.filter(|&end| start <= end).map(|end| (start, end))
    };
    Some(range)
}

fn book_type(format: Format) -> &'static str {
    match format {
        Format::Epub => "application/epub+zip",
        Format::Fb2 | Format::Fbz => "application/x-fictionbook+xml",
        Format::Pdf => "application/pdf",
        Format::Mobi | Format::Prc => "application/x-mobipocket-ebook",
        Format::Azw3 | Format::Azw => "application/vnd.amazon.ebook",
        Format::Cbz => "application/vnd.comicbook+zip",
    }
}

/// Тип файла из EPUB по расширению (сам foliate-js берёт тип из манифеста).
fn entry_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("xhtml" | "xht") => "application/xhtml+xml",
        Some("html" | "htm") => "text/html",
        Some("css") => "text/css",
        Some("xml" | "opf" | "ncx") => "application/xml",
        Some("svg") => "image/svg+xml",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("avif") => "image/avif",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_paths() {
        assert_eq!(
            parse_path("/L/12/EPUB"),
            Some(("L", 12, Format::Epub, None))
        );
        assert_eq!(parse_path("/L/12/FBZ/"), Some(("L", 12, Format::Fbz, None)));
        assert_eq!(
            parse_path("/L/3/EPUB/OEBPS/%D0%93%D0%BB%D0%B0%D0%B2%D0%B0%201.xhtml"),
            Some(("L", 3, Format::Epub, Some("OEBPS/Глава 1.xhtml".into())))
        );
        assert_eq!(parse_path("/L/x/EPUB"), None);
        assert_eq!(parse_path("//1/EPUB"), None);
        assert_eq!(parse_path("/L/1/DOC"), None);
        assert_eq!(parse_path("/L/1/EPUB/%Z1"), None);
    }

    #[test]
    fn parses_ranges() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some(Some((0, 99))));
        assert_eq!(parse_range("bytes=900-", 1000), Some(Some((900, 999))));
        assert_eq!(parse_range("bytes=900-5000", 1000), Some(Some((900, 999))));
        assert_eq!(parse_range("bytes=-100", 1000), Some(Some((900, 999))));
        assert_eq!(parse_range("bytes=-5000", 1000), Some(Some((0, 999))));
        assert_eq!(parse_range("bytes=1000-", 1000), Some(None));
        assert_eq!(parse_range("bytes=0-", 0), Some(None));
        assert_eq!(parse_range("bytes=5-1", 1000), Some(None));
        assert_eq!(parse_range("bytes=0-1,5-6", 1000), None);
        assert_eq!(parse_range("items=0-1", 1000), None);
    }
}

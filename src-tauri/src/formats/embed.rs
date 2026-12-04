//! Метаданные библиотеки в копии книги для устройства: EPUB — поля OPF и обложка, FB2 и
//! FB2.ZIP — title-info, publish-info и обложка. Файл в библиотеке не меняется. OPF и описание
//! FB2 правятся по месту: поля, которые ведёт библиотека, вырезаются и пишутся заново, остальное
//! (уникальный идентификатор, участники, свои поля) остаётся как было; прочие файлы архива
//! копируются как есть, без пересжатия.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, Write};
use std::path::Path;

use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};
use quick_xml::escape::escape;
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

use super::xml::{self, local_name, push_ref};
use super::{epub, fb2, fb2_genres, parse_date, parse_isbn};
use crate::error::{Error, Result};
use crate::text;

const MAX_XML_BYTES: u64 = 8 << 20;
const MAX_FB2_BYTES: u64 = 256 << 20;
const DC: &str = "http://purl.org/dc/elements/1.1/";
const OPF: &str = "http://www.idpf.org/2007/opf";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const UTF8_DECL: &str = r#"<?xml version="1.0" encoding="utf-8"?>"#;
const JPEG_QUALITY: u8 = 90;

/// Метаданные библиотеки для копии книги.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    pub title: String,
    /// Имя и ключ сортировки («Толстой, Лев Николаевич»).
    pub authors: Vec<(String, String)>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub tags: Vec<String>,
    /// Абзацы через пустую строку.
    pub description: Option<String>,
    pub publisher: Option<String>,
    pub language: Option<String>,
    /// «ГГГГ», «ГГГГ-ММ» или «ГГГГ-ММ-ДД».
    pub published: Option<String>,
    pub isbn: Option<String>,
    /// Оценка 0–5.
    pub rating: u8,
}

/// Обложка для книги: JPEG, PNG и GIF — как есть, остальные (WebP, BMP) — в JPEG: их
/// показывают не все читалки.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverImage {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub extension: &'static str,
}

impl CoverImage {
    /// None — картинку не удалось прочитать.
    pub fn new(bytes: Vec<u8>) -> Option<Self> {
        if let Some((mime, extension)) = image_type(&bytes) {
            return Some(Self {
                bytes,
                mime,
                extension,
            });
        }
        let image = image::load_from_memory(&bytes).ok()?.to_rgb8();
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
            .write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                ExtendedColorType::Rgb8,
            )
            .ok()?;
        Some(Self {
            bytes: jpeg,
            mime: "image/jpeg",
            extension: "jpg",
        })
    }
}

/// Тип картинки по первым байтам: только те, что показывают все читалки.
fn image_type(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("image/jpeg", "jpg"))
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("image/png", "png"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("image/gif", "gif"))
    } else {
        None
    }
}

// --- EPUB ---

/// Копия EPUB с метаданными `meta` и обложкой `cover` (None — обложка книги остаётся).
pub fn epub(source: &Path, meta: &Metadata, cover: Option<&CoverImage>) -> Result<Vec<u8>> {
    let file = File::open(source)?;
    let size = usize::try_from(file.metadata()?.len()).unwrap_or(0);
    let mut zip = ZipArchive::new(BufReader::new(file))?;
    let container = epub::read_entry(&mut zip, "META-INF/container.xml", MAX_XML_BYTES)?
        .ok_or_else(|| Error::InvalidBook("META-INF/container.xml not found".into()))?;
    let opf_path = epub::rootfile(&container)?;
    let opf_index = epub::entry_index(&zip, &opf_path)
        .ok_or_else(|| Error::InvalidBook(format!("{opf_path} not found")))?;
    let opf_name = entry_name(&zip, opf_index)?;
    let opf_bytes = epub::read_entry(&mut zip, &opf_name, MAX_XML_BYTES)?
        .ok_or_else(|| Error::InvalidBook(format!("{opf_path} not found")))?;
    let base = epub::parent(&opf_name).to_string();
    let current = epub::cover_image(&mut zip, &epub::parse_opf(&opf_bytes)?, &base);

    // Обложка: та же — не трогается; другая — заменяется по месту (пункт манифеста получает
    // тип новой картинки); у книги её не было — добавляется рядом с OPF.
    let mut opf_cover = OpfCover {
        path: current.as_ref().map(|(path, _)| path.as_str()),
        ..OpfCover::default()
    };
    let mut replace = None;
    let mut add = None;
    if let Some(cover) = cover {
        match &current {
            Some((_, bytes)) if *bytes == cover.bytes => {}
            Some((path, bytes)) => {
                replace = epub::entry_index(&zip, path);
                if image_type(bytes).map(|(mime, _)| mime) != Some(cover.mime) {
                    opf_cover.mime = Some(cover.mime);
                }
            }
            None => {
                let href = (1..)
                    .map(|n| match n {
                        1 => format!("burma-cover.{}", cover.extension),
                        n => format!("burma-cover-{n}.{}", cover.extension),
                    })
                    .find(|href| epub::entry_index(&zip, &format!("{base}{href}")).is_none())
                    .unwrap_or_default();
                add = Some(format!("{base}{href}"));
                opf_cover.added = Some((href, cover.mime));
            }
        }
    }
    let opf = rewrite_opf(&xml::decode(&opf_bytes), meta, &base, &opf_cover)?;

    // mimetype — первым и без сжатия, как требует EPUB.
    let mimetype = epub::read_entry(&mut zip, "mimetype", 256)?
        .unwrap_or_else(|| b"application/epub+zip".to_vec());
    let extra = cover.map_or(0, |c| c.bytes.len()) + opf.len();
    let mut out = ZipWriter::new(Cursor::new(Vec::with_capacity(size + extra)));
    out.start_file(
        "mimetype",
        options(CompressionMethod::Stored, DateTime::default()),
    )?;
    out.write_all(&mimetype)?;
    for i in 0..zip.len() {
        let name = entry_name(&zip, i)?;
        if name.eq_ignore_ascii_case("mimetype") {
            continue;
        }
        let time = zip.by_index_raw(i)?.last_modified().unwrap_or_default();
        if i == opf_index {
            out.start_file(name, options(CompressionMethod::Deflated, time))?;
            out.write_all(opf.as_bytes())?;
        } else if Some(i) == replace
            && let Some(cover) = cover
        {
            out.start_file(name, options(CompressionMethod::Stored, time))?;
            out.write_all(&cover.bytes)?;
        } else {
            out.raw_copy_file(zip.by_index_raw(i)?)?;
        }
    }
    if let (Some(path), Some(cover)) = (add, cover) {
        out.start_file(
            path,
            options(CompressionMethod::Stored, DateTime::default()),
        )?;
        out.write_all(&cover.bytes)?;
    }
    Ok(out.finish()?.into_inner())
}

fn options(method: CompressionMethod, time: DateTime) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(method)
        .last_modified_time(time)
}

fn entry_name<R: Read + Seek>(zip: &ZipArchive<R>, index: usize) -> Result<String> {
    Ok(zip
        .name_for_index(index)
        .ok_or_else(|| Error::InvalidBook("broken archive".into()))??
        .into_owned())
}

/// Родители элементов метаданных OPF (`dc-metadata` и `x-metadata` — старый OEB).
const META_PARENTS: [&str; 3] = ["metadata", "dc-metadata", "x-metadata"];

/// Элементы OPF, которые нужны для правки.
fn opf_track(path: &[String], local: &str) -> bool {
    let parent = path.last().map_or("", String::as_str);
    match local {
        "package" => path.is_empty(),
        "metadata" | "manifest" if parent == "package" => true,
        "item" if parent == "manifest" => true,
        _ => META_PARENTS.contains(&parent) && path.iter().any(|p| p == "metadata"),
    }
}

/// Обложка для OPF.
#[derive(Default)]
struct OpfCover<'a> {
    /// Картинка обложки в архиве (путь от корня), если она у книги есть.
    path: Option<&'a str>,
    /// Картинку заменили картинкой другого типа.
    mime: Option<&'static str>,
    /// Новая картинка: href от папки OPF и тип.
    added: Option<(String, &'static str)>,
}

/// Текст OPF с метаданными библиотеки.
fn rewrite_opf(text: &str, meta: &Metadata, base: &str, cover: &OpfCover<'_>) -> Result<String> {
    let Scan {
        nodes,
        mut ids,
        namespaces,
        decl,
    } = scan(text, &opf_track)?;
    let no_metadata = || Error::InvalidBook("no <metadata> in OPF".into());
    let package = nodes.iter().find(|n| n.local == "package");
    let epub3 = package
        .and_then(|p| p.attr("version"))
        .is_some_and(|v| v.trim().starts_with('3'));
    let unique = package.and_then(|p| p.attr("unique-identifier"));
    let md = nodes
        .iter()
        .find(|n| n.local == "metadata")
        .ok_or_else(no_metadata)?;
    if md.open_end == md.end {
        return Err(no_metadata());
    }
    let children: Vec<&Node> = nodes
        .iter()
        .filter(|n| META_PARENTS.contains(&n.parent.as_str()) && n.inside(md))
        .collect();

    // EPUB 3: уточнения элементов — `<meta refines="#id" property="…">`.
    let refined = |id: Option<&str>, property: &str| -> Option<&str> {
        let id = id?;
        children
            .iter()
            .find(|n| {
                n.attr("property") == Some(property)
                    && n.attr("refines").map(|r| r.trim_start_matches('#')) == Some(id)
            })
            .map(|n| n.text.trim())
    };
    // Авторы — как при импорте: участники с ролью aut или без роли, а если таких нет — все.
    let is_author = |n: &Node| {
        n.attr("role")
            .or_else(|| refined(n.attr("id"), "role"))
            .is_none_or(|r| r.trim().eq_ignore_ascii_case("aut"))
    };
    let any_author = children
        .iter()
        .any(|n| n.local == "creator" && is_author(n));
    let isbn_of = |n: &Node| {
        parse_isbn(
            &n.text,
            n.attr("scheme")
                .is_some_and(|s| s.eq_ignore_ascii_case("isbn")),
        )
    };
    // Уникальный идентификатор не трогается: по нему читалки узнают книгу, им зашифрованы шрифты.
    let uid = children
        .iter()
        .find(|n| n.local == "identifier" && unique.is_some() && n.attr("id") == unique);

    let mut dropped = vec![false; children.len()];
    let mut gone: HashSet<&str> = HashSet::new();
    for (k, n) in children.iter().enumerate() {
        let drop = match n.local.as_str() {
            "title" => !meta.title.trim().is_empty(),
            "creator" => !meta.authors.is_empty() && (!any_author || is_author(n)),
            "subject" | "description" | "publisher" | "date" => true,
            "language" => meta.language.is_some(),
            "identifier" => {
                n.attr("id") != unique.filter(|_| uid.is_some()) && isbn_of(n).is_some()
            }
            "meta" => match n.attr("name") {
                Some(name) => {
                    matches!(
                        name,
                        "calibre:series"
                            | "calibre:series_index"
                            | "calibre:rating"
                            | "calibre:title_sort"
                    ) || (name == "cover" && cover.added.is_some())
                }
                None => {
                    n.attr("refines").is_none()
                        && n.attr("property") == Some("belongs-to-collection")
                        && refined(n.attr("id"), "collection-type")
                            .is_none_or(|t| t.eq_ignore_ascii_case("series"))
                }
            },
            _ => false,
        };
        if drop {
            dropped[k] = true;
            gone.extend(n.attr("id"));
        }
    }
    // Уточнения вырезанных элементов (роль, file-as, номер в серии…) вырезаются с ними.
    loop {
        let mut more = false;
        for (k, n) in children.iter().enumerate() {
            if !dropped[k]
                && n.attr("refines")
                    .is_some_and(|r| gone.contains(r.trim_start_matches('#')))
            {
                dropped[k] = true;
                more = true;
                gone.extend(n.attr("id"));
            }
        }
        if !more {
            break;
        }
    }

    // Приставки: dc и opf (у атрибутов EPUB 2) — объявленные, иначе объявляются у <metadata>.
    let prefix = |uri: &str| {
        namespaces
            .iter()
            .find(|(u, p)| u == uri && !p.is_empty())
            .map(|(_, p)| format!("{p}:"))
    };
    let mut declare = String::new();
    let dc = prefix(DC).unwrap_or_else(|| {
        declare.push_str(&format!(" xmlns:dc=\"{DC}\""));
        "dc:".into()
    });
    let opf = if epub3 {
        String::new()
    } else {
        prefix(OPF).unwrap_or_else(|| {
            declare.push_str(&format!(" xmlns:opf=\"{OPF}\""));
            "opf:".into()
        })
    };
    let m = format!("{}meta", md.prefix());
    let indent = children
        .first()
        .and_then(|n| indent_before(text, n.start))
        .unwrap_or("    ");

    let mut lines: Vec<String> = Vec::new();
    if !meta.title.trim().is_empty() {
        lines.push(format!("<{dc}title>{}</{dc}title>", esc(meta.title.trim())));
    }
    for (n, (name, sort)) in meta.authors.iter().enumerate() {
        if epub3 {
            let id = fresh_id(&mut ids, &format!("burma-author-{}", n + 1), "");
            lines.push(format!(
                "<{dc}creator id=\"{id}\">{}</{dc}creator>",
                esc(name)
            ));
            lines.push(format!(
                "<{m} refines=\"#{id}\" property=\"role\" scheme=\"marc:relators\">aut</{m}>"
            ));
            if !sort.is_empty() {
                lines.push(format!(
                    "<{m} refines=\"#{id}\" property=\"file-as\">{}</{m}>",
                    esc(sort)
                ));
            }
        } else {
            let file_as = if sort.is_empty() {
                String::new()
            } else {
                format!(" {opf}file-as=\"{}\"", esc(sort))
            };
            lines.push(format!(
                "<{dc}creator {opf}role=\"aut\"{file_as}>{}</{dc}creator>",
                esc(name)
            ));
        }
    }
    if let Some(description) = &meta.description {
        lines.push(format!(
            "<{dc}description>{}</{dc}description>",
            esc(&html_paragraphs(description))
        ));
    }
    if let Some(publisher) = &meta.publisher {
        lines.push(format!("<{dc}publisher>{}</{dc}publisher>", esc(publisher)));
    }
    if let Some(date) = &meta.published {
        lines.push(format!("<{dc}date>{}</{dc}date>", esc(date)));
    }
    if let Some(language) = &meta.language {
        lines.push(format!("<{dc}language>{}</{dc}language>", esc(language)));
    }
    // ISBN: если уникальный идентификатор — другой ISBN, новый ставится перед ним (читалки
    // берут первый).
    let uid_isbn = uid.and_then(|n| isbn_of(n));
    let mut isbn_line = None;
    if let Some(isbn) = &meta.isbn
        && uid_isbn.as_deref() != Some(isbn.as_str())
    {
        isbn_line = Some(if epub3 {
            format!("<{dc}identifier>urn:isbn:{}</{dc}identifier>", esc(isbn))
        } else {
            format!(
                "<{dc}identifier {opf}scheme=\"ISBN\">{}</{dc}identifier>",
                esc(isbn)
            )
        });
    }
    for tag in &meta.tags {
        lines.push(format!("<{dc}subject>{}</{dc}subject>", esc(tag)));
    }
    if let Some(series) = &meta.series {
        if epub3 {
            let id = fresh_id(&mut ids, "burma-series", "");
            lines.push(format!(
                "<{m} property=\"belongs-to-collection\" id=\"{id}\">{}</{m}>",
                esc(series)
            ));
            lines.push(format!(
                "<{m} refines=\"#{id}\" property=\"collection-type\">series</{m}>"
            ));
            if let Some(index) = meta.series_index {
                lines.push(format!(
                    "<{m} refines=\"#{id}\" property=\"group-position\">{}</{m}>",
                    number(index)
                ));
            }
        }
        // Серию Calibre читают и читалки EPUB 3 (Kobo, KOReader, PocketBook).
        lines.push(format!(
            "<{m} name=\"calibre:series\" content=\"{}\"/>",
            esc(series)
        ));
        if let Some(index) = meta.series_index {
            lines.push(format!(
                "<{m} name=\"calibre:series_index\" content=\"{}\"/>",
                number(index)
            ));
        }
    }
    if meta.rating > 0 {
        lines.push(format!(
            "<{m} name=\"calibre:rating\" content=\"{}\"/>",
            u32::from(meta.rating.min(5)) * 2
        ));
    }
    // <meta name="cover">: по нему обложку находят читалки EPUB 2.
    let cover_item = cover.path.and_then(|path| {
        nodes.iter().find(|n| {
            n.local == "item"
                && n.attr("href")
                    .is_some_and(|h| epub::resolve(base, h).eq_ignore_ascii_case(path))
        })
    });
    let cover_id = match &cover.added {
        Some(_) => Some(fresh_id(&mut ids, "burma-cover", "")),
        None => cover_item.and_then(|n| n.attr("id")).map(str::to_string),
    };
    let has_cover_meta = children
        .iter()
        .enumerate()
        .any(|(k, n)| !dropped[k] && n.local == "meta" && n.attr("name") == Some("cover"));
    if let Some(id) = &cover_id
        && !has_cover_meta
    {
        lines.push(format!("<{m} name=\"cover\" content=\"{}\"/>", esc(id)));
    }

    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for (k, n) in children.iter().enumerate() {
        if dropped[k] {
            edits.push((space_before(text, n.start), n.end, String::new()));
        }
    }
    if !declare.is_empty() {
        let at = tag_end(text, md);
        edits.push((at, at, declare));
    }
    match (isbn_line, uid) {
        (Some(line), Some(uid)) if uid_isbn.is_some() => {
            edits.push((uid.start, uid.start, format!("{line}\n{indent}")));
        }
        (Some(line), _) => lines.insert(0, line),
        (None, _) => {}
    }
    let at = space_before(text, md.close);
    let block: String = lines.iter().map(|l| format!("\n{indent}{l}")).collect();
    edits.push((at, at, block));

    // Манифест: тип заменённой картинки, новая картинка.
    if let (Some(mime), Some(item)) = (cover.mime, cover_item) {
        match item.values.iter().find(|(key, ..)| key == "media-type") {
            Some(&(_, start, end)) => edits.push((start, end, mime.to_string())),
            None => {
                let at = tag_end(text, item);
                edits.push((at, at, format!(" media-type=\"{mime}\"")));
            }
        }
    }
    if let (Some((href, mime)), Some(id)) = (&cover.added, &cover_id) {
        let manifest = nodes
            .iter()
            .find(|n| n.local == "manifest" && n.open_end < n.end)
            .ok_or_else(|| Error::InvalidBook("no <manifest> in OPF".into()))?;
        let item_indent = nodes
            .iter()
            .find(|n| n.local == "item")
            .and_then(|n| indent_before(text, n.start))
            .unwrap_or(indent);
        let properties = if epub3 {
            " properties=\"cover-image\""
        } else {
            ""
        };
        let at = space_before(text, manifest.close);
        edits.push((
            at,
            at,
            format!(
                "\n{item_indent}<{p}item id=\"{id}\" href=\"{}\" media-type=\"{mime}\"{properties}/>",
                esc(href),
                p = manifest.prefix()
            ),
        ));
    }
    fix_declaration(text, decl, &mut edits);
    Ok(apply(text, edits))
}

/// OPF новой книги (конвертация) с метаданными библиотеки; `base` — папка OPF в архиве.
/// Обложку заготовка объявляет сама.
pub(crate) fn opf_metadata(text: &str, meta: &Metadata, base: &str) -> Result<String> {
    rewrite_opf(text, meta, base, &OpfCover::default())
}

/// FB2 новой книги (конвертация) с метаданными и обложкой библиотеки.
pub(crate) fn fb2_metadata(
    text: &str,
    meta: &Metadata,
    cover: Option<&CoverImage>,
) -> Result<String> {
    rewrite_fb2(text, meta, cover, true)
}

/// Описание библиотеки (абзацы через пустую строку) → HTML для dc:description, как у Calibre.
fn html_paragraphs(text: &str) -> String {
    text.split('\n')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| format!("<p>{}</p>", esc(p)))
        .collect()
}

// --- FB2 ---

/// Копия FB2 (байты файла) с метаданными и обложкой; текст — в UTF-8.
pub fn fb2(bytes: &[u8], meta: &Metadata, cover: Option<&CoverImage>) -> Result<Vec<u8>> {
    let (text, encoding) = xml::decode_detect(bytes);
    // Кодировка книги (кроме UTF-16) остаётся: русский текст из windows-1251 в UTF-8 вдвое больше.
    // Знаки метаданных, которых в ней нет, вписываются ссылками &#N;.
    let keep = encoding.filter(|&e| e != encoding_rs::UTF_8 && e.output_encoding() == e);
    let out = rewrite_fb2(&text, meta, cover, keep.is_none())?;
    Ok(match keep {
        Some(encoding) => encoding.encode(&out).0.into_owned(),
        None => out.into_bytes(),
    })
}

/// Копия FB2.ZIP: книга в архиве с метаданными и обложкой, остальные файлы — как есть.
pub fn fbz(source: &Path, meta: &Metadata, cover: Option<&CoverImage>) -> Result<Vec<u8>> {
    let file = File::open(source)?;
    let size = usize::try_from(file.metadata()?.len()).unwrap_or(0);
    let mut zip = ZipArchive::new(BufReader::new(file))?;
    let index = (0..zip.len())
        .find(|&i| {
            zip.name_for_index(i)
                .and_then(Result::ok)
                .is_some_and(|n| n.to_lowercase().ends_with(".fb2"))
        })
        .ok_or_else(|| Error::InvalidBook("no .fb2 file in the archive".into()))?;
    let name = entry_name(&zip, index)?;
    let (bytes, time) = {
        let entry = zip.by_index(index)?;
        let time = entry.last_modified().unwrap_or_default();
        let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
        entry.take(MAX_FB2_BYTES).read_to_end(&mut bytes)?;
        (bytes, time)
    };
    let book = fb2(&bytes, meta, cover)?;
    drop(bytes);
    let mut out = ZipWriter::new(Cursor::new(Vec::with_capacity(size)));
    for i in 0..zip.len() {
        if i == index {
            out.start_file(name.as_str(), options(CompressionMethod::Deflated, time))?;
            out.write_all(&book)?;
        } else {
            out.raw_copy_file(zip.by_index_raw(i)?)?;
        }
    }
    Ok(out.finish()?.into_inner())
}

/// Элементы FB2, которые нужны для правки.
fn fb2_track(path: &[String], local: &str) -> bool {
    let parent = path.last().map_or("", String::as_str);
    let grand = path.len().checked_sub(2).map_or("", |i| path[i].as_str());
    match parent {
        "" => true,
        "FictionBook" => matches!(local, "description" | "binary"),
        "description" => matches!(local, "title-info" | "document-info" | "publish-info"),
        "title-info" | "publish-info" => grand == "description",
        "author" => grand == "title-info",
        "coverpage" => grand == "title-info" && local == "image",
        _ => false,
    }
}

/// Порядок элементов title-info по схеме FB2.
const TITLE_INFO: [&str; 11] = [
    "genre",
    "author",
    "book-title",
    "annotation",
    "keywords",
    "date",
    "coverpage",
    "lang",
    "src-lang",
    "translator",
    "sequence",
];

const PUBLISH_INFO: [&str; 6] = ["book-name", "publisher", "city", "year", "isbn", "sequence"];

/// Текст FB2 с метаданными библиотеки; `utf8` — будет записан в UTF-8 (объявление исправляется).
fn rewrite_fb2(
    text: &str,
    meta: &Metadata,
    cover: Option<&CoverImage>,
    utf8: bool,
) -> Result<String> {
    let Scan {
        nodes,
        mut ids,
        namespaces,
        decl,
    } = scan(text, &fb2_track)?;
    let invalid = || Error::InvalidBook("no <title-info> in FB2".into());
    let root = nodes
        .iter()
        .find(|n| n.parent.is_empty() && n.open_end < n.end)
        .ok_or_else(invalid)?;
    let info = nodes
        .iter()
        .find(|n| n.local == "title-info" && n.parent == "description" && n.open_end < n.end)
        .ok_or_else(invalid)?;
    let p = info.prefix();
    let kids: Vec<&Node> = nodes
        .iter()
        .filter(|n| n.parent == "title-info" && n.inside(info))
        .collect();
    let of = |name: &'static str| kids.iter().copied().filter(move |n| n.local == name);
    let raw = |n: &Node| n.raw(text).to_string();
    let mut parts: Vec<String> = Vec::new();

    // Жанры — теги с кодом жанра FB2; без них остаются прежние: жанр в FB2 обязателен.
    let mut codes: Vec<&str> = Vec::new();
    let mut words: Vec<&str> = Vec::new();
    for tag in &meta.tags {
        match genre_code(tag) {
            Some(code) if !codes.contains(&code) => codes.push(code),
            Some(_) => {}
            None => words.push(tag),
        }
    }
    if codes.is_empty() {
        parts.extend(of("genre").map(raw));
    } else {
        parts.extend(
            codes
                .iter()
                .map(|code| format!("<{p}genre>{}</{p}genre>", esc(code))),
        );
    }
    // Авторы: прежний элемент, если имя то же (в нём бывают id, адрес, почта), иначе новый.
    if meta.authors.is_empty() {
        parts.extend(of("author").map(raw));
    } else {
        let originals: Vec<(&Node, Option<String>)> =
            of("author").map(|a| (a, author_name(&nodes, a))).collect();
        for (name, sort) in &meta.authors {
            match originals
                .iter()
                .find(|(_, original)| original.as_deref() == Some(name.as_str()))
            {
                Some((node, _)) => parts.push(raw(node)),
                None => parts.push(author_xml(p, name, sort)),
            }
        }
    }
    if meta.title.trim().is_empty() {
        parts.extend(of("book-title").map(raw));
    } else {
        parts.push(format!(
            "<{p}book-title>{}</{p}book-title>",
            esc(meta.title.trim())
        ));
    }
    // Аннотация: прежняя, если текст тот же (в ней бывает оформление), иначе абзацы описания.
    if let Some(description) = &meta.description {
        match of("annotation").next() {
            Some(a) if fb2::paragraphs(&a.text) == *description => parts.push(raw(a)),
            _ => {
                let paragraphs: String = description
                    .split('\n')
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|l| format!("<{p}p>{}</{p}p>", esc(l)))
                    .collect();
                parts.push(format!("<{p}annotation>{paragraphs}</{p}annotation>"));
            }
        }
    }
    // Ключевые слова: прежние и теги без кода жанра.
    let mut keywords: Vec<String> = of("keywords")
        .flat_map(|k| k.text.split(',').map(text::clean).collect::<Vec<_>>())
        .filter(|w| !w.is_empty())
        .collect();
    for word in words {
        if !keywords
            .iter()
            .any(|k| k.to_lowercase() == word.to_lowercase())
        {
            keywords.push(word.to_string());
        }
    }
    if !keywords.is_empty() {
        parts.push(format!(
            "<{p}keywords>{}</{p}keywords>",
            esc(&keywords.join(", "))
        ));
    }
    if let Some(date) = &meta.published {
        let same = of("date").next().filter(|d| {
            d.attr("value")
                .and_then(parse_date)
                .or_else(|| parse_date(&d.text))
                .as_deref()
                == Some(date.as_str())
        });
        parts.push(match same {
            Some(d) => raw(d),
            None if date.len() == 10 => format!("<{p}date value=\"{0}\">{0}</{p}date>", esc(date)),
            None => format!("<{p}date>{}</{p}date>", esc(date)),
        });
    }

    // Обложка: картинка в <binary>, на неё ссылается <coverpage>.
    let mut binary_edit = None;
    let mut binary_add = None;
    match cover {
        None => parts.extend(of("coverpage").map(raw)),
        Some(cover) => {
            let page = of("coverpage").next();
            let href = page
                .and_then(|c| {
                    nodes
                        .iter()
                        .find(|n| n.local == "image" && n.parent == "coverpage" && n.inside(c))
                })
                .and_then(|image| image.attr("href"))
                .map(|h| h.trim_start_matches('#'))
                .filter(|h| !h.is_empty());
            let binary = href.and_then(|id| {
                nodes
                    .iter()
                    .find(|n| n.local == "binary" && n.attr("id") == Some(id))
            });
            match (page, href, binary) {
                (Some(page), Some(id), Some(binary)) => {
                    parts.push(raw(page));
                    let same = decode_binary(&text[binary.open_end..binary.close])
                        .is_some_and(|old| old == cover.bytes);
                    if !same {
                        binary_edit = Some((binary.start, binary.end, binary_xml(p, id, cover)));
                    }
                }
                // Ссылка на картинку, которой нет в книге.
                (Some(page), Some(id), None) => {
                    parts.push(raw(page));
                    binary_add = Some(binary_xml(p, id, cover));
                }
                _ => {
                    let id = fresh_id(&mut ids, "cover", &format!(".{}", cover.extension));
                    let image = match namespaces.iter().find(|(u, x)| u == XLINK && !x.is_empty()) {
                        Some((_, x)) => format!("<{p}image {x}:href=\"#{id}\"/>"),
                        None => format!("<{p}image xmlns:l=\"{XLINK}\" l:href=\"#{id}\"/>"),
                    };
                    parts.push(format!("<{p}coverpage>{image}</{p}coverpage>"));
                    binary_add = Some(binary_xml(p, &id, cover));
                }
            }
        }
    }
    match &meta.language {
        Some(language) => parts.push(format!("<{p}lang>{}</{p}lang>", esc(language))),
        None => parts.extend(of("lang").map(raw)),
    }
    parts.extend(of("src-lang").map(raw));
    parts.extend(of("translator").map(raw));
    if let Some(series) = &meta.series {
        let first = of("sequence").next();
        let same = first.filter(|s| {
            s.attr("name").map(text::clean).as_deref() == Some(series.as_str())
                && s.attr("number").and_then(|n| n.trim().parse::<f64>().ok()) == meta.series_index
        });
        parts.push(match same {
            Some(s) => raw(s),
            None => {
                let number = meta
                    .series_index
                    .map(|i| format!(" number=\"{}\"", number(i)))
                    .unwrap_or_default();
                format!("<{p}sequence name=\"{}\"{number}/>", esc(series))
            }
        });
    }
    parts.extend(
        kids.iter()
            .filter(|n| !TITLE_INFO.contains(&n.local.as_str()))
            .map(|n| raw(n)),
    );
    let mut edits = vec![(info.open_end, info.close, block(text, info, &kids, &parts))];

    // publish-info: издатель и ISBN библиотеки, остальное — как было.
    let publish = nodes
        .iter()
        .find(|n| n.local == "publish-info" && n.parent == "description");
    match publish {
        Some(publish) => {
            let kids: Vec<&Node> = nodes
                .iter()
                .filter(|n| n.parent == "publish-info" && n.inside(publish))
                .collect();
            let of = |name: &'static str| kids.iter().copied().filter(move |n| n.local == name);
            let mut parts: Vec<String> = of("book-name").map(raw).collect();
            if let Some(publisher) = &meta.publisher {
                parts.push(format!("<{p}publisher>{}</{p}publisher>", esc(publisher)));
            }
            parts.extend(of("city").map(raw));
            parts.extend(of("year").map(raw));
            if let Some(isbn) = &meta.isbn {
                // Прежний ISBN с теми же цифрами остаётся (в нём дефисы).
                match of("isbn")
                    .find(|n| parse_isbn(&n.text, true).as_deref() == Some(isbn.as_str()))
                {
                    Some(n) => parts.push(raw(n)),
                    None => parts.push(format!("<{p}isbn>{}</{p}isbn>", esc(isbn))),
                }
            }
            parts.extend(of("sequence").map(raw));
            parts.extend(
                kids.iter()
                    .filter(|n| !PUBLISH_INFO.contains(&n.local.as_str()))
                    .map(|n| raw(n)),
            );
            let content = block(text, publish, &kids, &parts);
            if publish.open_end == publish.end {
                let element = format!("<{p}publish-info>{content}</{p}publish-info>");
                edits.push((publish.start, publish.end, element));
            } else {
                edits.push((publish.open_end, publish.close, content));
            }
        }
        None if meta.publisher.is_some() || meta.isbn.is_some() => {
            let after = nodes
                .iter()
                .find(|n| n.local == "document-info" && n.parent == "description")
                .unwrap_or(info);
            let indent = indent_before(text, after.start).unwrap_or("");
            let mut element = format!("\n{indent}<{p}publish-info>");
            if let Some(publisher) = &meta.publisher {
                element.push_str(&format!("<{p}publisher>{}</{p}publisher>", esc(publisher)));
            }
            if let Some(isbn) = &meta.isbn {
                element.push_str(&format!("<{p}isbn>{}</{p}isbn>", esc(isbn)));
            }
            element.push_str(&format!("</{p}publish-info>"));
            edits.push((after.end, after.end, element));
        }
        None => {}
    }
    if let Some(edit) = binary_edit {
        edits.push(edit);
    }
    if let Some(binary) = binary_add {
        let indent = nodes
            .iter()
            .find(|n| n.local == "binary")
            .or(nodes.iter().find(|n| n.local == "description"))
            .and_then(|n| indent_before(text, n.start))
            .unwrap_or("");
        let at = space_before(text, root.close);
        edits.push((at, at, format!("\n{indent}{binary}")));
    }
    if utf8 {
        fix_declaration(text, decl, &mut edits);
    }
    Ok(apply(text, edits))
}

/// Код жанра FB2 для тега: название жанра или сам код (незнакомые коды импорт оставляет как есть).
fn genre_code(tag: &str) -> Option<&str> {
    fb2_genres::code(tag).or_else(|| {
        let tag = tag.trim();
        (tag.len() > 1
            && tag
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        .then_some(tag)
    })
}

/// Имя автора из элемента <author>, как его собирает импорт.
fn author_name(nodes: &[Node], author: &Node) -> Option<String> {
    let mut parts = fb2::AuthorParts::default();
    for n in nodes
        .iter()
        .filter(|n| n.parent == "author" && n.inside(author))
    {
        let slot = match n.local.as_str() {
            "first-name" => &mut parts.first,
            "middle-name" => &mut parts.middle,
            "last-name" => &mut parts.last,
            "nickname" => &mut parts.nick,
            _ => continue,
        };
        *slot = text::clean(&n.text);
    }
    parts.into_author().map(|a| a.name)
}

/// Новый элемент <author>: фамилия и имя — из ключа сортировки «Фамилия, Имя Отчество», если он
/// про то же имя, иначе последнее слово имени — фамилия.
fn author_xml(p: &str, name: &str, sort: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let (first, middle, last) = match sort.split_once(',') {
        Some((last, given))
            if !given.trim().is_empty()
                && text::clean(&format!("{given} {last}")) == text::clean(name) =>
        {
            let mut given = given.split_whitespace();
            let first = given.next().unwrap_or_default().to_string();
            (
                first,
                given.collect::<Vec<_>>().join(" "),
                last.trim().to_string(),
            )
        }
        _ => match words.as_slice() {
            [] => return String::new(),
            [only] => (String::new(), String::new(), (*only).to_string()),
            [first, middle @ .., last] => {
                ((*first).to_string(), middle.join(" "), (*last).to_string())
            }
        },
    };
    let mut x = format!("<{p}author>");
    if !first.is_empty() {
        x.push_str(&format!("<{p}first-name>{}</{p}first-name>", esc(&first)));
    }
    if !middle.is_empty() {
        x.push_str(&format!(
            "<{p}middle-name>{}</{p}middle-name>",
            esc(&middle)
        ));
    }
    x.push_str(&format!(
        "<{p}last-name>{}</{p}last-name></{p}author>",
        esc(&last)
    ));
    x
}

fn binary_xml(p: &str, id: &str, cover: &CoverImage) -> String {
    format!(
        "<{p}binary id=\"{}\" content-type=\"{}\">{}</{p}binary>",
        esc(id),
        cover.mime,
        base64::engine::general_purpose::STANDARD.encode(&cover.bytes)
    )
}

fn decode_binary(base64: &str) -> Option<Vec<u8>> {
    let compact: Vec<u8> = base64
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    base64::engine::general_purpose::STANDARD
        .decode(compact)
        .ok()
}

/// Новое содержимое элемента из частей — с теми же отступами, что у прежних детей.
fn block(text: &str, parent: &Node, kids: &[&Node], parts: &[String]) -> String {
    let lead = kids
        .first()
        .map(|n| &text[parent.open_end..n.start])
        .filter(|s| s.trim().is_empty())
        .unwrap_or("");
    let tail = kids
        .last()
        .map(|n| &text[n.end..parent.close])
        .filter(|s| s.trim().is_empty())
        .unwrap_or("");
    let mut out = String::new();
    for part in parts.iter().filter(|p| !p.is_empty()) {
        out.push_str(lead);
        out.push_str(part);
    }
    out.push_str(tail);
    out
}

// --- Разбор и правка XML по месту ---

/// Элемент XML: где он в тексте и что в нём.
#[derive(Debug, Default)]
struct Node {
    /// Начало элемента, конец открывающего тега, начало закрывающего и конец элемента
    /// (у пустого элемента три последних совпадают).
    start: usize,
    open_end: usize,
    close: usize,
    end: usize,
    /// Имя с приставкой («dc:title») и без неё.
    name: String,
    local: String,
    parent: String,
    /// Атрибуты по локальному имени.
    attrs: Vec<(String, String)>,
    /// Где в тексте значения атрибутов: имя, начало и конец.
    values: Vec<(String, usize, usize)>,
    /// Текст внутри (у контейнеров не собирается).
    text: String,
    collect: bool,
}

impl Node {
    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Приставка имени с двоеточием («opf:») или пустая строка.
    fn prefix(&self) -> &str {
        self.name.find(':').map_or("", |i| &self.name[..=i])
    }

    fn raw<'a>(&self, text: &'a str) -> &'a str {
        &text[self.start..self.end]
    }

    fn inside(&self, outer: &Node) -> bool {
        self.start >= outer.open_end && self.end <= outer.close
    }
}

/// Элементы, текст которых не нужен (в корне FB2 — вся книга).
const CONTAINERS: [&str; 13] = [
    "FictionBook",
    "description",
    "title-info",
    "document-info",
    "publish-info",
    "binary",
    "author",
    "coverpage",
    "package",
    "metadata",
    "manifest",
    "dc-metadata",
    "x-metadata",
];

/// Концы абзацев в аннотации FB2: перевод строки, как при импорте.
const BREAKS: [&str; 4] = ["p", "v", "subtitle", "empty-line"];

#[derive(Debug, Default)]
struct Scan {
    nodes: Vec<Node>,
    /// id всех элементов документа.
    ids: HashSet<String>,
    /// Объявленные пространства имён: адрес и приставка (пустая — по умолчанию).
    namespaces: Vec<(String, String)>,
    /// Объявление XML (`<?xml …?>`): начало и конец.
    decl: Option<(usize, usize)>,
}

/// Разбирает `text`; `track(путь, имя)` — запомнить ли элемент (путь — локальные имена предков).
fn scan(text: &str, track: &dyn Fn(&[String], &str) -> bool) -> Result<Scan> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().check_end_names = false;
    let mut out = Scan::default();
    let mut path: Vec<String> = Vec::new();
    // Узел каждого открытого элемента (None — элемент не запоминается).
    let mut open: Vec<Option<usize>> = Vec::new();
    let position = |p: u64| usize::try_from(p).unwrap_or(usize::MAX).min(text.len());
    let base = text.as_ptr() as usize;
    // Ближайший запомненный предок, текст которого собирается.
    let collector = |open: &[Option<usize>], nodes: &[Node]| {
        open.iter()
            .rev()
            .flatten()
            .next()
            .copied()
            .filter(|&i| nodes[i].collect)
    };
    loop {
        let before = position(reader.buffer_position());
        let event = reader.read_event()?;
        let after = position(reader.buffer_position());
        match &event {
            Event::Decl(_) => out.decl = Some((before, after)),
            Event::Start(e) | Event::Empty(e) => {
                let local = local_name(e);
                let tracked = track(&path, &local);
                let mut node = Node {
                    start: before,
                    open_end: after,
                    close: after,
                    end: after,
                    ..Node::default()
                };
                for a in e.attributes().with_checks(false).flatten() {
                    let value = a
                        .normalized_value(XmlVersion::Implicit1_0)
                        .map(Cow::into_owned)
                        .unwrap_or_default();
                    let key = a.key.as_ref();
                    if key == "xmlns" {
                        out.namespaces.push((value.clone(), String::new()));
                    } else if let Some(prefix) = key.strip_prefix("xmlns:") {
                        out.namespaces.push((value.clone(), prefix.to_string()));
                    }
                    let local_key = a.key.local_name().as_ref().to_string();
                    if local_key == "id" {
                        out.ids.insert(value.clone());
                    }
                    if tracked {
                        if let Cow::Borrowed(raw) = &a.value {
                            let start = (raw.as_ptr() as usize).wrapping_sub(base);
                            if start
                                .checked_add(raw.len())
                                .is_some_and(|e| e <= text.len())
                            {
                                node.values
                                    .push((local_key.clone(), start, start + raw.len()));
                            }
                        }
                        node.attrs.push((local_key, value));
                    }
                }
                let index = tracked.then(|| {
                    node.name = e.name().as_ref().to_string();
                    node.collect = !CONTAINERS.contains(&local.as_str());
                    node.local = local.clone();
                    node.parent = path.last().cloned().unwrap_or_default();
                    out.nodes.push(node);
                    out.nodes.len() - 1
                });
                if matches!(event, Event::Start(_)) {
                    path.push(local);
                    open.push(index);
                }
            }
            Event::End(e) => {
                let local = e.local_name().as_ref().to_string();
                // Несбалансированные теги: закрывается всё до совпадающего.
                if let Some(pos) = path.iter().rposition(|p| *p == local) {
                    for (depth, index) in open.iter().enumerate().skip(pos) {
                        if let Some(i) = *index {
                            let node = &mut out.nodes[i];
                            node.close = before;
                            node.end = if depth == pos { after } else { before };
                        }
                    }
                    path.truncate(pos);
                    open.truncate(pos);
                    if BREAKS.contains(&local.as_str())
                        && let Some(i) = collector(&open, &out.nodes)
                    {
                        out.nodes[i].text.push('\n');
                    }
                }
            }
            Event::Text(t) => {
                if let Some(i) = collector(&open, &out.nodes) {
                    out.nodes[i].text.push_str(&t.xml10_content());
                }
            }
            Event::CData(t) => {
                if let Some(i) = collector(&open, &out.nodes) {
                    out.nodes[i].text.push_str(t);
                }
            }
            Event::GeneralRef(r) => {
                if let Some(i) = collector(&open, &out.nodes) {
                    push_ref(&mut out.nodes[i].text, r);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// Объявление XML с кодировкой не UTF-8 заменяется: текст уходит в UTF-8.
fn fix_declaration(
    text: &str,
    decl: Option<(usize, usize)>,
    edits: &mut Vec<(usize, usize, String)>,
) {
    if let Some((start, end)) = decl {
        let utf8 = xml::declared_encoding(&text.as_bytes()[start..end]).is_none_or(|label| {
            encoding_rs::Encoding::for_label(label.trim().as_bytes()) == Some(encoding_rs::UTF_8)
        });
        if !utf8 {
            edits.push((start, end, UTF8_DECL.to_string()));
        }
    }
}

/// Применяет правки (начало, конец, новый текст); правки не пересекаются.
fn apply(text: &str, mut edits: Vec<(usize, usize, String)>) -> String {
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    let extra: usize = edits.iter().map(|(_, _, s)| s.len()).sum();
    let mut out = String::with_capacity(text.len() + extra);
    let mut at = 0;
    for (start, end, with) in edits {
        let start = start.max(at);
        out.push_str(&text[at..start]);
        out.push_str(&with);
        at = end.max(start);
    }
    out.push_str(&text[at..]);
    out
}

fn esc(s: &str) -> String {
    escape(s).into_owned()
}

/// Номер в серии: «3», «1.5».
fn number(index: f64) -> String {
    if index.fract() == 0.0 && index.abs() < 1e15 {
        format!("{index:.0}")
    } else {
        index.to_string()
    }
}

/// id, которого ещё нет в документе: `stem suffix`, `stem-2 suffix`…
fn fresh_id(ids: &mut HashSet<String>, stem: &str, suffix: &str) -> String {
    let mut id = format!("{stem}{suffix}");
    let mut n = 1;
    while ids.contains(&id) {
        n += 1;
        id = format!("{stem}-{n}{suffix}");
    }
    ids.insert(id.clone());
    id
}

/// Позиция перед пробелами и переводами строк, которые стоят перед `pos`.
fn space_before(text: &str, pos: usize) -> usize {
    text[..pos].trim_end_matches([' ', '\t', '\r', '\n']).len()
}

/// Отступ строки, в которой начинается элемент (None — перед элементом в строке не пробелы).
fn indent_before(text: &str, pos: usize) -> Option<&str> {
    let line = text[..pos].rfind('\n').map_or(0, |i| i + 1);
    let indent = &text[line..pos];
    indent
        .chars()
        .all(|c| c == ' ' || c == '\t')
        .then_some(indent)
}

/// Место для нового атрибута: перед `>` или `/>` открывающего тега.
fn tag_end(text: &str, node: &Node) -> usize {
    if text[..node.open_end].ends_with("/>") {
        node.open_end - 2
    } else {
        node.open_end - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::BookMeta;

    fn library_meta() -> Metadata {
        Metadata {
            title: "Война и мир".into(),
            authors: vec![
                (
                    "Лев Николаевич Толстой".into(),
                    "Толстой, Лев Николаевич".into(),
                ),
                ("Jane Doe".into(), "Doe, Jane".into()),
            ],
            series: Some("Эпопеи".into()),
            series_index: Some(3.0),
            tags: vec!["Космическая фантастика".into(), "Любимое".into()],
            description: Some("Первый абзац.\n\nВторой & <третий>.".into()),
            publisher: Some("Наука".into()),
            language: Some("ru".into()),
            published: Some("1869-01-01".into()),
            isbn: Some("9785170000001".into()),
            rating: 4,
        }
    }

    /// Разобранная копия совпадает с метаданными библиотеки.
    fn assert_same(parsed: &BookMeta, meta: &Metadata) {
        assert_eq!(parsed.title.as_deref(), Some(meta.title.as_str()));
        let authors: Vec<(String, String)> = parsed
            .authors
            .iter()
            .map(|a| (a.name.clone(), a.sort.clone().unwrap_or_default()))
            .collect();
        assert_eq!(authors, meta.authors);
        assert_eq!(parsed.series, meta.series);
        assert_eq!(parsed.series_index, meta.series_index);
        assert_eq!(parsed.description, meta.description);
        assert_eq!(parsed.publisher, meta.publisher);
        assert_eq!(parsed.language, meta.language);
        assert_eq!(parsed.published, meta.published);
        assert_eq!(parsed.isbn, meta.isbn);
    }

    fn well_formed(text: &str) {
        let mut reader = Reader::from_str(text);
        loop {
            match reader.read_event() {
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(e) => panic!("{e}: {text}"),
            }
        }
    }

    const OPF2: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:title>Капитанская дочка</dc:title>
    <dc:creator opf:role="aut" opf:file-as="Пушкин, Александр Сергеевич">Александр Сергеевич Пушкин</dc:creator>
    <dc:creator opf:role="edt">Редактор Редакторов</dc:creator>
    <dc:subject>Классика</dc:subject>
    <dc:description>&lt;p&gt;Береги честь смолоду.&lt;/p&gt;</dc:description>
    <dc:publisher>Азбука</dc:publisher>
    <dc:language>ru</dc:language>
    <dc:date>1836-12-22</dc:date>
    <dc:rights>Общественное достояние</dc:rights>
    <dc:identifier id="uid" opf:scheme="ISBN">978-5-389-01006-8</dc:identifier>
    <dc:identifier opf:scheme="uuid">urn:uuid:1234</dc:identifier>
    <meta name="calibre:series" content="Повести Пушкина"/>
    <meta name="calibre:series_index" content="2"/>
    <meta name="calibre:rating" content="8"/>
    <meta name="cover" content="cover-img"/>
    <meta name="calibre:user_categories" content="{}"/>
  </metadata>
  <manifest>
    <item id="cover-img" href="images/cover%201.png" media-type="image/png"/>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"##;

    #[test]
    fn rewrites_epub2_metadata_in_place() {
        let meta = library_meta();
        let cover = OpfCover {
            path: Some("OEBPS/images/cover 1.png"),
            mime: Some("image/jpeg"),
            added: None,
        };
        let out = rewrite_opf(OPF2, &meta, "OEBPS/", &cover).unwrap();
        well_formed(&out);
        let parsed = epub::parse_opf(out.as_bytes()).unwrap().meta;
        assert_same(&parsed, &meta);
        assert_eq!(parsed.rating, Some(4));
        assert_eq!(parsed.tags, meta.tags);
        // Уникальный идентификатор, участники и свои поля остаются; новый ISBN — перед прежним.
        for kept in [
            r#"<dc:identifier id="uid" opf:scheme="ISBN">978-5-389-01006-8</dc:identifier>"#,
            r#"<dc:identifier opf:scheme="uuid">urn:uuid:1234</dc:identifier>"#,
            r#"<dc:creator opf:role="edt">Редактор Редакторов</dc:creator>"#,
            "<dc:rights>Общественное достояние</dc:rights>",
            r#"<meta name="calibre:user_categories" content="{}"/>"#,
        ] {
            assert!(out.contains(kept), "{kept}\n{out}");
        }
        assert!(
            out.find("9785170000001").unwrap() < out.find("978-5-389-01006-8").unwrap(),
            "{out}"
        );
        for gone in [
            "Капитанская дочка",
            "Азбука",
            "Повести Пушкина",
            "1836",
            "Классика",
        ] {
            assert!(!out.contains(gone), "{gone}\n{out}");
        }
        assert_eq!(out.matches(r#"<meta name="cover""#).count(), 1);
        // Картинку обложки заменили JPEG — у пункта манифеста новый тип.
        assert!(out.contains(
            r#"<item id="cover-img" href="images/cover%201.png" media-type="image/jpeg"/>"#
        ));
        assert!(out.contains(r#"<dc:creator opf:role="aut" opf:file-as="Толстой, Лев Николаевич">Лев Николаевич Толстой</dc:creator>"#));
        // Отступы прежние: каждый элемент — на своей строке.
        assert!(
            out.contains("\n    <dc:title>Война и мир</dc:title>\n"),
            "{out}"
        );
        assert!(out.contains("\n  </metadata>"), "{out}");
    }

    const OPF3: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">urn:uuid:5e1a</dc:identifier>
    <dc:title id="t1">Pride and Prejudice</dc:title>
    <meta refines="#t1" property="title-type">main</meta>
    <dc:creator id="c1">Jane Austen</dc:creator>
    <meta refines="#c1" property="role" scheme="marc:relators">aut</meta>
    <meta refines="#c1" property="file-as">Austen, Jane</meta>
    <dc:creator id="c2">Some Illustrator</dc:creator>
    <meta refines="#c2" property="role" scheme="marc:relators">ill</meta>
    <dc:language>en</dc:language>
    <meta property="belongs-to-collection" id="s1">Classics</meta>
    <meta refines="#s1" property="collection-type">series</meta>
    <meta refines="#s1" property="group-position">3</meta>
    <meta property="dcterms:modified">2020-01-01T00:00:00Z</meta>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="burma-author-1" href="a.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="nav"/></spine>
</package>"##;

    #[test]
    fn rewrites_epub3_metadata_with_refines() {
        let meta = library_meta();
        let cover = OpfCover {
            path: None,
            mime: None,
            added: Some(("burma-cover.jpg".into(), "image/jpeg")),
        };
        let out = rewrite_opf(OPF3, &meta, "OPS/", &cover).unwrap();
        well_formed(&out);
        let parsed = epub::parse_opf(out.as_bytes()).unwrap().meta;
        assert_same(&parsed, &meta);
        for kept in [
            r#"<dc:identifier id="id">urn:uuid:5e1a</dc:identifier>"#,
            r#"<dc:creator id="c2">Some Illustrator</dc:creator>"#,
            r##"<meta refines="#c2" property="role" scheme="marc:relators">ill</meta>"##,
            r#"<meta property="dcterms:modified">2020-01-01T00:00:00Z</meta>"#,
            "urn:isbn:9785170000001",
            r#"<meta property="belongs-to-collection" id="burma-series">Эпопеи</meta>"#,
            r##"<meta refines="#burma-series" property="group-position">3</meta>"##,
            r#"<item id="burma-cover" href="burma-cover.jpg" media-type="image/jpeg" properties="cover-image"/>"#,
            r#"<meta name="cover" content="burma-cover"/>"#,
        ] {
            assert!(out.contains(kept), "{kept}\n{out}");
        }
        for gone in ["Pride", "Austen", "title-type", "Classics", "#s1", "#c1"] {
            assert!(!out.contains(gone), "{gone}\n{out}");
        }
        // id авторов не совпадают с id в книге.
        assert!(
            out.contains(r#"<dc:creator id="burma-author-1-2">"#),
            "{out}"
        );
    }

    fn fb2_source(cover: &[u8]) -> String {
        format!(
            r##"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
 <description>
  <title-info>
   <genre>sf_social</genre>
   <author><first-name>Лев</first-name><middle-name>Николаевич</middle-name><last-name>Толстой</last-name><id>42</id></author>
   <author><first-name>Старый</first-name><last-name>Автор</last-name></author>
   <book-title>Старое название</book-title>
   <annotation><p>Первый абзац.</p><p>Второй &amp; &lt;третий&gt;.</p></annotation>
   <keywords>старое, слово</keywords>
   <date value="1869-01-01">1869</date>
   <coverpage><image l:href="#cover.png"/></coverpage>
   <lang>en</lang>
   <translator><nickname>Переводчик</nickname></translator>
   <sequence name="Эпопеи" number="2"/>
  </title-info>
  <document-info><author><nickname>maker</nickname></author></document-info>
  <publish-info><book-name>Книга</book-name><publisher>Старое</publisher><year>1999</year><isbn>978-5-17-000000-1</isbn></publish-info>
 </description>
 <body><section><p>Текст книги.</p></section></body>
 <binary id="cover.png" content-type="image/png">
{}
 </binary>
</FictionBook>
"##,
            base64::engine::general_purpose::STANDARD.encode(cover)
        )
    }

    fn jpeg() -> CoverImage {
        CoverImage::new(vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3]).unwrap()
    }

    #[test]
    fn rewrites_fb2_description() {
        let meta = library_meta();
        let cover = jpeg();
        let source = fb2_source(b"\x89PNG\r\n\x1a\nold");
        let out = String::from_utf8(fb2(source.as_bytes(), &meta, Some(&cover)).unwrap()).unwrap();
        well_formed(&out);
        let parsed = fb2::parse_bytes(out.as_bytes()).unwrap();
        assert_same(&parsed.meta, &meta);
        assert_eq!(parsed.meta.tags, vec!["Космическая фантастика".to_string()]);
        assert_eq!(parsed.cover.as_deref(), Some(&cover.bytes[..]));
        for kept in [
            // Тот же автор — прежний элемент, с id; та же аннотация — с прежней разметкой.
            "<author><first-name>Лев</first-name><middle-name>Николаевич</middle-name><last-name>Толстой</last-name><id>42</id></author>",
            "<author><first-name>Jane</first-name><last-name>Doe</last-name></author>",
            "<annotation><p>Первый абзац.</p><p>Второй &amp; &lt;третий&gt;.</p></annotation>",
            "<keywords>старое, слово, Любимое</keywords>",
            r#"<date value="1869-01-01">1869</date>"#,
            r##"<coverpage><image l:href="#cover.png"/></coverpage>"##,
            "<translator><nickname>Переводчик</nickname></translator>",
            r#"<sequence name="Эпопеи" number="3"/>"#,
            // ISBN с теми же цифрами остаётся прежним, с дефисами.
            "<book-name>Книга</book-name><publisher>Наука</publisher><year>1999</year><isbn>978-5-17-000000-1</isbn>",
            r#"<binary id="cover.png" content-type="image/jpeg">"#,
            "<document-info><author><nickname>maker</nickname></author></document-info>",
            "<body><section><p>Текст книги.</p></section></body>",
        ] {
            assert!(out.contains(kept), "{kept}\n{out}");
        }
        for gone in ["Старый", "Старое название", "sf_social", "<lang>en</lang>"]
        {
            assert!(!out.contains(gone), "{gone}\n{out}");
        }
        assert!(
            out.contains("\n   <book-title>Война и мир</book-title>\n"),
            "{out}"
        );

        // Обложка та же — картинка не переписывается.
        let same = fb2_source(&cover.bytes);
        let out = String::from_utf8(fb2(same.as_bytes(), &meta, Some(&cover)).unwrap()).unwrap();
        assert!(out.contains(r#"<binary id="cover.png" content-type="image/png">"#));
    }

    #[test]
    fn converts_cp1251_fb2_and_adds_cover() {
        let source = r##"<?xml version="1.0" encoding="windows-1251"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0">
 <description>
  <title-info>
   <genre>sf_social</genre>
   <author><first-name>Аркадий</first-name><last-name>Стругацкий</last-name></author>
   <book-title>Трудно быть богом</book-title>
   <lang>ru</lang>
  </title-info>
 </description>
 <body><section><p>Ёлки-палки.</p></section></body>
</FictionBook>
"##;
        let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode(source);
        let meta = Metadata {
            title: "Трудно быть богом — Café".into(),
            authors: vec![("Аркадий Стругацкий".into(), "Стругацкий, Аркадий".into())],
            tags: vec!["Любимое".into()],
            isbn: Some("9785170000001".into()),
            ..Metadata::default()
        };
        let cover = jpeg();
        let copy = fb2(&bytes, &meta, Some(&cover)).unwrap();
        // Кодировка книги остаётся, знака «é» в ней нет — он ссылкой.
        let out = encoding_rs::WINDOWS_1251
            .decode_without_bom_handling(&copy)
            .0
            .into_owned();
        well_formed(&out);
        assert!(
            out.starts_with(r#"<?xml version="1.0" encoding="windows-1251"?>"#),
            "{out}"
        );
        assert!(
            out.contains("<book-title>Трудно быть богом — Caf&#233;</book-title>"),
            "{out}"
        );
        assert!(out.contains("Ёлки-палки."));
        // Тегов с кодом жанра нет — жанр прежний; язык библиотеки не задан — прежний.
        assert!(out.contains("<genre>sf_social</genre>"));
        assert!(out.contains("<lang>ru</lang>"));
        assert!(out.contains(r##"<coverpage><image xmlns:l="http://www.w3.org/1999/xlink" l:href="#cover.jpg"/></coverpage>"##), "{out}");
        assert!(
            out.contains("<publish-info><isbn>9785170000001</isbn></publish-info>"),
            "{out}"
        );
        let parsed = fb2::parse_bytes(&copy).unwrap();
        assert_eq!(
            parsed.meta.title.as_deref(),
            Some("Трудно быть богом — Café")
        );
        assert_eq!(parsed.meta.isbn.as_deref(), Some("9785170000001"));
        assert_eq!(parsed.cover.as_deref(), Some(&cover.bytes[..]));

        // UTF-16 в копии становится UTF-8 с верным объявлением.
        let utf16 = source.replace("windows-1251", "UTF-16");
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(utf16.encode_utf16().flat_map(u16::to_le_bytes));
        let out = String::from_utf8(fb2(&bytes, &meta, None).unwrap()).unwrap();
        well_formed(&out);
        assert!(out.starts_with(UTF8_DECL), "{out}");
        assert!(
            out.contains("<book-title>Трудно быть богом — Café</book-title>"),
            "{out}"
        );
    }

    #[test]
    fn rewrites_epub_archive() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        let container = r#"<?xml version="1.0"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
        let chapter = "<html><body><p>Текст.</p></body></html>";
        let old_cover = b"\x89PNG\r\n\x1a\nold".to_vec();
        {
            let mut zip = ZipWriter::new(File::create(&path).unwrap());
            zip.start_file(
                "mimetype",
                options(CompressionMethod::Stored, DateTime::default()),
            )
            .unwrap();
            zip.write_all(b"application/epub+zip").unwrap();
            let files: [(&str, &[u8]); 4] = [
                ("META-INF/container.xml", container.as_bytes()),
                ("OEBPS/content.opf", OPF2.as_bytes()),
                ("OEBPS/text/ch1.xhtml", chapter.as_bytes()),
                ("OEBPS/images/cover 1.png", &old_cover),
            ];
            for (name, data) in files {
                zip.start_file(
                    name,
                    options(CompressionMethod::Deflated, DateTime::default()),
                )
                .unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }
        let meta = library_meta();
        let cover = jpeg();
        let bytes = epub(&path, &meta, Some(&cover)).unwrap();
        let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
        // mimetype — первым и без сжатия; глава скопирована как была.
        {
            let first = zip.by_index_raw(0).unwrap();
            assert_eq!(first.name_raw(), b"mimetype");
            assert_eq!(first.compression(), CompressionMethod::Stored);
        }
        let chapter_out = epub::read_entry(&mut zip, "OEBPS/text/ch1.xhtml", 1 << 20)
            .unwrap()
            .unwrap();
        assert_eq!(chapter_out, chapter.as_bytes());
        let parsed = epub::parse_archive(&mut zip).unwrap();
        assert_same(&parsed.meta, &meta);
        assert_eq!(parsed.cover.as_deref(), Some(&cover.bytes[..]));

        // Обложки у книги не было — картинка добавляется рядом с OPF.
        let bare = OPF2
            .replace(r#"<meta name="cover" content="cover-img"/>"#, "")
            .replace(
                r#"<item id="cover-img" href="images/cover%201.png" media-type="image/png"/>"#,
                "",
            );
        {
            let mut zip = ZipWriter::new(File::create(&path).unwrap());
            zip.start_file(
                "mimetype",
                options(CompressionMethod::Stored, DateTime::default()),
            )
            .unwrap();
            zip.write_all(b"application/epub+zip").unwrap();
            for (name, data) in [
                ("META-INF/container.xml", container.as_bytes()),
                ("OEBPS/content.opf", bare.as_bytes()),
            ] {
                zip.start_file(
                    name,
                    options(CompressionMethod::Deflated, DateTime::default()),
                )
                .unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }
        let bytes = epub(&path, &meta, Some(&cover)).unwrap();
        let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
        assert!(zip.index_for_name("OEBPS/burma-cover.jpg").is_some());
        let parsed = epub::parse_archive(&mut zip).unwrap();
        assert_eq!(parsed.cover.as_deref(), Some(&cover.bytes[..]));
    }

    #[test]
    fn converts_unusual_covers_to_jpeg() {
        let image = image::RgbImage::from_pixel(4, 6, image::Rgb([200, 10, 10]));
        let mut bmp = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut Cursor::new(&mut bmp), image::ImageFormat::Bmp)
            .unwrap();
        let cover = CoverImage::new(bmp).unwrap();
        assert_eq!((cover.mime, cover.extension), ("image/jpeg", "jpg"));
        assert!(cover.bytes.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert!(CoverImage::new(b"not an image".to_vec()).is_none());
    }
}

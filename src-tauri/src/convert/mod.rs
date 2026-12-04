//! Конвертация книг через промежуточное представление (как OEB у Calibre): разделы — деревья
//! XHTML, оглавление, картинки, сноски. Вход разбирает книгу в `Book`, выход собирает из неё
//! файл: работа растёт как «входы + выходы», а не «входы × выходы».
//!
//! В `Book` ссылки внутри книги — `#id` (id уникальны во всей книге), картинки —
//! `<img src="имя">` с именем из `Book::images`. Метаданные и обложку пишут выходы через
//! formats::embed — тем же кодом, что и копии для устройств.

mod css;
mod epub_in;
mod epub_out;
mod fb2_in;
mod fb2_out;
pub mod tree;

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::error::{Error, Result};
use crate::formats::embed::{self, CoverImage, Metadata};
use crate::formats::{Format, fb2};
use tree::Element;

/// Книга FB2 больше этого не читается (как при импорте).
const MAX_FB2_BYTES: u64 = 256 << 20;

#[derive(Debug, Default)]
pub struct Book {
    /// Название из самой книги — если у библиотеки его нет.
    pub title: Option<String>,
    pub language: Option<String>,
    pub sections: Vec<Section>,
    pub toc: Vec<TocItem>,
    pub images: Vec<Image>,
    /// Стили книги (для выхода EPUB — как есть, для FB2 — классы курсива и т. п.).
    pub css: String,
}

#[derive(Debug)]
pub struct Section {
    /// Элемент body документа раздела (с его атрибутами: класс, id).
    pub body: Element,
    pub kind: Kind,
    /// false — вне основного текста (примечания открываются по ссылкам).
    pub linear: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// Сноски и примечания.
    Notes,
    /// Страница обложки: выходы ставят свою.
    Cover,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TocItem {
    pub label: String,
    pub section: usize,
    /// Место в разделе; None — начало раздела.
    pub id: Option<String>,
    pub children: Vec<TocItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub name: String,
    pub media_type: &'static str,
    pub data: Vec<u8>,
}

impl Book {
    /// Картинка страницы обложки книги.
    fn cover_image(&self) -> Option<CoverImage> {
        let page = self.sections.iter().find(|s| s.kind == Kind::Cover)?;
        let src = page.body.find("img")?.attr("src")?;
        let image = self.images.iter().find(|i| i.name == src)?;
        CoverImage::new(image.data.clone())
    }
}

/// Форматы, в которые можно преобразовать книгу.
pub const TARGETS: [Format; 2] = [Format::Epub, Format::Fb2];

/// Можно ли получить `to` из `from`.
pub fn can_convert(from: Format, to: Format) -> bool {
    from != to && TARGETS.contains(&to) && matches!(from, Format::Epub | Format::Fb2 | Format::Fbz)
}

/// Книга `source` формата `from` → файл формата `to` с метаданными и обложкой библиотеки
/// (без обложки библиотеки — с обложкой самой книги).
pub fn convert(
    source: &Path,
    from: Format,
    to: Format,
    meta: &Metadata,
    cover: Option<&CoverImage>,
) -> Result<Vec<u8>> {
    if !can_convert(from, to) {
        return Err(Error::UnsupportedFormat);
    }
    if from == Format::Fbz && to == Format::Fb2 {
        // Та же книга без архива: разметка не переводится.
        return embed::fb2(&fb2::read_zip(source)?, meta, cover);
    }
    write(&read(source, from)?, to, meta, cover)
}

/// Книга → промежуточное представление.
pub fn read(source: &Path, from: Format) -> Result<Book> {
    match from {
        Format::Epub => epub_in::read(source),
        Format::Fb2 => {
            let mut bytes = Vec::new();
            File::open(source)?
                .take(MAX_FB2_BYTES)
                .read_to_end(&mut bytes)?;
            fb2_in::read(&bytes)
        }
        Format::Fbz => fb2_in::read(&fb2::read_zip(source)?),
        _ => Err(Error::UnsupportedFormat),
    }
}

/// Промежуточное представление → файл формата `to`.
pub fn write(
    book: &Book,
    to: Format,
    meta: &Metadata,
    cover: Option<&CoverImage>,
) -> Result<Vec<u8>> {
    let own = if cover.is_none() {
        book.cover_image()
    } else {
        None
    };
    let cover = cover.or(own.as_ref());
    match to {
        Format::Epub => epub_out::write(book, meta, cover),
        Format::Fb2 => fb2_out::write(book, meta, cover),
        _ => Err(Error::UnsupportedFormat),
    }
}

/// Картинки книги: имена уникальны, расширение — по содержимому, не по имени файла.
#[derive(Debug, Default)]
struct Images {
    list: Vec<Image>,
    /// Откуда картинка (путь в архиве, id в FB2) → номер.
    keys: HashMap<String, usize>,
    /// Занятые имена (в нижнем регистре: файловые системы читалок не различают регистр).
    names: HashSet<String>,
}

impl Images {
    /// Имя картинки для `<img src>`; None — данных нет или это не картинка.
    fn add(&mut self, key: &str, data: impl FnOnce() -> Option<Vec<u8>>) -> Option<String> {
        if let Some(&i) = self.keys.get(key) {
            return Some(self.list[i].name.clone());
        }
        let data = data()?;
        let (media_type, extension) = sniff(&data)?;
        let stem = file_stem(key);
        let name = (1..)
            .map(|n| match n {
                1 => format!("{stem}.{extension}"),
                n => format!("{stem}-{n}.{extension}"),
            })
            .find(|name| !self.names.contains(&name.to_lowercase()))
            .expect("свободное имя найдётся");
        self.names.insert(name.to_lowercase());
        self.keys.insert(key.to_string(), self.list.len());
        self.list.push(Image {
            name: name.clone(),
            media_type,
            data,
        });
        Some(name)
    }
}

/// Тип картинки по первым байтам: (тип MIME, расширение).
fn sniff(data: &[u8]) -> Option<(&'static str, &'static str)> {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("image/jpeg", "jpg"))
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("image/png", "png"))
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some(("image/gif", "gif"))
    } else if data.len() > 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        Some(("image/webp", "webp"))
    } else if data.starts_with(b"BM") {
        Some(("image/bmp", "bmp"))
    } else {
        let head = String::from_utf8_lossy(&data[..data.len().min(1024)]);
        let head = head.trim_start_matches('\u{feff}').trim_start();
        (head.starts_with('<') && head.contains("<svg")).then_some(("image/svg+xml", "svg"))
    }
}

/// Основа имени файла: последняя часть пути без расширения, только латиница, цифры, «-» и «_».
fn file_stem(key: &str) -> String {
    let last = key.rsplit(['/', '\\', '#']).next().unwrap_or("");
    let stem = last.split('.').next().unwrap_or("");
    let mut out = String::new();
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
        if out.len() >= 40 {
            break;
        }
    }
    let out = out.trim_matches('_');
    if out.is_empty() {
        "image".to_string()
    } else {
        out.to_string()
    }
}

/// Сравнение заголовков: только буквы и цифры, без регистра, «ё» = «е».
fn fold(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ё' { 'е' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_images_by_content() {
        let mut images = Images::default();
        let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0];
        assert_eq!(
            images.add("OEBPS/img/Рисунок 1.jpeg", || Some(png.clone())),
            Some("1.png".into())
        );
        assert_eq!(
            images.add("OEBPS/img/Рисунок 1.jpeg", || panic!("уже есть")),
            Some("1.png".into())
        );
        assert_eq!(
            images.add("#pic 2.jpg", || Some(jpeg.clone())),
            Some("pic_2.jpg".into())
        );
        assert_eq!(
            images.add("other/PIC_2.gif", || Some(jpeg.clone())),
            Some("PIC_2-2.jpg".into()),
            "имя занято без учёта регистра, расширение — по содержимому"
        );
        assert_eq!(images.add("x.txt", || Some(b"text".to_vec())), None);
        assert_eq!(
            images.add("d.svg", || Some(b"<?xml version='1.0'?><svg/>".to_vec())),
            Some("d.svg".into())
        );
        assert_eq!(
            images.add("Рисунок.png", || Some(png.clone())),
            Some("image.png".into())
        );
        assert_eq!(images.list.len(), 5);
    }

    #[test]
    fn converts_only_text_formats() {
        assert!(can_convert(Format::Fb2, Format::Epub));
        assert!(can_convert(Format::Fbz, Format::Fb2));
        assert!(can_convert(Format::Epub, Format::Fb2));
        assert!(!can_convert(Format::Epub, Format::Epub));
        assert!(!can_convert(Format::Pdf, Format::Epub));
        assert!(!can_convert(Format::Fb2, Format::Fbz));
        assert_eq!(fold("Глава 1. Ёлка!"), "глава1елка");
    }
}

//! Разбор книг: метаданные и обложка.

pub mod cbz;
pub mod embed;
pub mod epub;
pub mod fb2;
mod fb2_genres;
pub mod fb2_html;
pub mod mobi;
pub mod pdf;
pub mod xhtml_split;
pub(crate) mod xml;

use std::path::Path;

use crate::error::Result;
use crate::text;

/// Автор, если в книге нет ни одного.
pub const UNKNOWN_AUTHOR: &str = "Неизвестный автор";

/// Максимальный размер обложки внутри книги.
pub(crate) const MAX_COVER_BYTES: u64 = 32 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Epub,
    Fb2,
    /// FB2 в zip-архиве (.fb2.zip, .fbz).
    Fbz,
    Pdf,
    /// Mobipocket и Kindle (MOBI 6 и KF8): разбирает один и тот же код, формат — по расширению.
    Mobi,
    Azw3,
    Azw,
    Prc,
    /// Комикс: картинки в zip-архиве.
    Cbz,
}

impl Format {
    pub const ALL: [Self; 9] = [
        Self::Epub,
        Self::Fb2,
        Self::Fbz,
        Self::Pdf,
        Self::Mobi,
        Self::Azw3,
        Self::Azw,
        Self::Prc,
        Self::Cbz,
    ];

    /// Код формата в базе.
    pub fn code(self) -> &'static str {
        match self {
            Self::Epub => "EPUB",
            Self::Fb2 => "FB2",
            Self::Fbz => "FBZ",
            Self::Pdf => "PDF",
            Self::Mobi => "MOBI",
            Self::Azw3 => "AZW3",
            Self::Azw => "AZW",
            Self::Prc => "PRC",
            Self::Cbz => "CBZ",
        }
    }

    /// Формат по коду в базе.
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.code() == code)
    }

    /// Расширение файла в библиотеке.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Epub => "epub",
            Self::Fb2 => "fb2",
            Self::Fbz => "fb2.zip",
            Self::Pdf => "pdf",
            Self::Mobi => "mobi",
            Self::Azw3 => "azw3",
            Self::Azw => "azw",
            Self::Prc => "prc",
            Self::Cbz => "cbz",
        }
    }

    /// Формат по имени файла.
    pub fn detect(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?.to_lowercase();
        if name.ends_with(".fbz") {
            return Some(Self::Fbz);
        }
        Self::ALL
            .into_iter()
            .find(|f| name.ends_with(&format!(".{}", f.extension())))
    }

    /// Страницы, а не текст (PDF, комиксы): скорость чтения — в страницах
    /// (в SQL library/reading.rs — `format IN ('PDF', 'CBZ')`).
    pub fn is_paged(self) -> bool {
        matches!(self, Self::Pdf | Self::Cbz)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Author {
    pub name: String,
    /// Ключ сортировки из книги (opf:file-as, фамилия из FB2), если есть.
    pub sort: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BookMeta {
    pub title: Option<String>,
    pub authors: Vec<Author>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub tags: Vec<String>,
    /// Оценка 0–5.
    pub rating: Option<u8>,
    pub description: Option<String>,
    pub publisher: Option<String>,
    pub language: Option<String>,
    pub published: Option<String>,
    pub isbn: Option<String>,
}

#[derive(Debug, Default)]
pub struct ParsedBook {
    pub meta: BookMeta,
    /// Байты обложки как есть (JPEG, PNG…).
    pub cover: Option<Vec<u8>>,
}

pub fn parse(path: &Path, format: Format) -> Result<ParsedBook> {
    let mut book = match format {
        Format::Epub => epub::parse(path)?,
        Format::Fb2 => fb2::parse_file(path)?,
        Format::Fbz => fb2::parse_zip(path)?,
        Format::Pdf => pdf::parse(path)?,
        Format::Mobi | Format::Azw3 | Format::Azw | Format::Prc => mobi::parse(path)?,
        Format::Cbz => cbz::parse(path)?,
    };
    normalize(&mut book.meta, path);
    Ok(book)
}

/// Только метаданные (у PDF без обложки: её рисует Windows.Data.Pdf — долго и только в STA).
pub fn parse_meta(path: &Path, format: Format) -> Result<BookMeta> {
    if format != Format::Pdf {
        return Ok(parse(path, format)?.meta);
    }
    let mut meta = pdf::parse_meta(path)?;
    normalize(&mut meta, path);
    Ok(meta)
}

/// Чистит метаданные и подставляет значения по умолчанию.
pub fn normalize(meta: &mut BookMeta, path: &Path) {
    meta.title = meta.title.as_deref().and_then(text::non_empty).or_else(|| {
        let name = path.file_name()?.to_string_lossy().into_owned();
        let lower = name.to_lowercase();
        let stem_len = Format::ALL
            .iter()
            .map(|f| format!(".{}", f.extension()))
            .chain([".fbz".to_string()])
            .find(|ext| lower.ends_with(ext.as_str()))
            .map_or(name.len(), |ext| name.len() - ext.len());
        text::non_empty(&name[..stem_len].replace('_', " "))
    });
    if meta.title.is_none() {
        meta.title = Some("—".into());
    }

    let mut authors: Vec<Author> = Vec::new();
    for a in meta.authors.drain(..) {
        let name = text::clean(&a.name);
        if name.is_empty()
            || authors
                .iter()
                .any(|x| x.name.to_lowercase() == name.to_lowercase())
        {
            continue;
        }
        authors.push(Author {
            name,
            sort: a.sort.as_deref().and_then(text::non_empty),
        });
    }
    if authors.is_empty() {
        authors.push(Author {
            name: UNKNOWN_AUTHOR.into(),
            sort: None,
        });
    }
    meta.authors = authors;

    let mut tags: Vec<String> = Vec::new();
    for t in meta.tags.drain(..) {
        let tag = text::clean(&t);
        if !tag.is_empty() && !tags.iter().any(|x| x.to_lowercase() == tag.to_lowercase()) {
            tags.push(tag);
        }
    }
    meta.tags = tags;

    meta.series = meta.series.as_deref().and_then(text::non_empty);
    if meta.series.is_none() || meta.series_index.is_some_and(|i| !i.is_finite() || i < 0.0) {
        meta.series_index = None;
    }
    meta.rating = meta.rating.map(|r| r.min(5));
    for field in [
        &mut meta.publisher,
        &mut meta.language,
        &mut meta.published,
        &mut meta.isbn,
    ] {
        *field = field.as_deref().and_then(text::non_empty);
    }
    meta.description = meta.description.take().filter(|d| !d.trim().is_empty());
}

/// Выделяет ISBN из идентификатора («urn:isbn:978…», «978-5-…»).
pub(crate) fn parse_isbn(value: &str, scheme_is_isbn: bool) -> Option<String> {
    let v = value.trim();
    let lower = v.to_lowercase();
    let candidate = lower
        .strip_prefix("urn:isbn:")
        .or_else(|| lower.strip_prefix("isbn:"))
        .unwrap_or(&lower);
    let digits: String = candidate
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == 'x')
        .collect();
    let looks_like = candidate
        .chars()
        .all(|c| c.is_ascii_digit() || c == '-' || c == ' ' || c == 'x');
    if (digits.len() == 10 || digits.len() == 13)
        && (scheme_is_isbn || looks_like || lower.contains("isbn"))
    {
        Some(digits.to_uppercase())
    } else {
        None
    }
}

/// Дата публикации: оставляем «ГГГГ», «ГГГГ-ММ» или «ГГГГ-ММ-ДД».
pub(crate) fn parse_date(value: &str) -> Option<String> {
    let v = value.trim();
    let prefix: String = v.chars().take(10).collect();
    let valid = prefix.len() >= 4 && prefix[..4].chars().all(|c| c.is_ascii_digit());
    valid.then(|| {
        prefix
            .trim_end_matches(|c: char| !c.is_ascii_digit())
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_formats_by_name() {
        assert_eq!(Format::detect(Path::new("a/B.EPUB")), Some(Format::Epub));
        assert_eq!(Format::detect(Path::new("b.fb2.zip")), Some(Format::Fbz));
        assert_eq!(Format::detect(Path::new("c.zip")), None);
        assert_eq!(Format::detect(Path::new("d.pdf")), Some(Format::Pdf));
        assert_eq!(Format::detect(Path::new("e.azw3")), Some(Format::Azw3));
        assert_eq!(Format::detect(Path::new("e.AZW")), Some(Format::Azw));
        assert_eq!(Format::detect(Path::new("f.mobi")), Some(Format::Mobi));
        assert_eq!(Format::detect(Path::new("g.prc")), Some(Format::Prc));
        assert_eq!(Format::detect(Path::new("h.cbz")), Some(Format::Cbz));
        assert_eq!(Format::detect(Path::new("x.fbz")), Some(Format::Fbz));
        for format in Format::ALL {
            assert_eq!(Format::from_code(format.code()), Some(format));
        }
    }

    #[test]
    fn normalize_fills_defaults() {
        let mut meta = BookMeta {
            authors: vec![
                Author {
                    name: " Лев  Толстой ".into(),
                    sort: None,
                },
                Author {
                    name: "лев толстой".into(),
                    sort: None,
                },
            ],
            tags: vec!["Роман".into(), "роман".into(), " ".into()],
            rating: Some(9),
            ..Default::default()
        };
        normalize(&mut meta, Path::new("dir/Война_и_мир.fb2.zip"));
        assert_eq!(meta.title.as_deref(), Some("Война и мир"));
        assert_eq!(meta.authors.len(), 1);
        assert_eq!(meta.authors[0].name, "Лев Толстой");
        assert_eq!(meta.tags, vec!["Роман"]);
        assert_eq!(meta.rating, Some(5));
    }

    #[test]
    fn parses_isbn_and_dates() {
        assert_eq!(
            parse_isbn("urn:isbn:978-5-17-090831-7", false).as_deref(),
            Some("9785170908317")
        );
        assert_eq!(parse_isbn("calibre:1234", false), None);
        assert_eq!(
            parse_date("2011-05-03T00:00:00+00:00").as_deref(),
            Some("2011-05-03")
        );
        assert_eq!(parse_date("1869").as_deref(), Some("1869"));
        assert_eq!(parse_date("неизвестно"), None);
    }
}

//! PDF: метаданные из словаря Info, обложка — первая страница (рендер средствами Windows).

use std::path::Path;

use super::{Author, BookMeta, ParsedBook};
use crate::error::Result;
use crate::text;

/// Высота рендера первой страницы для обложки.
const COVER_RENDER_HEIGHT: u32 = 600;

pub fn parse(path: &Path) -> Result<ParsedBook> {
    let meta = parse_meta(path)?;
    let cover = render_cover(path);
    Ok(ParsedBook { meta, cover })
}

/// Только метаданные: обложку (первую страницу) не рисует.
pub fn parse_meta(path: &Path) -> Result<BookMeta> {
    let info = lopdf::Document::load_metadata(path)?;
    Ok(BookMeta {
        title: info
            .title
            .as_deref()
            .filter(|t| !is_junk_title(t))
            .and_then(text::non_empty),
        authors: split_list(info.author.as_deref().unwrap_or(""), &[';', '&'])
            .into_iter()
            .map(|name| Author { name, sort: None })
            .collect(),
        tags: split_list(info.keywords.as_deref().unwrap_or(""), &[',', ';']),
        description: info.subject.as_deref().and_then(text::non_empty),
        published: info.creation_date.as_deref().and_then(pdf_date),
        ..Default::default()
    })
}

#[cfg(windows)]
fn render_cover(path: &Path) -> Option<Vec<u8>> {
    crate::pdf_render::render_first_page(path, COVER_RENDER_HEIGHT).ok()
}

#[cfg(not(windows))]
fn render_cover(_path: &Path) -> Option<Vec<u8>> {
    let _ = COVER_RENDER_HEIGHT;
    None
}

fn split_list(value: &str, separators: &[char]) -> Vec<String> {
    value
        .split(separators)
        .filter_map(text::non_empty)
        .collect()
}

/// Названия, которые генерируют программы, а не авторы книги.
fn is_junk_title(title: &str) -> bool {
    let t = title.trim().to_lowercase();
    t.is_empty()
        || t.starts_with("microsoft word")
        || t.starts_with("untitled")
        || [
            ".doc", ".docx", ".rtf", ".odt", ".indd", ".tex", ".dvi", ".pdf", ".qxd", ".txt",
        ]
        .iter()
        .any(|ext| t.ends_with(ext))
}

/// «D:20110503120000+03'00'» → «2011-05-03».
fn pdf_date(value: &str) -> Option<String> {
    let digits: String = value
        .trim()
        .trim_start_matches("D:")
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    match digits.len() {
        n if n >= 8 => Some(format!(
            "{}-{}-{}",
            &digits[..4],
            &digits[4..6],
            &digits[6..8]
        )),
        n if n >= 4 => Some(digits[..4].to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_generated_titles() {
        assert!(is_junk_title("Microsoft Word - отчёт.docx"));
        assert!(is_junk_title("glava1.indd"));
        assert!(!is_junk_title("Война и мир"));
    }

    #[test]
    fn parses_pdf_dates() {
        assert_eq!(
            pdf_date("D:20110503120000+03'00'").as_deref(),
            Some("2011-05-03")
        );
        assert_eq!(pdf_date("D:1999").as_deref(), Some("1999"));
        assert_eq!(pdf_date("garbage"), None);
    }
}

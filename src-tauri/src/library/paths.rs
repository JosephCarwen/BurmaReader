//! Имена папок и файлов книг в библиотеке: «Автор/Название (id)/Название - Автор.epub», как в Calibre.

const MAX_AUTHOR_DIR: usize = 60;
const MAX_TITLE_DIR: usize = 80;
const MAX_FILE_TITLE: usize = 60;
const MAX_FILE_AUTHOR: usize = 40;

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Делает строку допустимым именем файла или папки в Windows.
pub fn sanitize(s: &str, max_chars: usize, fallback: &str) -> String {
    let mapped: String = s
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut out: String = crate::text::clean(&mapped)
        .chars()
        .take(max_chars)
        .collect();
    let trimmed_len = out.trim_end_matches(['.', ' ']).len();
    out.truncate(trimmed_len);
    if out.is_empty() {
        return fallback.to_string();
    }
    let stem = out
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        out.insert(0, '_');
    }
    out
}

/// Относительный путь папки книги по шаблону по умолчанию, всегда через «/».
pub fn book_dir(author: &str, title: &str, id: i64) -> String {
    let author = sanitize(author, MAX_AUTHOR_DIR, "_");
    let title = sanitize(title, MAX_TITLE_DIR, "_");
    format!("{author}/{title} ({id})")
}

/// Шаблон папок по умолчанию — как в Calibre.
pub const DEFAULT_TEMPLATE: &str = "{author}/{title} ({id})";
/// Поля шаблона папок.
pub const TEMPLATE_FIELDS: [&str; 9] = [
    "author",
    "author_sort",
    "title",
    "series",
    "series_index",
    "publisher",
    "language",
    "year",
    "id",
];
const MAX_SEGMENT: usize = 80;

/// Поля книги для шаблона папки.
#[derive(Debug, Default, Clone)]
pub struct BookFields<'a> {
    /// Авторы через « & ».
    pub author: &'a str,
    /// Первый автор: «Фамилия, Имя».
    pub author_sort: &'a str,
    pub title: &'a str,
    pub series: Option<&'a str>,
    pub series_index: Option<f64>,
    pub publisher: Option<&'a str>,
    pub language: Option<&'a str>,
    /// Дата издания (берётся год).
    pub published: Option<&'a str>,
    pub id: i64,
}

impl BookFields<'_> {
    fn get(&self, field: &str) -> String {
        let opt = |v: Option<&str>| v.unwrap_or_default().to_string();
        match field {
            "author" => self.author.to_string(),
            "author_sort" => self.author_sort.to_string(),
            "title" => self.title.to_string(),
            "series" => opt(self.series),
            "series_index" => self
                .series_index
                .filter(|_| self.series.is_some())
                .map(|n| {
                    let text = format!("{n:.2}");
                    text.trim_end_matches('0').trim_end_matches('.').to_string()
                })
                .unwrap_or_default(),
            "publisher" => opt(self.publisher),
            "language" => opt(self.language),
            "year" => self
                .published
                .and_then(|p| p.get(..4))
                .filter(|y| y.chars().all(|c| c.is_ascii_digit()))
                .unwrap_or_default()
                .to_string(),
            "id" => self.id.to_string(),
            _ => String::new(),
        }
    }
}

/// Шаблон папки книги: части через «/», поля в фигурных скобках (`{author}/{title} ({id})`).
/// Часть, где все поля пустые (например, `{series}` у книги без серии), пропускается.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderTemplate(String);

impl Default for FolderTemplate {
    fn default() -> Self {
        Self(DEFAULT_TEMPLATE.to_string())
    }
}

/// Части шаблона: текст и поля по порядку.
enum Piece<'a> {
    Text(&'a str),
    Field(&'a str),
}

fn pieces(segment: &str) -> Option<Vec<Piece<'_>>> {
    let mut out = Vec::new();
    let mut rest = segment;
    while let Some(start) = rest.find('{') {
        if start > 0 {
            out.push(Piece::Text(&rest[..start]));
        }
        let end = rest[start..].find('}')? + start;
        out.push(Piece::Field(rest[start + 1..end].trim()));
        rest = &rest[end + 1..];
    }
    if rest.contains('}') {
        return None;
    }
    if !rest.is_empty() {
        out.push(Piece::Text(rest));
    }
    Some(out)
}

/// Убирает следы пустых полей: «()», «[]» и знаки в начале и конце («. Название» → «Название»).
fn tidy(s: &str) -> String {
    let s = s.replace("()", "").replace("[]", "");
    s.trim_matches(|c: char| c.is_whitespace() || ".,;:-–—_".contains(c))
        .to_string()
}

impl FolderTemplate {
    /// Проверяет шаблон: известные поля, непустые части, есть `{id}` (без него у одинаковых книг
    /// совпали бы папки).
    pub fn parse(s: &str) -> crate::error::Result<Self> {
        Self::parse_with(s, true)
    }

    /// Шаблон для экспорта: `{id}` не обязателен (совпавшие имена файлов получают « (2)»).
    pub fn parse_export(s: &str) -> crate::error::Result<Self> {
        Self::parse_with(s, false)
    }

    fn parse_with(s: &str, require_id: bool) -> crate::error::Result<Self> {
        let invalid = |what: &str| crate::error::Error::InvalidInput(format!("template: {what}"));
        let normalized = s.trim().replace('\\', "/");
        let segments: Vec<&str> = normalized.split('/').map(str::trim).collect();
        if segments.iter().any(|s| s.is_empty()) {
            return Err(invalid("empty segment"));
        }
        let mut has_id = false;
        for segment in &segments {
            let parts = pieces(segment).ok_or_else(|| invalid("braces"))?;
            for part in parts {
                if let Piece::Field(name) = part {
                    if !TEMPLATE_FIELDS.contains(&name) {
                        return Err(invalid(name));
                    }
                    has_id |= name == "id";
                }
            }
        }
        if require_id && !has_id {
            return Err(invalid("id"));
        }
        Ok(Self(segments.join("/")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Использует ли шаблон поле.
    pub fn uses(&self, field: &str) -> bool {
        self.0.contains(&format!("{{{field}}}"))
    }

    /// Относительный путь папки книги.
    pub fn render(&self, book: &BookFields<'_>) -> String {
        let mut out = Vec::new();
        for segment in self.0.split('/') {
            let Some(parts) = pieces(segment) else {
                continue;
            };
            let mut text = String::new();
            let mut fields = 0;
            let mut filled = 0;
            for part in parts {
                match part {
                    Piece::Text(t) => text.push_str(t),
                    Piece::Field(name) => {
                        fields += 1;
                        let value = book.get(name);
                        if !value.trim().is_empty() {
                            filled += 1;
                        }
                        text.push_str(&value);
                    }
                }
            }
            if fields > 0 && filled == 0 {
                continue;
            }
            out.push(sanitize(&tidy(&text), MAX_SEGMENT, "_"));
        }
        if out.is_empty() {
            out.push(book.id.to_string());
        }
        out.join("/")
    }
}

/// Имя файла формата внутри папки книги.
pub fn book_file_name(title: &str, author: &str, extension: &str) -> String {
    let title = sanitize(title, MAX_FILE_TITLE, "book");
    let author = sanitize(author, MAX_FILE_AUTHOR, "");
    if author.is_empty() {
        format!("{title}.{extension}")
    } else {
        format!("{title} - {author}.{extension}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_forbidden_characters() {
        assert_eq!(
            sanitize("Что? Где: «Когда»/", 100, "x"),
            "Что_ Где_ «Когда»_"
        );
        assert_eq!(sanitize("  ...  ", 100, "x"), "x");
        assert_eq!(sanitize("Конец...", 100, "x"), "Конец");
    }

    #[test]
    fn avoids_reserved_names() {
        assert_eq!(sanitize("con", 100, "x"), "_con");
        assert_eq!(sanitize("Aux.txt", 100, "x"), "_Aux.txt");
        assert_eq!(sanitize("Console", 100, "x"), "Console");
    }

    #[test]
    fn truncates_by_characters() {
        let long = "Ж".repeat(200);
        assert_eq!(sanitize(&long, 80, "x").chars().count(), 80);
    }

    #[test]
    fn folder_templates() {
        let book = BookFields {
            author: "Лев Толстой",
            author_sort: "Толстой, Лев",
            title: "Война и мир",
            series: Some("Эпопея"),
            series_index: Some(2.0),
            published: Some("1869-01-01"),
            id: 12,
            ..BookFields::default()
        };
        let default = FolderTemplate::default();
        assert_eq!(
            default.render(&book),
            book_dir("Лев Толстой", "Война и мир", 12)
        );
        let t = FolderTemplate::parse(
            r" {author_sort} \ {series} / {series_index}. {title} [{year}] ({id}) ",
        )
        .unwrap();
        assert_eq!(
            t.as_str(),
            "{author_sort}/{series}/{series_index}. {title} [{year}] ({id})"
        );
        assert_eq!(
            t.render(&book),
            "Толстой, Лев/Эпопея/2. Война и мир [1869] (12)"
        );
        // Без серии её часть пропускается, номер без серии пуст.
        let no_series = BookFields {
            series: None,
            ..book.clone()
        };
        assert_eq!(t.render(&no_series), "Толстой, Лев/Война и мир [1869] (12)");
        let no_year = BookFields {
            published: None,
            ..no_series.clone()
        };
        assert_eq!(t.render(&no_year), "Толстой, Лев/Война и мир (12)");
        assert!(t.uses("series") && !t.uses("publisher"));
        assert_eq!(
            FolderTemplate::parse("{publisher}/{title} ({id})")
                .unwrap()
                .render(&book),
            "Война и мир (12)"
        );
        for bad in [
            "{title}",
            "{author}//{id}",
            "{nope}/{id}",
            "{title ({id})",
            "",
            "{id}}",
        ] {
            assert!(FolderTemplate::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn builds_calibre_like_paths() {
        assert_eq!(
            book_dir("Лев Толстой", "Война и мир", 12),
            "Лев Толстой/Война и мир (12)"
        );
        assert_eq!(
            book_file_name("Война и мир", "Лев Толстой", "fb2.zip"),
            "Война и мир - Лев Толстой.fb2.zip"
        );
    }
}

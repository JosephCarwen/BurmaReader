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

/// Относительный путь папки книги, всегда через «/».
pub fn book_dir(author: &str, title: &str, id: i64) -> String {
    let author = sanitize(author, MAX_AUTHOR_DIR, "_");
    let title = sanitize(title, MAX_TITLE_DIR, "_");
    format!("{author}/{title} ({id})")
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

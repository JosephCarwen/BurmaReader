//! Ключи сортировки и поиска дубликатов.

/// Приведение к нижнему регистру с заменой «ё» на «е» и схлопыванием пробелов.
/// В таком виде кириллица сортируется побайтово (BINARY) в алфавитном порядке.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for word in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        for c in word.chars().flat_map(char::to_lowercase) {
            out.push(if c == 'ё' { 'е' } else { c });
        }
    }
    out
}

const LEADING_PUNCT: &[char] = &[
    '«', '»', '"', '\'', '“', '”', '„', '(', '[', '¿', '¡', '…', '.', '-', '—',
];
const ARTICLES: &[&str] = &["the ", "a ", "an "];

/// Ключ сортировки названия: без регистра, начальных кавычек и английских артиклей.
pub fn title_sort(title: &str) -> String {
    let folded = fold(title);
    let mut key = folded.trim_start_matches(LEADING_PUNCT).trim_start();
    for article in ARTICLES {
        if let Some(rest) = key.strip_prefix(article) {
            if !rest.is_empty() {
                key = rest;
            }
            break;
        }
    }
    key.to_string()
}

/// «Лев Николаевич Толстой» → «Толстой, Лев Николаевич» (как author_sort в Calibre).
pub fn author_sort(name: &str) -> String {
    let name = name.trim();
    if name.contains(',') {
        return name.to_string();
    }
    let words: Vec<&str> = name.split_whitespace().collect();
    match words.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{last}, {}", rest.join(" ")),
        _ => name.to_string(),
    }
}

/// Ключ дубликата: одинаковые название и набор авторов без учёта регистра и порядка.
pub fn dedup_key(title: &str, authors: &[String]) -> String {
    let mut names: Vec<String> = authors.iter().map(|a| fold(a)).collect();
    names.sort();
    names.dedup();
    format!("{}\u{1f}{}", fold(title), names.join("\u{1e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_case_and_yo() {
        assert_eq!(fold("  Ёжик  в Тумане "), "ежик в тумане");
    }

    #[test]
    fn title_sort_strips_quotes_and_articles() {
        assert_eq!(title_sort("«Мастер и Маргарита»"), "мастер и маргарита»");
        assert_eq!(title_sort("The Hobbit"), "hobbit");
        assert_eq!(title_sort("A"), "a");
        assert!(title_sort("Алые паруса") < title_sort("Ёлка"));
        assert!(title_sort("Ёлка") < title_sort("Яма"));
    }

    #[test]
    fn author_sort_puts_last_name_first() {
        assert_eq!(
            author_sort("Лев Николаевич Толстой"),
            "Толстой, Лев Николаевич"
        );
        assert_eq!(author_sort("Гомер"), "Гомер");
        assert_eq!(author_sort("Толстой, Лев"), "Толстой, Лев");
    }

    #[test]
    fn dedup_key_ignores_author_order_and_case() {
        let a = dedup_key("Война и мир", &["Лев Толстой".into(), "Б Автор".into()]);
        let b = dedup_key("ВОЙНА И МИР", &["б автор".into(), "Лев Толстой".into()]);
        assert_eq!(a, b);
    }
}

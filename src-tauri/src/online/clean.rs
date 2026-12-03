//! Данные источников — к виду библиотеки: описание в простой текст, ISBN, код языка, дата,
//! теги; и насколько найденная книга похожа на искомую.

use std::sync::LazyLock;

use regex::Regex;

use super::{Candidate, Query};
use crate::library::sort::fold;
use crate::text::{self, html_to_text};

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("regex")
}

/// Описание Fantlab: bb-теги ([b], [url=…]…[/url], [spoiler]) и ссылки HTML (`<a href>`).
pub fn bbcode_to_text(s: &str) -> String {
    static TAG: LazyLock<Regex> =
        LazyLock::new(|| regex(r"\[/?[A-Za-z*]{1,12}(?:=[^\]\n]{0,300})?\]"));
    html_to_text(&TAG.replace_all(s, ""))
}

/// Описание Open Library (Markdown): у ссылок остаётся текст, сноски-адреса и знаки цитат
/// убираются, приписки после черты («----------») отбрасываются.
pub fn markdown_to_text(s: &str) -> String {
    static RULE: LazyLock<Regex> =
        LazyLock::new(|| regex(r"(?m)^[ \t]*(?:-{3,}|\*{3,}|_{3,})[ \t]*$"));
    static REFERENCE: LazyLock<Regex> =
        LazyLock::new(|| regex(r"(?m)^[ \t]*\[[^\]\n]+\]:[ \t]*\S+.*$"));
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| regex(r"\[([^\]\n]+)\](?:\[[^\]\n]*\]|\([^)\n]*\))"));
    let s = s.replace("\r\n", "\n");
    let s = match RULE.find(&s) {
        Some(m) if !s[..m.start()].trim().is_empty() => &s[..m.start()],
        _ => s.as_str(),
    };
    let s = REFERENCE.replace_all(s, "");
    let s = LINK.replace_all(&s, "$1");
    let mut paragraphs = Vec::new();
    for block in s.split("\n\n") {
        let lines: Vec<String> = block
            .lines()
            .map(|l| l.trim_start().trim_start_matches('>').trim())
            .map(|l| l.replace("**", "").replace("__", ""))
            .collect();
        let paragraph = text::clean(&text::decode_entities(&lines.join(" ")));
        if !paragraph.is_empty() {
            paragraphs.push(paragraph);
        }
    }
    paragraphs.join("\n\n")
}

/// ISBN без дефисов, с проверкой контрольной цифры; ISBN-10 переводится в ISBN-13.
pub fn isbn(s: &str) -> Option<String> {
    let s = s.trim();
    let s = s
        .strip_prefix("ISBN")
        .or_else(|| s.strip_prefix("isbn"))
        .unwrap_or(s)
        .trim_start_matches([':', ' ']);
    let chars: Vec<char> = s
        .chars()
        .filter(|c| !matches!(c, '-' | ' ' | '\u{2010}'..='\u{2015}'))
        .collect();
    let digit = |c: &char| c.to_digit(10);
    match chars.len() {
        13 => {
            let d: Vec<u32> = chars.iter().map(digit).collect::<Option<_>>()?;
            weighted13(&d)
                .is_multiple_of(10)
                .then(|| chars.iter().collect())
        }
        10 => {
            let mut d: Vec<u32> = chars[..9].iter().map(digit).collect::<Option<_>>()?;
            let check = match chars[9] {
                'X' | 'x' => 10,
                c => c.to_digit(10)?,
            };
            let sum: u32 = d
                .iter()
                .enumerate()
                .map(|(i, x)| (10 - i as u32) * x)
                .sum::<u32>()
                + check;
            if !sum.is_multiple_of(11) {
                return None;
            }
            d.splice(0..0, [9, 7, 8]);
            let check = (10 - weighted13(&d) % 10) % 10;
            d.push(check);
            Some(
                d.iter()
                    .map(|x| char::from_digit(*x, 10).unwrap_or('0'))
                    .collect(),
            )
        }
        _ => None,
    }
}

/// Сумма цифр ISBN-13 с весами 1 и 3.
fn weighted13(d: &[u32]) -> u32 {
    d.iter()
        .enumerate()
        .map(|(i, x)| if i % 2 == 0 { *x } else { x * 3 })
        .sum()
}

/// Код языка из двух букв: «ru», «en-US» → «ru», «en»; MARC «rus», «eng» → «ru», «en».
pub fn language(code: &str) -> Option<String> {
    let code = code.trim().to_ascii_lowercase();
    let base = code.split(['-', '_']).next().unwrap_or("");
    if !base.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    match base.len() {
        2 => Some(base.to_string()),
        3 => THREE
            .iter()
            .find(|(three, _)| *three == base)
            .map(|(_, two)| two.to_string()),
        _ => None,
    }
}

const THREE: &[(&str, &str)] = &[
    ("rus", "ru"),
    ("eng", "en"),
    ("ukr", "uk"),
    ("bel", "be"),
    ("ger", "de"),
    ("deu", "de"),
    ("fre", "fr"),
    ("fra", "fr"),
    ("spa", "es"),
    ("ita", "it"),
    ("pol", "pl"),
    ("cze", "cs"),
    ("ces", "cs"),
    ("jpn", "ja"),
    ("chi", "zh"),
    ("zho", "zh"),
    ("por", "pt"),
    ("dut", "nl"),
    ("nld", "nl"),
    ("swe", "sv"),
    ("fin", "fi"),
    ("nor", "no"),
    ("dan", "da"),
    ("hun", "hu"),
    ("bul", "bg"),
    ("srp", "sr"),
    ("hrv", "hr"),
    ("tur", "tr"),
    ("gre", "el"),
    ("ell", "el"),
    ("heb", "he"),
    ("ara", "ar"),
    ("kaz", "kk"),
    ("lat", "la"),
    ("lit", "lt"),
    ("lav", "lv"),
    ("est", "et"),
    ("rum", "ro"),
    ("ron", "ro"),
    ("slo", "sk"),
    ("slk", "sk"),
    ("slv", "sl"),
    ("geo", "ka"),
    ("kat", "ka"),
    ("arm", "hy"),
    ("hye", "hy"),
    ("kor", "ko"),
    ("vie", "vi"),
    ("hin", "hi"),
    ("per", "fa"),
    ("fas", "fa"),
    ("ice", "is"),
    ("isl", "is"),
    ("mac", "mk"),
    ("mkd", "mk"),
    ("tat", "tt"),
    ("uzb", "uz"),
    ("aze", "az"),
];

/// Дата издания для редактора: «ГГГГ-ММ-ДД», «ГГГГ-ММ» или год; без года — None.
pub fn date(s: &str) -> Option<String> {
    static FULL: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*(\d{4}-\d{2}(?:-\d{2})?)"));
    static YEAR: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(1[0-9]{3}|20[0-9]{2})\b"));
    if let Some(c) = FULL.captures(s) {
        return Some(c[1].to_string());
    }
    YEAR.captures(s).map(|c| c[1].to_string())
}

/// Теги из рубрик: «Fiction / Science Fiction / General» и «Fiction, science fiction» → по
/// частям (запятая в редакторе всё равно делит теги); без повторов, служебных рубрик
/// («nyt:…»), «General» и слишком длинных; не больше восьми.
pub fn tags<S: AsRef<str>>(list: &[S]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for subject in list {
        for part in subject.as_ref().split([',', '/']) {
            let part = text::clean(part);
            if part.is_empty()
                || part.contains(':')
                || part.chars().count() > 50
                || part.eq_ignore_ascii_case("general")
            {
                continue;
            }
            if !out.iter().any(|t| fold(t) == fold(&part)) {
                out.push(part);
            }
            if out.len() == 8 {
                return out;
            }
        }
    }
    out
}

/// Имена без повторов (без учёта регистра).
pub fn dedupe(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in list {
        let name = text::clean(&name);
        if !name.is_empty() && !out.iter().any(|n| fold(n) == fold(&name)) {
            out.push(name);
        }
    }
    out
}

fn words(s: &str) -> Vec<String> {
    fold(s)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Фамилия: «Толстой, Лев» и «Лев Толстой» → «толстой».
fn surname(author: &str) -> Option<String> {
    let name = match author.split_once(',') {
        Some((last, _)) => last,
        None => author.split_whitespace().last()?,
    };
    words(name).pop()
}

/// Похожесть на искомую книгу: название (общие слова, 0–2), авторы (фамилии, 0–1), ISBN (+2)
/// и по 0,1 за обложку и описание — при прочих равных полнее лучше.
pub fn score(query: &Query, c: &Candidate) -> f64 {
    let mut score = 0.0;
    let wanted = words(&query.title);
    if !wanted.is_empty() {
        let found = words(&c.title);
        let common = wanted.iter().filter(|w| found.contains(w)).count();
        let union = wanted.len() + found.len() - common;
        score += 2.0 * common as f64 / union.max(1) as f64;
    }
    let surnames: Vec<String> = query.authors.iter().filter_map(|a| surname(a)).collect();
    if !surnames.is_empty() {
        let names: Vec<String> = c.authors.iter().flat_map(|a| words(a)).collect();
        let matched = surnames
            .iter()
            .filter(|s| names.iter().any(|n| similar(s, n)))
            .count();
        score += matched as f64 / surnames.len() as f64;
    }
    if query
        .isbn()
        .is_some_and(|isbn| c.isbn.as_deref() == Some(isbn.as_str()))
    {
        score += 2.0;
    }
    if c.cover.is_some() {
        score += 0.1;
    }
    if c.description.is_some() {
        score += 0.1;
    }
    score
}

/// Одно слово с разными окончаниями: «стругацкий» и «стругацкие».
fn similar(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (la, lb) = (a.chars().count(), b.chars().count());
    let common = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    la.min(lb) >= 5 && common + 2 >= la.max(lb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_bbcode() {
        let s = "Первый [i]абзац[/i] со [url=http://x.ru]ссылкой[/url].\r\nВторой <a href=\"/work1\">абзац</a> [б].";
        assert_eq!(
            bbcode_to_text(s),
            "Первый абзац со ссылкой.\n\nВторой абзац [б]."
        );
    }

    #[test]
    fn cleans_markdown() {
        let s = "[Отзыв в газете][1]:\r\n\r\n> Цитата **важная**\r\n> продолжение.\r\n\r\nСм. [сайт](http://x.org).\r\n\r\n  [1]: http://example.org/review\r\n\r\n----------\r\nСодержание: …";
        assert_eq!(
            markdown_to_text(s),
            "Отзыв в газете:\n\nЦитата важная продолжение.\n\nСм. сайт."
        );
    }

    #[test]
    fn checks_isbn() {
        assert_eq!(isbn("978-5-17-088647-0").as_deref(), Some("9785170886470"));
        assert_eq!(isbn("ISBN:0575079789").as_deref(), Some("9780575079786"));
        assert_eq!(isbn("0-8044-2957-X").as_deref(), Some("9780804429573"));
        assert_eq!(isbn("978-5-17-088647-1"), None);
        assert_eq!(isbn("5170409605, 9785170409600"), None);
        assert_eq!(isbn(""), None);
    }

    #[test]
    fn normalizes_language_and_date() {
        assert_eq!(language("rus").as_deref(), Some("ru"));
        assert_eq!(language("en-US").as_deref(), Some("en"));
        assert_eq!(language("русский"), None);
        assert_eq!(date("2014-06-26T00:00:00Z").as_deref(), Some("2014-06-26"));
        assert_eq!(date("November 15, 1994").as_deref(), Some("1994"));
        assert_eq!(date("2007").as_deref(), Some("2007"));
        assert_eq!(date("без даты"), None);
    }

    #[test]
    fn splits_tags() {
        let list = [
            "Fiction / Science Fiction / General",
            "Science fiction, Russian",
            "nyt:fiction=2020",
        ];
        assert_eq!(tags(&list), ["Fiction", "Science Fiction", "Russian"]);
    }

    #[test]
    fn scores_similar_books_higher() {
        let query = Query {
            title: "Пикник на обочине".into(),
            authors: vec![
                "Аркадий Натанович Стругацкий".into(),
                "Борис Стругацкий".into(),
            ],
            isbn: Some("978-5-17-088647-0".into()),
        };
        let candidate = |title: &str, author: &str, isbn: Option<&str>| Candidate {
            title: title.into(),
            authors: vec![author.into()],
            isbn: isbn.map(str::to_string),
            ..Candidate::default()
        };
        let exact = score(
            &query,
            &candidate(
                "Пикник на обочине",
                "Аркадий и Борис Стругацкие",
                Some("9785170886470"),
            ),
        );
        let same = score(
            &query,
            &candidate("Пикник на обочине", "Аркадий и Борис Стругацкие", None),
        );
        let other = score(
            &query,
            &candidate("Пикник на обочине. Тёмный дом", "Максим Хорсун", None),
        );
        assert!(exact > same && same > other, "{exact} {same} {other}");
        assert!((same - 3.0).abs() < 1e-9, "{same}");
    }
}

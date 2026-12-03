//! Open Library: поиск (search.json), описание — в карточке произведения (works/….json),
//! карточки запрашиваются параллельно.

use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use super::{Candidate, Query, RemoteCover, clean, http, merge, parallel};
use crate::error::{Error, Result};
use crate::server::http::encode_param;

const SITE: &str = "https://openlibrary.org";
const FIELDS: &str =
    "key,title,author_name,first_publish_year,publisher,isbn,language,subject,cover_i";
const MAX: usize = 5;

pub fn search(query: &Query, cancel: &AtomicBool) -> Result<Vec<Candidate>> {
    // По ISBN и по названию — параллельно; найденное по ISBN — первым.
    let isbn = query.isbn();
    let mut urls = Vec::new();
    if let Some(isbn) = &isbn {
        urls.push(format!(
            "{SITE}/search.json?isbn={isbn}&limit={MAX}&fields={FIELDS}"
        ));
    }
    let title = query.title();
    if !title.is_empty() {
        let mut url = format!(
            "{SITE}/search.json?title={}&limit={MAX}&fields={FIELDS}",
            encode_param(&title)
        );
        if let Some(surname) = query.surname() {
            url.push_str("&author=");
            url.push_str(&encode_param(surname));
        }
        urls.push(url);
    }
    let results = parallel(urls, |url| {
        http::get_json(&url).and_then(|json| parse_search(&json, isbn.as_deref()))
    });
    let mut found = merge(results, |(_, work): &(Candidate, Option<String>)| {
        work.clone()
    })?;
    found.truncate(MAX);
    Ok(parallel(found, |(mut candidate, work)| {
        if let Some(work) = work.filter(|_| !cancel.load(Ordering::Relaxed))
            && let Ok(json) = http::get_json(&format!("{SITE}{work}.json"))
        {
            candidate.description = work_description(&json);
        }
        candidate
    }))
}

fn strings(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Книги поиска и адреса их произведений (`/works/OL…W`).
fn parse_search(
    root: &Value,
    wanted_isbn: Option<&str>,
) -> Result<Vec<(Candidate, Option<String>)>> {
    let docs = root
        .get("docs")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::BadResponse("docs".into()))?;
    Ok(docs
        .iter()
        .take(MAX)
        .filter_map(|doc| {
            let title = crate::text::clean(doc.get("title")?.as_str()?);
            let work = doc
                .get("key")
                .and_then(Value::as_str)
                .filter(|k| k.starts_with("/works/"))
                .map(str::to_string);
            let mut isbns: Vec<String> = strings(doc, "isbn")
                .iter()
                .filter_map(|s| clean::isbn(s))
                .collect();
            isbns.dedup();
            let isbn = wanted_isbn
                .filter(|w| isbns.iter().any(|i| i == w))
                .map(str::to_string)
                .or_else(|| isbns.into_iter().next());
            let language = pick_language(&strings(doc, "language"), &title);
            let cover = doc
                .get("cover_i")
                .and_then(Value::as_i64)
                .filter(|&id| id > 0)
                .map(|id| {
                    RemoteCover::new(format!(
                        "https://covers.openlibrary.org/b/id/{id}-L.jpg?default=false"
                    ))
                });
            let candidate = Candidate {
                authors: clean::dedupe(strings(doc, "author_name")),
                tags: clean::tags(&strings(doc, "subject")),
                publisher: strings(doc, "publisher").into_iter().next(),
                published: doc
                    .get("first_publish_year")
                    .and_then(Value::as_i64)
                    .map(|y| y.to_string()),
                language,
                isbn,
                url: work.as_ref().map(|w| format!("{SITE}{w}")),
                cover,
                title,
                ..Candidate::default()
            };
            Some((candidate, work))
        })
        .collect())
}

/// Язык книги из языков всех изданий: русский — у кириллического названия, иначе английский,
/// иначе первый.
fn pick_language(codes: &[String], title: &str) -> Option<String> {
    let has = |code: &str| codes.iter().any(|c| c == code);
    let cyrillic = title.chars().any(|c| matches!(c, 'А'..='я' | 'Ё' | 'ё'));
    let code = if codes.len() == 1 {
        codes[0].as_str()
    } else if cyrillic && has("rus") {
        "rus"
    } else if has("eng") {
        "eng"
    } else {
        codes.first()?.as_str()
    };
    clean::language(code)
}

/// Описание произведения: строка или `{ "type": "/type/text", "value": … }`.
fn work_description(work: &Value) -> Option<String> {
    let description = work.get("description")?;
    let text = description
        .as_str()
        .or_else(|| description.get("value")?.as_str())?;
    Some(clean::markdown_to_text(text)).filter(|d| !d.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_search() {
        let json: Value = serde_json::from_str(
            r#"{"numFound":1,"docs":[{"author_name":["Иван Петров","Ivan Petrov","Иван Петров"],"cover_i":123,
            "first_publish_year":1978,"isbn":["0575079789","9780575079786","9785170409600"],"key":"/works/OL1W",
            "language":["fre","eng","rus"],"publisher":["Gollancz","Penguin"],"title":"Звёздный путь",
            "subject":["Science fiction","nyt:paper=2020"]},{"key":"/works/OL2W"}]}"#,
        )
        .unwrap();
        let found = parse_search(&json, Some("9785170409600")).unwrap();
        assert_eq!(found.len(), 1);
        let (c, work) = &found[0];
        assert_eq!(work.as_deref(), Some("/works/OL1W"));
        assert_eq!(c.title, "Звёздный путь");
        assert_eq!(c.authors, ["Иван Петров", "Ivan Petrov"]);
        assert_eq!(c.isbn.as_deref(), Some("9785170409600"));
        assert_eq!(c.language.as_deref(), Some("ru"));
        assert_eq!(c.published.as_deref(), Some("1978"));
        assert_eq!(c.publisher.as_deref(), Some("Gollancz"));
        assert_eq!(c.tags, ["Science fiction"]);
        assert!(
            c.cover
                .as_ref()
                .unwrap()
                .url
                .ends_with("/b/id/123-L.jpg?default=false")
        );
        let none = parse_search(&json, None).unwrap();
        assert_eq!(none[0].0.isbn.as_deref(), Some("9780575079786"));
    }

    #[test]
    fn reads_work_description() {
        let plain: Value = serde_json::from_str(r#"{"description":"Текст."}"#).unwrap();
        assert_eq!(work_description(&plain).as_deref(), Some("Текст."));
        let typed: Value = serde_json::from_str(
            r#"{"description":{"type":"/type/text","value":"Первый.\r\n\r\nВторой."}}"#,
        )
        .unwrap();
        assert_eq!(
            work_description(&typed).as_deref(),
            Some("Первый.\n\nВторой.")
        );
        assert_eq!(work_description(&Value::Null), None);
    }
}

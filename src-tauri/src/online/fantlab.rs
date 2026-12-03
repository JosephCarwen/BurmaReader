//! Fantlab: поиск произведений (search-works), карточка произведения с классификатором и
//! циклами (work/…/extended) и издание с обложкой (edition/…): издатель, ISBN, год. Карточки
//! произведений и изданий запрашиваются параллельно. По ISBN ищутся издания (search-editions).

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use serde_json::Value;

use super::{Candidate, Query, RemoteCover, clean, http, merge, parallel};
use crate::error::{Error, Result};
use crate::server::http::encode_param;

const API: &str = "https://api.fantlab.ru";
const SITE: &str = "https://fantlab.ru";
const MAX: usize = 5;
/// Не книги: отрывки, сценарии, интервью, статьи, эссе, рецензии, справочные статьи,
/// стихотворения и прочее.
const SKIP: &[&str] = &[
    "excerpt",
    "scenario",
    "interview",
    "article",
    "essay",
    "review",
    "encyclopedy",
    "other",
    "poem",
    "film",
];

pub fn search(query: &Query, cancel: &AtomicBool) -> Result<Vec<Candidate>> {
    // По ISBN — издания, по названию — произведения; оба запроса идут параллельно.
    let mut branches = Vec::new();
    if let Some(isbn) = query.isbn() {
        branches.push(Some(isbn));
    }
    if !query.title().is_empty() {
        branches.push(None);
    }
    let mut results = parallel(branches, |branch| match branch {
        Some(isbn) => by_isbn(&isbn, cancel),
        None => by_title(query, cancel),
    });
    // Издание по ISBN обычно то же, что у произведения, найденного по названию: остаётся
    // произведение — у него жанры, цикл и описание.
    if let [Ok(editions), Ok(works)] = results.as_mut_slice() {
        editions.retain(|e| e.isbn.is_none() || works.iter().all(|w| w.isbn != e.isbn));
    }
    merge(results, |_| None::<()>)
}

fn by_isbn(isbn: &str, cancel: &AtomicBool) -> Result<Vec<Candidate>> {
    let url = format!("{API}/search-editions?q={isbn}&page=1&onlymatches=1");
    let editions: Vec<i64> = edition_hits(&http::get_json(&url)?)
        .into_iter()
        .take(2)
        .collect();
    let candidates = parallel(editions, |id| {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let json = http::get_json(&format!("{API}/edition/{id}")).ok()?;
        let mut candidate = parse_edition(&json)?.into_candidate();
        candidate.url = Some(format!("{SITE}/edition{id}"));
        Some(candidate)
    });
    Ok(candidates.into_iter().flatten().collect())
}

fn by_title(query: &Query, cancel: &AtomicBool) -> Result<Vec<Candidate>> {
    let mut hits = work_hits(&http::get_json(&works_url(&query.terms()))?)?;
    // С фамилией в другой форме произведение не находится — тогда по одному названию.
    if hits.is_empty() && query.surname().is_some() {
        hits = work_hits(&http::get_json(&works_url(&query.title()))?)?;
    }
    hits.truncate(MAX);
    Ok(parallel(hits, |hit| work(hit, cancel)))
}

fn works_url(terms: &str) -> String {
    format!(
        "{API}/search-works?q={}&page=1&onlymatches=1",
        encode_param(terms)
    )
}

/// Число: у Fantlab числа приходят и строками.
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())
}

fn float(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.trim().parse().ok())
}

fn string(v: &Value, key: &str) -> Option<String> {
    v.get(key)?
        .as_str()
        .map(crate::text::clean)
        .filter(|s| !s.is_empty())
}

/// Картинка с сайта: `/images/editions/big/1?r=…` → полный адрес.
fn image(path: &str) -> String {
    if path.starts_with("http") {
        path.to_string()
    } else if path.starts_with("//") {
        format!("https:{path}")
    } else {
        format!("{SITE}/{}", path.trim_start_matches('/'))
    }
}

/// Произведение из поиска: из выдачи поиска — запасная карточка, если подробная не придёт.
struct Hit {
    work: i64,
    edition: Option<i64>,
    basic: Candidate,
}

fn work_hits(list: &Value) -> Result<Vec<Hit>> {
    let items = list
        .as_array()
        .ok_or_else(|| Error::BadResponse("search-works".into()))?;
    Ok(items
        .iter()
        .filter(|w| !SKIP.contains(&w.get("name_eng").and_then(Value::as_str).unwrap_or("")))
        .filter_map(|w| {
            let work = int(w.get("work_id")?)?;
            let title = string(w, "rusname").or_else(|| string(w, "name"))?;
            let authors = (1..=5)
                .filter_map(|i| string(w, &format!("autor{i}_rusname")))
                .collect();
            let edition = ["pic_edition_id", "pic_edition_id_auto"]
                .iter()
                .filter_map(|key| w.get(*key).and_then(int))
                .find(|&id| id > 0);
            let basic = Candidate {
                title,
                authors,
                published: w
                    .get("year")
                    .and_then(int)
                    .filter(|&y| y > 0)
                    .map(|y| y.to_string()),
                ..Candidate::default()
            };
            Some(Hit {
                work,
                edition,
                basic,
            })
        })
        .collect())
}

fn edition_hits(list: &Value) -> Vec<i64> {
    let items = list.as_array().or_else(|| list.get("matches")?.as_array());
    items
        .into_iter()
        .flatten()
        .filter_map(|e| int(e.get("edition_id")?))
        .collect()
}

/// Карточка произведения и издание с его обложкой — параллельно.
fn work(hit: Hit, cancel: &AtomicBool) -> Candidate {
    if cancel.load(Ordering::Relaxed) {
        return hit.basic;
    }
    let (work, edition) = thread::scope(|s| {
        let edition = hit
            .edition
            .map(|id| s.spawn(move || http::get_json(&format!("{API}/edition/{id}"))));
        let work = http::get_json(&format!("{API}/work/{}/extended", hit.work));
        (work, edition.and_then(|h| h.join().ok()))
    });
    let mut candidate = work
        .ok()
        .and_then(|json| parse_work(&json))
        .unwrap_or(hit.basic);
    candidate.url = Some(format!("{SITE}/work{}", hit.work));
    if let Some(edition) = edition
        .and_then(|r| r.ok())
        .as_ref()
        .and_then(parse_edition)
    {
        edition.fill(&mut candidate);
    }
    candidate
}

fn parse_work(w: &Value) -> Option<Candidate> {
    let original = string(w, "work_name_orig");
    let title = string(w, "work_name").or_else(|| original.clone())?;
    // Язык произведения — язык оригинала; у переводного (русское название) книга — на русском.
    // Язык издания, если оно есть, заменит его (fill).
    let language = if original.as_ref().is_some_and(|o| *o != title) {
        Some("ru".to_string())
    } else {
        w.get("lang_code")
            .and_then(Value::as_str)
            .and_then(clean::language)
    };
    let authors = w
        .get("authors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|a| {
            a.get("type")
                .and_then(Value::as_str)
                .is_none_or(|t| t == "autor")
        })
        .filter_map(|a| string(a, "name"))
        .collect();
    // Цикл — самый глубокий в первой цепочке (корень → … → цикл книги).
    let series = w
        .pointer("/parents/cycles/0")
        .and_then(Value::as_array)
        .and_then(|chain| chain.last())
        .and_then(|cycle| string(cycle, "work_name"));
    Some(Candidate {
        title,
        authors,
        series,
        tags: genres(w.get("classificatory").unwrap_or(&Value::Null)),
        published: w
            .get("work_year")
            .and_then(int)
            .filter(|&y| y > 0)
            .map(|y| y.to_string()),
        language,
        description: w
            .get("work_description")
            .and_then(Value::as_str)
            .map(clean::bbcode_to_text)
            .filter(|d| !d.is_empty()),
        cover: string(w, "image").map(|path| RemoteCover::new(image(&path))),
        ..Candidate::default()
    })
}

/// Жанры классификатора: группа «Жанры/поджанры» (id 1), пункты, которые отметили
/// не меньше половины классифицировавших.
fn genres(classificatory: &Value) -> Vec<String> {
    fn collect(list: Option<&Value>, out: &mut Vec<String>) {
        for genre in list.and_then(Value::as_array).into_iter().flatten() {
            if genre.get("percent").and_then(float).unwrap_or(0.0) < 0.5 {
                continue;
            }
            if let Some(label) = string(genre, "label") {
                out.push(label);
            }
            collect(genre.get("genre"), out);
        }
    }
    let mut out = Vec::new();
    for group in classificatory
        .get("genre_group")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if group.get("genre_group_id").and_then(int) == Some(1) {
            collect(group.get("genre"), &mut out);
        }
    }
    clean::tags(&out)
}

/// Издание: издатель, ISBN, год, обложка.
struct Edition {
    title: Option<String>,
    authors: Vec<String>,
    publisher: Option<String>,
    isbn: Option<String>,
    year: Option<i64>,
    language: Option<String>,
    image: Option<String>,
}

fn parse_edition(e: &Value) -> Option<Edition> {
    e.get("edition_id")?;
    let names = |key: &str| -> Vec<String> {
        e.pointer(&format!("/creators/{key}"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|p| {
                p.get("type")
                    .and_then(Value::as_str)
                    .is_none_or(|t| t != "art")
            })
            .filter_map(|p| string(p, "name"))
            .collect()
    };
    let publishers = names("publishers");
    Some(Edition {
        title: string(e, "edition_name"),
        authors: names("authors"),
        publisher: (!publishers.is_empty()).then(|| publishers.join(", ")),
        isbn: e
            .get("isbns")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find_map(clean::isbn),
        year: e.get("year").and_then(int).filter(|&y| y > 0),
        language: e
            .get("lang_code")
            .and_then(Value::as_str)
            .and_then(clean::language),
        image: string(e, "image").map(|path| image(&path)),
    })
}

impl Edition {
    /// Издание с обложкой произведения: издатель, ISBN и год — его.
    fn fill(self, c: &mut Candidate) {
        if self.publisher.is_some() {
            c.publisher = self.publisher;
        }
        if self.isbn.is_some() {
            c.isbn = self.isbn;
        }
        if let Some(year) = self.year {
            c.published = Some(year.to_string());
        }
        if self.language.is_some() {
            c.language = self.language;
        }
        if c.cover.is_none() {
            c.cover = self.image.map(RemoteCover::new);
        }
    }

    fn into_candidate(self) -> Candidate {
        Candidate {
            title: self.title.unwrap_or_default(),
            authors: self.authors,
            publisher: self.publisher,
            isbn: self.isbn,
            published: self.year.map(|y| y.to_string()),
            language: self.language,
            cover: self.image.map(RemoteCover::new),
            ..Candidate::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn parses_search_hits() {
        let list = json(
            r#"[{"work_id":11,"rusname":"Звёздный путь","name":"","name_eng":"novel","autor1_rusname":"Иван Петров",
            "autor2_rusname":"","pic_edition_id":"0","pic_edition_id_auto":205,"year":1998},
            {"work_id":12,"rusname":"«Звёздный путь»","name_eng":"excerpt"},
            {"work_id":"13","rusname":"","name":"Star Path","name_eng":"story","year":0}]"#,
        );
        let hits = work_hits(&list).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[0].work, hits[0].edition), (11, Some(205)));
        assert_eq!(hits[0].basic.authors, ["Иван Петров"]);
        assert_eq!(hits[0].basic.published.as_deref(), Some("1998"));
        assert_eq!(
            (hits[1].work, hits[1].basic.title.as_str()),
            (13, "Star Path")
        );
        assert_eq!(hits[1].basic.published, None);
    }

    #[test]
    fn parses_work_and_edition() {
        let work = json(
            r#"{"work_id":11,"work_name":"Звёздный путь","work_name_orig":"","work_year":1998,"lang_code":"ru",
            "authors":[{"id":1,"name":"Иван Петров","type":"autor"}],
            "work_description":"Первый [i]абзац[/i].\r\nВторой.",
            "image":"/images/editions/big/205?r=1",
            "parents":{"cycles":[[{"work_id":2,"work_name":"Галактика","work_type":"цикл"},{"work_id":3,"work_name":"Путь","work_type":"цикл"}]]},
            "classificatory":{"genre_group":[{"genre_group_id":1,"genre":[{"label":"Фантастика","percent":1,
            "genre":[{"label":"Космоопера","percent":"0.6"},{"label":"Киберпанк","percent":0.2}]}]},
            {"genre_group_id":3,"genre":[{"label":"Космос","percent":1}]}]}}"#,
        );
        let mut c = parse_work(&work).unwrap();
        assert_eq!(c.title, "Звёздный путь");
        assert_eq!(c.authors, ["Иван Петров"]);
        assert_eq!(c.series.as_deref(), Some("Путь"));
        assert_eq!(c.tags, ["Фантастика", "Космоопера"]);
        assert_eq!(c.description.as_deref(), Some("Первый абзац.\n\nВторой."));
        assert_eq!(
            c.cover.as_ref().unwrap().url,
            "https://fantlab.ru/images/editions/big/205?r=1"
        );
        let edition = json(
            r#"{"edition_id":205,"edition_name":"Звёздный путь","year":2015,"lang_code":"ru",
            "creators":{"authors":[{"id":"1","name":"Иван Петров","type":"autor"}],
            "publishers":[{"id":"33","name":"АСТ","type":"publisher"},{"id":"34","name":"Астрель","type":"publisher"}]},
            "isbns":["978-5-17-088647-0"],"image":"/images/editions/big/205?r=1"}"#,
        );
        parse_edition(&edition).unwrap().fill(&mut c);
        assert_eq!(c.publisher.as_deref(), Some("АСТ, Астрель"));
        assert_eq!(c.isbn.as_deref(), Some("9785170886470"));
        assert_eq!(c.published.as_deref(), Some("2015"));
    }

    #[test]
    fn translated_work_is_in_russian() {
        let work = json(
            r#"{"work_id":7,"work_name":"Левая рука","work_name_orig":"The Left Hand","lang_code":"en"}"#,
        );
        let mut c = parse_work(&work).unwrap();
        assert_eq!(c.title, "Левая рука");
        assert_eq!(c.language.as_deref(), Some("ru"));
        let original = json(r#"{"work_id":8,"work_name":"The Left Hand","lang_code":"en"}"#);
        assert_eq!(
            parse_work(&original).unwrap().language.as_deref(),
            Some("en")
        );
        // Язык издания важнее.
        let edition = json(r#"{"edition_id":9,"edition_name":"Левая рука","lang_code":"uk"}"#);
        parse_edition(&edition).unwrap().fill(&mut c);
        assert_eq!(c.language.as_deref(), Some("uk"));
    }

    #[test]
    fn reads_edition_hits() {
        assert_eq!(
            edition_hits(&json(r#"[{"edition_id":5},{"edition_id":"6"}]"#)),
            [5, 6]
        );
        assert_eq!(
            edition_hits(&json(r#"{"matches":[{"edition_id":7}],"total":1}"#)),
            [7]
        );
    }
}

//! Резервная копия метаданных в папке книги — metadata.opf, как в Calibre (OPF 2.0 с полями
//! calibre:series, calibre:rating…). Изменённые книги отмечаются в dirty_books (derived::refresh,
//! обложка), файлы пишет фоновый поток (crate::backup), когда интерфейс ничего не просит.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use quick_xml::escape::escape;
use rusqlite::{Connection, OptionalExtension, params};

use super::Library;
use super::queries;
use super::sort;
use crate::error::{Error, Result};

pub const FILE_NAME: &str = "metadata.opf";

/// Отмечает книгу: её metadata.opf надо переписать.
pub fn mark(conn: &Connection, id: i64) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO dirty_books (book_id) VALUES (?1)
         ON CONFLICT(book_id) DO UPDATE SET stamp = stamp + 1",
    )?
    .execute([id])?;
    Ok(())
}

/// Сколько книг ждут записи.
pub fn pending(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("SELECT count(*) FROM dirty_books", [], |r| r.get(0))?)
}

/// Пишет metadata.opf отмеченных книг с номерами больше `after` (не больше `limit` книг).
/// Возвращает номер последней книги пачки (None — дальше отмеченных нет) и сколько книг ещё ждут.
/// Файл с тем же текстом не перезаписывается. Файл, который не удалось записать (занят другой
/// программой), остаётся отмеченным: его перепишет следующий проход, а очередь не стоит.
pub fn write_dirty(
    conn: &Connection,
    lib: &Library,
    after: i64,
    limit: usize,
) -> Result<(Option<i64>, i64)> {
    let batch: Vec<(i64, i64)> = conn
        .prepare_cached(
            "SELECT book_id, stamp FROM dirty_books WHERE book_id > ?1 ORDER BY book_id LIMIT ?2",
        )?
        .query_map(
            params![after, i64::try_from(limit).unwrap_or(i64::MAX)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?
        .collect::<rusqlite::Result<_>>()?;
    let last = batch.last().map(|&(id, _)| id);
    let mut done = Vec::with_capacity(batch.len());
    for (id, stamp) in batch {
        match render(conn, lib, id) {
            Ok((dir, xml)) => {
                let path = lib.book_dir(&dir).join(FILE_NAME);
                // Папки нет — книгу удалили или переносят: писать некуда.
                let unchanged = || fs::read(&path).is_ok_and(|old| old == xml.as_bytes());
                if path.parent().is_some_and(Path::is_dir)
                    && !unchanged()
                    && fs::write(&path, &xml).is_err()
                {
                    continue;
                }
            }
            Err(Error::NotFound) => {}
            Err(e) => return Err(e),
        }
        done.push((id, stamp));
    }
    // Отметки снимаются одной транзакцией: по одной на книгу журнал базы рос на каждую книгу.
    // Книгу изменили, пока писали файл (stamp вырос), — отметка остаётся.
    let tx = conn.unchecked_transaction()?;
    {
        let mut delete =
            tx.prepare_cached("DELETE FROM dirty_books WHERE book_id = ?1 AND stamp = ?2")?;
        for (id, stamp) in &done {
            delete.execute(params![id, stamp])?;
        }
    }
    tx.commit()?;
    Ok((last, pending(conn)?))
}

fn esc(s: &str) -> String {
    escape(s).into_owned()
}

/// Папка книги и текст metadata.opf.
pub fn render(conn: &Connection, lib: &Library, id: i64) -> Result<(String, String)> {
    let d = queries::book_details(conn, id)?;
    let cover: Option<String> = conn
        .query_row(
            "SELECT file_name FROM covers WHERE book_id = ?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    let mut x = String::from(
        "<?xml version='1.0' encoding='utf-8'?>\n\
         <package xmlns=\"http://www.idpf.org/2007/opf\" unique-identifier=\"burma_id\" version=\"2.0\">\n  \
         <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:opf=\"http://www.idpf.org/2007/opf\">\n",
    );
    let line = |x: &mut String, s: String| {
        x.push_str("    ");
        x.push_str(&s);
        x.push('\n');
    };
    line(
        &mut x,
        format!(
            "<dc:identifier opf:scheme=\"burmareader\" id=\"burma_id\">{}:{}</dc:identifier>",
            esc(lib.id()),
            d.id
        ),
    );
    line(&mut x, format!("<dc:title>{}</dc:title>", esc(&d.title)));
    for author in &d.authors {
        line(
            &mut x,
            format!(
                "<dc:creator opf:role=\"aut\" opf:file-as=\"{}\">{}</dc:creator>",
                esc(&sort::author_sort(author)),
                esc(author)
            ),
        );
    }
    let optional = [
        ("dc:publisher", &d.publisher),
        ("dc:date", &d.published),
        ("dc:language", &d.language),
        ("dc:description", &d.description),
    ];
    for (tag, value) in optional {
        if let Some(v) = value {
            line(&mut x, format!("<{tag}>{}</{tag}>", esc(v)));
        }
    }
    if let Some(isbn) = &d.isbn {
        line(
            &mut x,
            format!(
                "<dc:identifier opf:scheme=\"ISBN\">{}</dc:identifier>",
                esc(isbn)
            ),
        );
    }
    for tag in &d.tags {
        line(&mut x, format!("<dc:subject>{}</dc:subject>", esc(tag)));
    }
    let meta = |x: &mut String, name: &str, content: &str| {
        line(
            x,
            format!("<meta name=\"{name}\" content=\"{}\"/>", esc(content)),
        );
    };
    if let Some(series) = &d.series {
        meta(&mut x, "calibre:series", series);
        if let Some(index) = d.series_index {
            meta(&mut x, "calibre:series_index", &index.to_string());
        }
    }
    if d.rating > 0 {
        // Calibre хранит оценку в десятибалльной шкале.
        meta(
            &mut x,
            "calibre:rating",
            &(u32::from(d.rating) * 2).to_string(),
        );
    }
    meta(&mut x, "calibre:timestamp", &iso_date(d.added_at));
    if d.status != super::shelves::ReadStatus::None {
        meta(&mut x, "burmareader:status", d.status.name());
    }
    for shelf in &d.shelves {
        meta(&mut x, "burmareader:shelf", shelf);
    }
    if !d.custom.is_empty() {
        let mut keys: Vec<&String> = d.custom.keys().collect();
        keys.sort();
        let ordered: serde_json::Map<String, serde_json::Value> = keys
            .into_iter()
            .map(|k| (k.clone(), d.custom[k].clone()))
            .collect();
        meta(
            &mut x,
            "burmareader:custom",
            &serde_json::Value::Object(ordered).to_string(),
        );
    }
    x.push_str("  </metadata>\n");
    if let Some(cover) = cover {
        let _ = write!(
            x,
            "  <guide>\n    <reference type=\"cover\" title=\"Cover\" href=\"{}\"/>\n  </guide>\n",
            esc(&cover)
        );
    }
    x.push_str("</package>\n");
    Ok((d.path, x))
}

/// Секунды Unix → «ГГГГ-ММ-ДДTчч:мм:сс+00:00» (без внешних крейтов).
fn iso_date(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rest = secs.rem_euclid(86_400);
    // Перевод дней от 1970-01-01 в дату — алгоритм civil_from_days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}+00:00",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_dates() {
        assert_eq!(iso_date(0), "1970-01-01T00:00:00+00:00");
        assert_eq!(iso_date(951_782_400), "2000-02-29T00:00:00+00:00");
        assert_eq!(iso_date(1_764_590_400 + 3_723), "2025-12-01T13:02:03+00:00");
    }
}

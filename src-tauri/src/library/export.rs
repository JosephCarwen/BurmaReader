//! Экспорт, как «Сохранить на диск» в Calibre: файлы книг в папку по шаблону и таблица CSV.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::custom;
use super::edit::Tick;
use super::paths::{BookFields, FolderTemplate};
use super::queries::{self, BookDetails};
use super::sort;
use super::write::unique_name;
use super::{Library, opf};
use crate::error::{Error, Result};
use crate::formats::Format;

/// Шаблон экспорта по умолчанию: папка автора, файлы по названию.
pub const DEFAULT_TEMPLATE: &str = "{author}/{title}";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExportOptions {
    pub target: PathBuf,
    /// Путь файла без расширения: части через «/», последняя — имя.
    pub template: String,
    /// Какие форматы (None — все).
    #[serde(default)]
    pub formats: Option<Vec<String>>,
    #[serde(default)]
    pub cover: bool,
    #[serde(default)]
    pub opf: bool,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub books: usize,
    pub files: usize,
    /// Сколько файлов не удалось записать (нет исходного файла, нет доступа…).
    pub failed: usize,
}

fn fields<'a>(d: &'a BookDetails, author: &'a str, author_sort: &'a str) -> BookFields<'a> {
    BookFields {
        author,
        author_sort,
        title: &d.title,
        series: d.series.as_deref(),
        series_index: d.series_index,
        publisher: d.publisher.as_deref(),
        language: d.language.as_deref(),
        published: d.published.as_deref(),
        id: d.id,
    }
}

/// Копирует файлы книг в `options.target` по шаблону; `tick` — ход работы.
pub fn export_files(
    conn: &Connection,
    lib: &Library,
    ids: &[i64],
    options: &ExportOptions,
    tick: Tick<'_>,
) -> Result<ExportResult> {
    if inside_library(lib, &options.target) {
        return Err(Error::InvalidInput("target".into()));
    }
    let template = FolderTemplate::parse_export(&options.template)?;
    let wanted: Option<Vec<String>> = options
        .formats
        .as_ref()
        .map(|list| list.iter().map(|f| f.to_uppercase()).collect());
    let mut result = ExportResult::default();
    let total = ids.len() as u64;
    for (n, &id) in ids.iter().enumerate() {
        tick(n as u64, total)?;
        let Ok(d) = queries::book_details(conn, id) else {
            continue;
        };
        let author = d.authors.join(" & ");
        let author_sort = d
            .authors
            .first()
            .map(|a| sort::author_sort(a))
            .unwrap_or_default();
        let relative = template.render(&fields(&d, &author, &author_sort));
        let (dir_part, stem) = relative.rsplit_once('/').unwrap_or(("", &relative));
        let dir = dir_part
            .split('/')
            .filter(|p| !p.is_empty())
            .fold(options.target.clone(), |p, part| p.join(part));
        if fs::create_dir_all(&dir).is_err() {
            result.failed += 1;
            continue;
        }
        let source_dir = lib.book_dir(&d.path);
        let mut copy = |from: &Path, extension: &str| {
            let name = unique_name(&dir, &format!("{stem}.{extension}"));
            match fs::copy(from, dir.join(name)) {
                Ok(_) => result.files += 1,
                Err(_) => result.failed += 1,
            }
        };
        for f in &d.formats {
            if wanted.as_ref().is_some_and(|w| !w.contains(&f.format)) {
                continue;
            }
            let extension = Format::from_code(&f.format).map_or("bin", Format::extension);
            copy(&source_dir.join(&f.file_name), extension);
        }
        if options.cover
            && let Some((path, file_name)) = queries::cover_file(conn, id)?
        {
            let extension = Path::new(&file_name)
                .extension()
                .map_or_else(|| "jpg".to_string(), |e| e.to_string_lossy().into_owned());
            copy(&lib.book_dir(&path).join(&file_name), &extension);
        }
        if options.opf {
            let (_, xml) = opf::render(conn, lib, id)?;
            let name = unique_name(&dir, &format!("{stem}.opf"));
            match fs::write(dir.join(name), xml) {
                Ok(()) => result.files += 1,
                Err(_) => result.failed += 1,
            }
        }
        result.books += 1;
    }
    tick(total, total)?;
    Ok(result)
}

/// Папка внутри библиотеки (или она сама): туда не сохраняем — проверка библиотеки сочла бы
/// файлы лишними.
pub fn inside_library(lib: &Library, target: &Path) -> bool {
    let norm = |p: &Path| {
        let mut s = p.to_string_lossy().replace('\\', "/").to_lowercase();
        if !s.ends_with('/') {
            s.push('/');
        }
        s
    };
    norm(target).starts_with(&norm(lib.root()))
}

/// Поле CSV: в кавычках, если в нём есть разделитель, кавычка или перевод строки.
fn cell(value: &str) -> String {
    if value.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

/// Слова таблицы CSV на языке интерфейса (их передаёт фронтенд; по умолчанию — русские).
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvLabels {
    /// Заголовки столбцов после id: название, авторы, серия, номер в серии, оценка, теги,
    /// издатель, издана, язык, ISBN, форматы, добавлена, статус, полки.
    pub headers: Vec<String>,
    pub want: String,
    pub reading: String,
    pub read: String,
    pub yes: String,
    pub no: String,
}

impl Default for CsvLabels {
    fn default() -> Self {
        let headers = [
            "Название",
            "Авторы",
            "Серия",
            "Номер в серии",
            "Оценка",
            "Теги",
            "Издатель",
            "Издана",
            "Язык",
            "ISBN",
            "Форматы",
            "Добавлена",
            "Статус",
            "Полки",
        ];
        Self {
            headers: headers.into_iter().map(str::to_string).collect(),
            want: "Хочу".into(),
            reading: "Читаю".into(),
            read: "Прочитано".into(),
            yes: "да".into(),
            no: "нет".into(),
        }
    }
}

/// Число заголовков после id.
const HEADERS: usize = 14;

/// Таблица CSV: разделитель «;», UTF-8 с BOM — так её правильно открывает Excel в русской
/// Windows. Возвращает число книг.
pub fn export_csv(
    conn: &Connection,
    ids: &[i64],
    target: &Path,
    labels: &CsvLabels,
    tick: Tick<'_>,
) -> Result<usize> {
    let columns = custom::list(conn)?;
    let mut out = String::from("\u{feff}");
    let fallback;
    let labels = if labels.headers.len() == HEADERS {
        labels
    } else {
        fallback = CsvLabels::default();
        &fallback
    };
    let mut header = vec!["id".to_string()];
    header.extend(labels.headers.iter().cloned());
    header.extend(columns.iter().map(|c| c.name.clone()));
    out.push_str(&header.iter().map(|h| cell(h)).collect::<Vec<_>>().join(";"));
    out.push_str("\r\n");
    let total = ids.len() as u64;
    let mut written = 0;
    for (n, &id) in ids.iter().enumerate() {
        if n % 100 == 0 {
            tick(n as u64, total)?;
        }
        let Ok(d) = queries::book_details(conn, id) else {
            continue;
        };
        let mut row = vec![
            d.id.to_string(),
            d.title.clone(),
            d.authors.join(" & "),
            d.series.clone().unwrap_or_default(),
            d.series_index.map(|i| i.to_string()).unwrap_or_default(),
            if d.rating > 0 {
                d.rating.to_string()
            } else {
                String::new()
            },
            d.tags.join(", "),
            d.publisher.clone().unwrap_or_default(),
            d.published.clone().unwrap_or_default(),
            d.language.clone().unwrap_or_default(),
            d.isbn.clone().unwrap_or_default(),
            d.formats
                .iter()
                .map(|f| f.format.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            added(d.added_at),
            status_label(d.status, labels).to_string(),
            d.shelves.join(", "),
        ];
        for column in &columns {
            let value = match d.custom.get(&column.label) {
                None | Some(serde_json::Value::Null) => String::new(),
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(serde_json::Value::Array(items)) => items
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                Some(serde_json::Value::Number(n)) if column.kind == custom::ColumnKind::Bool => {
                    if n.as_i64() == Some(0) {
                        labels.no.clone()
                    } else {
                        labels.yes.clone()
                    }
                }
                Some(v) => v.to_string(),
            };
            row.push(value);
        }
        let _ = write!(
            out,
            "{}\r\n",
            row.iter().map(|v| cell(v)).collect::<Vec<_>>().join(";")
        );
        written += 1;
    }
    let temp = target.with_extension("csv.tmp");
    fs::write(&temp, out)?;
    fs::rename(&temp, target)?;
    tick(total, total)?;
    Ok(written)
}

/// Статус чтения словами (как в интерфейсе).
fn status_label(status: super::shelves::ReadStatus, labels: &CsvLabels) -> &str {
    use super::shelves::ReadStatus;
    match status {
        ReadStatus::None => "",
        ReadStatus::Want => &labels.want,
        ReadStatus::Reading => &labels.reading,
        ReadStatus::Read => &labels.read,
    }
}

/// Дата добавления: ГГГГ-ММ-ДД.
fn added(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_cells_and_dates() {
        assert_eq!(cell("просто"), "просто");
        assert_eq!(cell("а;б"), "\"а;б\"");
        assert_eq!(cell("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(added(951_782_400), "2000-02-29");
    }
}

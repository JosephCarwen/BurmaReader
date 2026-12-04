//! Преобразование книг библиотеки в другой формат (crate::convert): результат добавляется к книге
//! новым форматом, исходный файл не трогается. Книги преобразуются параллельно (rayon, потоки ниже
//! обычного приоритета), файлы и база пишутся в потоке задания по одной книге.

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

use super::edit::Tick;
use super::{Library, files};
use crate::convert;
use crate::error::{Error, Result};
use crate::formats::Format;
use crate::formats::embed::{CoverImage, Metadata};

/// Готовых файлов, ждущих записи, не больше этого: на сотне книг память не растёт.
const PENDING: usize = 4;

/// Из каких форматов книги получается `to`, лучший первым: FB2 из FB2.ZIP — та же разметка.
pub fn sources(to: Format) -> &'static [Format] {
    match to {
        Format::Epub => &[Format::Fb2, Format::Fbz],
        Format::Fb2 => &[Format::Fbz, Format::Epub],
        _ => &[],
    }
}

/// Итог преобразования: сколько книг получили новый формат и почему остальные — нет.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertResult {
    /// Код нового формата.
    pub format: &'static str,
    pub converted: u64,
    /// У книги этот формат уже есть.
    pub existing: u64,
    /// Не из чего преобразовать.
    pub unsupported: u64,
    pub failed: u64,
    /// Первая ошибка: книга и причина.
    pub error: Option<ConvertError>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ConvertError {
    pub title: String,
    pub code: &'static str,
    pub detail: String,
}

/// Метаданные библиотеки для записи в файл книги (копии на устройство, преобразование), папка
/// книги и файл её обложки.
#[derive(Debug, Clone)]
pub struct FileMeta {
    pub meta: Metadata,
    pub dir: PathBuf,
    pub cover: Option<PathBuf>,
}

pub fn file_meta(conn: &Connection, lib: &Library, id: i64) -> Result<FileMeta> {
    let (mut meta, path, cover): (Metadata, String, Option<String>) = conn
        .prepare_cached(
            "SELECT b.title, s.name, b.series_index, b.rating, b.description, b.publisher,
                    b.language, b.published, b.isbn, b.path, c.file_name
             FROM books b
             LEFT JOIN series s ON s.id = b.series_id
             LEFT JOIN covers c ON c.book_id = b.id
             WHERE b.id = ?1",
        )?
        .query_row([id], |r| {
            Ok((
                Metadata {
                    title: r.get(0)?,
                    series: r.get(1)?,
                    series_index: r.get(2)?,
                    rating: r.get(3)?,
                    description: r.get(4)?,
                    publisher: r.get(5)?,
                    language: r.get(6)?,
                    published: r.get(7)?,
                    isbn: r.get(8)?,
                    ..Metadata::default()
                },
                r.get(9)?,
                r.get(10)?,
            ))
        })
        .optional()?
        .ok_or(Error::NotFound)?;
    meta.authors = conn
        .prepare_cached(
            "SELECT a.name, a.sort FROM book_authors ba JOIN authors a ON a.id = ba.author_id
             WHERE ba.book_id = ?1 ORDER BY ba.position",
        )?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    meta.tags = conn
        .prepare_cached(
            "SELECT t.name FROM book_tags bt JOIN tags t ON t.id = bt.tag_id
             WHERE bt.book_id = ?1 ORDER BY t.sort",
        )?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let dir = lib.book_dir(&path);
    let cover = cover.map(|name| dir.join(name));
    Ok(FileMeta { meta, dir, cover })
}

/// Сколько из книг `list` (номера через запятую) можно преобразовать в каждый формат:
/// есть исходный формат, а этого ещё нет.
pub fn convertible(conn: &Connection, list: &str) -> Result<Vec<(&'static str, i64)>> {
    convert::TARGETS
        .iter()
        .map(|&to| {
            let from = sources(to)
                .iter()
                .map(|f| format!("'{}'", f.code()))
                .collect::<Vec<_>>()
                .join(",");
            let n = conn.query_row(
                &format!(
                    "SELECT count(DISTINCT f.book_id) FROM formats f
                     WHERE f.book_id IN ({list}) AND f.format IN ({from})
                       AND NOT EXISTS (SELECT 1 FROM formats g
                                        WHERE g.book_id = f.book_id AND g.format = ?1)"
                ),
                [to.code()],
                |r| r.get(0),
            )?;
            Ok((to.code(), n))
        })
        .collect()
}

/// Книга, которую преобразуем.
struct Task {
    id: i64,
    from: Format,
    source: PathBuf,
    file: FileMeta,
}

/// Преобразует книги `ids` в формат `to`. `cancelled` проверяют потоки преобразования,
/// `tick(done, total)` — после каждой книги (ошибка, то есть отмена, останавливает работу;
/// преобразованные к тому времени книги остаются с новым форматом).
pub fn convert_books(
    lib: &Library,
    ids: &[i64],
    to: Format,
    now: i64,
    cancelled: &(dyn Fn() -> bool + Sync),
    tick: Tick<'_>,
) -> Result<ConvertResult> {
    if !convert::TARGETS.contains(&to) {
        return Err(Error::UnsupportedFormat);
    }
    let mut conn = lib.connect()?;
    let mut result = ConvertResult {
        format: to.code(),
        ..ConvertResult::default()
    };
    let tasks = plan(&conn, lib, ids, to, &mut result)?;
    let total = tasks.len() as u64;
    tick(0, total)?;

    let stop = AtomicBool::new(false);
    let halted = || stop.load(Ordering::Relaxed) || cancelled();
    let (sender, receiver) = crossbeam_channel::bounded::<(usize, Result<Vec<u8>>)>(PENDING);
    std::thread::scope(|scope| {
        let (tasks, halted) = (&tasks, &halted);
        scope.spawn(move || {
            let run = || {
                tasks
                    .par_iter()
                    .enumerate()
                    .for_each_with(sender, |sender, (i, task)| {
                        if !halted() {
                            let _ = sender.send((i, produce(task, to)));
                        }
                    });
            };
            match crate::import::worker_pool("convert") {
                Ok(pool) => pool.install(run),
                Err(_) => run(),
            }
        });

        let mut done = 0;
        let outcome = receiver.iter().try_for_each(|(i, data)| {
            let task = &tasks[i];
            let added = data
                .and_then(|data| files::add_format_bytes(&mut conn, lib, task.id, to, &data, now));
            match added {
                Ok(_) => result.converted += 1,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(e) => {
                    result.failed += 1;
                    result.error.get_or_insert_with(|| ConvertError {
                        title: task.file.meta.title.clone(),
                        code: e.code(),
                        detail: e.to_string(),
                    });
                }
            }
            done += 1;
            tick(done, total)
        });
        if outcome.is_err() {
            stop.store(true, Ordering::Relaxed);
            // Дочитываем канал, чтобы потоки преобразования не повисли на send().
            for _ in receiver.iter() {}
        }
        outcome
    })?;
    Ok(result)
}

/// Что преобразовывать: у книги есть исходный формат, а нужного ещё нет.
fn plan(
    conn: &Connection,
    lib: &Library,
    ids: &[i64],
    to: Format,
    result: &mut ConvertResult,
) -> Result<Vec<Task>> {
    let mut formats =
        conn.prepare_cached("SELECT format, file_name FROM formats WHERE book_id = ?1")?;
    let mut tasks = Vec::new();
    for &id in ids {
        let files: Vec<(String, String)> = formats
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        if files.iter().any(|(code, _)| code == to.code()) {
            result.existing += 1;
            continue;
        }
        let source = sources(to).iter().find_map(|&from| {
            files
                .iter()
                .find(|(code, _)| code == from.code())
                .map(|(_, name)| (from, name))
        });
        let Some((from, name)) = source else {
            result.unsupported += 1;
            continue;
        };
        let file = match file_meta(conn, lib, id) {
            Ok(file) => file,
            // Книгу удалили, пока задание ждало очереди.
            Err(Error::NotFound) => continue,
            Err(e) => return Err(e),
        };
        tasks.push(Task {
            id,
            from,
            source: file.dir.join(name),
            file,
        });
    }
    Ok(tasks)
}

/// Файл книги в новом формате. Ошибка разбора одной книги (даже паника) — её ошибка, не задания.
fn produce(task: &Task, to: Format) -> Result<Vec<u8>> {
    let cover = task
        .file
        .cover
        .as_ref()
        .and_then(|path| fs::read(path).ok())
        .and_then(CoverImage::new);
    catch_unwind(AssertUnwindSafe(|| {
        convert::convert(&task.source, task.from, to, &task.file.meta, cover.as_ref())
    }))
    .unwrap_or_else(|_| Err(Error::Other("panic".into())))
}

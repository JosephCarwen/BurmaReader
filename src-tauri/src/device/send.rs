//! Отправка книг на устройство: лучший формат для устройства, имена файлов, проверка места,
//! запись. Файлы ложатся в одну папку под теми же именами, что в библиотеке (по имени файла
//! синхронизация позиций MoonReader узнаёт книгу); тот же файл того же размера не пишется снова.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::PathBuf;

use rusqlite::Connection;
use serde::Serialize;

use super::{Device, Location, drive};
use crate::error::{Error, Result};
use crate::formats::Format;
use crate::library::Library;
use crate::library::edit::Tick;

/// Файлы в папке на устройстве: имя в нижнем регистре → размер.
pub type Existing = HashMap<String, u64>;

/// Кусок записи: между кусками — прогресс и проверка отмены.
pub const CHUNK: usize = 256 * 1024;

/// Ход отправки: `tick(байт записано, байт всего)`; ошибка (отмена) останавливает её. Send:
/// с устройством MTP работает свой поток.
pub type Progress<'a> = &'a mut (dyn FnMut(u64, u64) -> Result<()> + Send);

/// Куда пишутся книги: папка на диске или на устройстве MTP.
pub trait Target {
    /// Файлы, которые уже лежат в папке.
    fn existing(&mut self) -> Result<Existing>;
    /// Свободное место (None — неизвестно).
    fn free_space(&mut self) -> Option<u64>;
    /// Пишет файл `name` размером `size` (прежний файл с этим именем заменяется); `wrote` —
    /// сколько байт файла записано, его ошибка (отмена) прерывает запись без следа на устройстве.
    /// Ошибки DeviceGone и DeviceFull останавливают отправку, остальные — только этот файл.
    fn write(
        &mut self,
        name: &str,
        size: u64,
        data: &mut dyn Read,
        wrote: &mut dyn FnMut(u64) -> Result<()>,
    ) -> Result<()>;
}

/// Копирует `from` кусками по `chunk` байт в `put`; после каждого куска — `wrote(всего)`.
pub fn pump(
    from: &mut dyn Read,
    chunk: usize,
    put: &mut dyn FnMut(&[u8]) -> Result<()>,
    wrote: &mut dyn FnMut(u64) -> Result<()>,
) -> Result<u64> {
    let mut buf = vec![0u8; chunk];
    let mut total = 0u64;
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return Ok(total),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        put(&buf[..n])?;
        total += n as u64;
        wrote(total)?;
    }
}

/// Файл книги к отправке.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub source: PathBuf,
    /// Имя на устройстве.
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Default)]
pub struct Plan {
    pub books: Vec<Planned>,
    /// Книги без формата, который читает устройство.
    pub no_format: usize,
    /// Файла книги нет в папке библиотеки.
    pub missing: usize,
}

/// «Стихи - Пушкин.epub» → «Стихи - Пушкин (12).epub» (у FB2.ZIP — перед «.fb2.zip»).
fn numbered(name: &str, extension: &str, id: i64) -> String {
    let suffix = format!(".{extension}");
    let split = name
        .len()
        .checked_sub(suffix.len())
        .filter(|&i| name.is_char_boundary(i) && name[i..].eq_ignore_ascii_case(&suffix));
    match split {
        Some(i) => format!("{} ({id}){}", &name[..i], &name[i..]),
        None => format!("{name} ({id})"),
    }
}

/// Что отправлять: у каждой книги — первый из `formats`, что у неё есть; имя файла — как
/// в библиотеке, а если оно уже занято другой книгой из этих — с номером книги.
pub fn plan(conn: &Connection, lib: &Library, ids: &[i64], formats: &[Format]) -> Result<Plan> {
    let mut stmt = conn.prepare_cached(
        "SELECT b.path, f.format, f.file_name FROM books b
         JOIN formats f ON f.book_id = b.id WHERE b.id = ?1",
    )?;
    let mut plan = Plan::default();
    let mut names = HashSet::new();
    for &id in ids {
        let files: Vec<(String, String, String)> = stmt
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let best = formats.iter().find_map(|&format| {
            files
                .iter()
                .find(|(_, code, _)| Format::from_code(code) == Some(format))
                .map(|(path, _, file)| (format, path, file))
        });
        let Some((format, path, file)) = best else {
            plan.no_format += 1;
            continue;
        };
        let source = lib.book_dir(path).join(file);
        let Ok(meta) = fs::metadata(&source) else {
            plan.missing += 1;
            continue;
        };
        let mut name = file.clone();
        if !names.insert(name.to_lowercase()) {
            name = numbered(&name, format.extension(), id);
            names.insert(name.to_lowercase());
        }
        plan.books.push(Planned {
            source,
            name,
            size: meta.len(),
        });
    }
    Ok(plan)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Transferred {
    pub sent: usize,
    pub already: usize,
    pub failed: usize,
    pub bytes: u64,
}

/// Пишет книги в `target`: те же файлы того же размера пропускает, прежде чем писать —
/// проверяет место. `tick(байт записано, байт всего)`; ошибка (отмена) останавливает отправку.
pub fn transfer(target: &mut dyn Target, books: &[Planned], tick: Tick<'_>) -> Result<Transferred> {
    let existing = target.existing()?;
    let mut result = Transferred::default();
    let mut todo = Vec::new();
    let mut replaced = 0u64;
    for book in books {
        match existing.get(&book.name.to_lowercase()) {
            Some(&size) if size == book.size => result.already += 1,
            Some(&size) => {
                replaced += size;
                todo.push(book);
            }
            None => todo.push(book),
        }
    }
    let total: u64 = todo.iter().map(|b| b.size).sum();
    if let Some(free) = target.free_space()
        && total > free + replaced
    {
        return Err(Error::DeviceFull(total - free - replaced));
    }
    tick(0, total)?;
    let mut done = 0u64;
    for book in todo {
        let start = done;
        done += book.size;
        let Ok(mut file) = File::open(&book.source) else {
            result.failed += 1;
            continue;
        };
        let written = target.write(&book.name, book.size, &mut file, &mut |n| {
            tick((start + n).min(done), total)
        });
        match written {
            Ok(()) => {
                result.sent += 1;
                result.bytes += book.size;
            }
            Err(e @ (Error::Cancelled | Error::DeviceGone | Error::DeviceFull(_))) => {
                return Err(e);
            }
            Err(_) => result.failed += 1,
        }
        tick(done, total)?;
    }
    Ok(result)
}

/// Итог отправки для интерфейса.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    /// Название устройства.
    pub device: String,
    /// Отправлено книг (новых и заменённых).
    pub sent: usize,
    /// Уже были на устройстве.
    pub already: usize,
    /// Нет формата, который читает устройство.
    pub no_format: usize,
    /// Не отправились (нет файла в библиотеке, устройство не приняло файл).
    pub failed: usize,
    pub bytes: u64,
}

/// Отправляет книги `ids` на устройство с id `device` в папку `folder` хранилища `storage`.
pub fn run(
    lib: &Library,
    ids: &[i64],
    device: &str,
    storage: &str,
    folder: &str,
    tick: Progress<'_>,
) -> Result<SendResult> {
    send_to(lib, ids, &super::locate(device)?, storage, folder, tick)
}

/// Отправляет книги `ids` на устройство `device`.
pub fn send_to(
    lib: &Library,
    ids: &[i64],
    device: &Device,
    storage: &str,
    folder: &str,
    tick: Progress<'_>,
) -> Result<SendResult> {
    let plan = plan(&lib.connect()?, lib, ids, &device.kind.formats())?;
    let done = if plan.books.is_empty() {
        Transferred::default()
    } else {
        match &device.location {
            Location::Dir(root) => transfer(
                &mut drive::DirTarget::open(root, folder)?,
                &plan.books,
                tick,
            )?,
            #[cfg(windows)]
            Location::Mtp(pnp) => super::mtp::send(pnp, storage, folder, |target| {
                transfer(target, &plan.books, tick)
            })?,
            #[cfg(not(windows))]
            Location::Mtp(_) => {
                let _ = storage;
                return Err(Error::DeviceGone);
            }
        }
    };
    Ok(SendResult {
        device: device.label(),
        sent: done.sent,
        already: done.already,
        no_format: plan.no_format,
        failed: done.failed + plan.missing,
        bytes: done.bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_names() {
        assert_eq!(
            numbered("Стихи - Пушкин.epub", "epub", 12),
            "Стихи - Пушкин (12).epub"
        );
        assert_eq!(
            numbered("Сказки.FB2.ZIP", "fb2.zip", 3),
            "Сказки (3).FB2.ZIP"
        );
        assert_eq!(numbered("без расширения", "pdf", 5), "без расширения (5)");
    }

    /// Устройство в памяти: файлы, место, отказ на одном имени.
    #[derive(Default)]
    struct Memory {
        files: HashMap<String, Vec<u8>>,
        free: Option<u64>,
        refuse: Option<String>,
    }

    impl Target for Memory {
        fn existing(&mut self) -> Result<Existing> {
            Ok(self
                .files
                .iter()
                .map(|(k, v)| (k.to_lowercase(), v.len() as u64))
                .collect())
        }
        fn free_space(&mut self) -> Option<u64> {
            self.free
        }
        fn write(
            &mut self,
            name: &str,
            _size: u64,
            data: &mut dyn Read,
            wrote: &mut dyn FnMut(u64) -> Result<()>,
        ) -> Result<()> {
            if self.refuse.as_deref() == Some(name) {
                return Err(Error::Device("refused".into()));
            }
            let mut bytes = Vec::new();
            pump(
                data,
                3,
                &mut |b| {
                    bytes.extend_from_slice(b);
                    Ok(())
                },
                wrote,
            )?;
            self.files.insert(name.to_string(), bytes);
            Ok(())
        }
    }

    #[test]
    fn skips_same_files_checks_space_and_cancels() {
        let dir = tempfile::tempdir().unwrap();
        let book = |name: &str, text: &str| {
            let source = dir.path().join(name);
            fs::write(&source, text).unwrap();
            Planned {
                source,
                name: name.to_string(),
                size: text.len() as u64,
            }
        };
        let books = vec![
            book("a.epub", "aaaa"),
            book("b.epub", "bbbbbbb"),
            book("c.pdf", "c"),
        ];
        let mut device = Memory::default();
        device.files.insert("A.EPUB".into(), b"aaaa".to_vec());
        device.files.insert("b.epub".into(), b"old".to_vec());
        let mut ticks = Vec::new();
        let r = transfer(&mut device, &books, &mut |done, total| {
            ticks.push((done, total));
            Ok(())
        })
        .unwrap();
        assert_eq!(
            r,
            Transferred {
                sent: 2,
                already: 1,
                failed: 0,
                bytes: 8
            }
        );
        assert_eq!(device.files["b.epub"], b"bbbbbbb");
        assert_eq!(ticks.first(), Some(&(0, 8)));
        assert_eq!(ticks.last(), Some(&(8, 8)));
        assert!(ticks.windows(2).all(|w| w[0].0 <= w[1].0));

        // Места не хватает: ничего не пишется (заменяемый файл место освобождает).
        let mut small = Memory {
            free: Some(7),
            ..Memory::default()
        };
        let err = transfer(&mut small, &books, &mut |_, _| Ok(())).unwrap_err();
        assert!(matches!(err, Error::DeviceFull(5)), "{err:?}");
        assert!(small.files.is_empty());
        small.files.insert("b.epub".into(), b"old".to_vec());
        small.free = Some(9);
        assert_eq!(
            transfer(&mut small, &books, &mut |_, _| Ok(()))
                .unwrap()
                .sent,
            3
        );

        // Один файл устройство не приняло, другого нет в библиотеке — остальные отправлены.
        let mut picky = Memory {
            refuse: Some("b.epub".into()),
            ..Memory::default()
        };
        let mut gone = books.clone();
        gone[2].source = dir.path().join("нет.pdf");
        let r = transfer(&mut picky, &gone, &mut |_, _| Ok(())).unwrap();
        assert_eq!((r.sent, r.failed), (1, 2));

        // Отмена посреди файла: файла нет.
        let mut cancelled = Memory::default();
        let err = transfer(&mut cancelled, &books, &mut |done, _| {
            if done > 5 {
                Err(Error::Cancelled)
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert!(matches!(err, Error::Cancelled));
        assert!(!cancelled.files.contains_key("b.epub"));
    }
}

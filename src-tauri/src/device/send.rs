//! Отправка книг на устройство: лучший формат для устройства, имена файлов, проверка места,
//! запись. Файлы ложатся в одну папку под теми же именами, что в библиотеке (по имени файла
//! синхронизация позиций MoonReader узнаёт книгу); тот же файл того же размера не пишется снова.
//! В копии EPUB и FB2 вписываются метаданные и обложка библиотеки (formats::embed); такая копия
//! та же, если на устройстве файл того размера, что записали в прошлый раз, а отпечаток
//! метаданных, файла книги и обложки не изменился (таблица device_files).

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use rusqlite::{Connection, params};
use serde::Serialize;

use super::{Device, Location, drive};
use crate::error::{Error, Result};
use crate::formats::Format;
use crate::formats::embed::{self, CoverImage, Metadata};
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

/// Сколько готовых копий с метаданными держать в памяти до записи; остальные собираются заново.
const KEEP_BYTES: u64 = 128 << 20;

/// Версия копий с метаданными: увеличить, когда formats::embed начинает писать книги иначе, —
/// иначе на устройствах останутся прежние копии, пока не изменятся метаданные книг.
const EMBED_VERSION: u32 = 1;

/// Файл книги к отправке.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub source: PathBuf,
    /// Имя на устройстве.
    pub name: String,
    /// Размер файла в библиотеке.
    pub size: u64,
    /// Копия с метаданными библиотеки (None — файл уходит как есть).
    pub embed: Option<Embed>,
}

/// Копия книги с метаданными библиотеки (EPUB, FB2, FB2.ZIP).
#[derive(Debug, Clone, PartialEq)]
pub struct Embed {
    pub format: Format,
    pub meta: Metadata,
    /// Обложка в папке книги.
    pub cover: Option<PathBuf>,
    /// Отпечаток копии: метаданные, файл книги и обложка (размер и время изменения).
    pub stamp: u64,
}

impl Embed {
    /// Копия файла книги `source` с метаданными.
    pub fn produce(&self, source: &Path) -> Result<Vec<u8>> {
        let cover = self
            .cover
            .as_ref()
            .and_then(|path| fs::read(path).ok())
            .and_then(CoverImage::new);
        let cover = cover.as_ref();
        match self.format {
            Format::Epub => embed::epub(source, &self.meta, cover),
            Format::Fb2 => embed::fb2(&fs::read(source)?, &self.meta, cover),
            Format::Fbz => embed::fbz(source, &self.meta, cover),
            _ => Err(Error::UnsupportedFormat),
        }
    }
}

/// Метаданные книги для копии и её отпечаток.
fn embed_for(
    conn: &Connection,
    lib: &Library,
    id: i64,
    format: Format,
    file: &fs::Metadata,
) -> Result<Embed> {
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
        })?;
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
    let cover = cover.map(|name| lib.book_dir(&path).join(name));
    let cover_file = cover.as_ref().and_then(|c| fs::metadata(c).ok());
    let stamp = stamp(format, &meta, file, cover_file.as_ref());
    Ok(Embed {
        format,
        meta,
        cover,
        stamp,
    })
}

/// Отпечаток копии с метаданными: версия копий, формат, метаданные, размер и время изменения
/// файла книги и обложки. FNV-1a: отпечаток хранится в базе, он не должен зависеть от версии Rust.
fn stamp(
    format: Format,
    meta: &Metadata,
    file: &fs::Metadata,
    cover: Option<&fs::Metadata>,
) -> u64 {
    let version = |m: &fs::Metadata| {
        let modified = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        (m.len(), modified)
    };
    let key = format!(
        "{EMBED_VERSION}|{}|{:?}|{:?}|{meta:?}",
        format.code(),
        version(file),
        cover.map(version)
    );
    key.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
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
/// в библиотеке, а если оно уже занято другой книгой из этих — с номером книги. `embed` —
/// вписывать в копии EPUB и FB2 метаданные библиотеки.
pub fn plan(
    conn: &Connection,
    lib: &Library,
    ids: &[i64],
    formats: &[Format],
    embed: bool,
) -> Result<Plan> {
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
        let Ok(info) = fs::metadata(&source) else {
            plan.missing += 1;
            continue;
        };
        let mut name = file.clone();
        if !names.insert(name.to_lowercase()) {
            name = numbered(&name, format.extension(), id);
            names.insert(name.to_lowercase());
        }
        let embed = if embed && matches!(format, Format::Epub | Format::Fb2 | Format::Fbz) {
            Some(embed_for(conn, lib, id, format, &info)?)
        } else {
            None
        };
        plan.books.push(Planned {
            source,
            name,
            size: info.len(),
            embed,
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

/// Копии с метаданными, записанные раньше в папку: имя в нижнем регистре → размер и отпечаток.
pub type Sent = HashMap<String, (u64, u64)>;

/// Записанная копия с метаданными: имя в нижнем регистре, размер и отпечаток.
pub type Record = (String, u64, u64);

/// Что писать: файл библиотеки, готовую копию или копию, которую надо собрать снова.
enum Data {
    File,
    Bytes(Vec<u8>),
    Again,
}

struct Todo<'a> {
    book: &'a Planned,
    size: u64,
    data: Data,
    /// Отпечаток копии с метаданными (None — файл библиотеки).
    stamp: Option<u64>,
}

/// Пишет книги в `target`: те же файлы пропускает, прежде чем писать — проверяет место.
/// `sent` — копии с метаданными, записанные сюда раньше; записанные теперь добавляются
/// в `written` (и при ошибке посреди отправки). `tick(байт записано, байт всего)`; ошибка
/// (отмена) останавливает отправку.
pub fn transfer(
    target: &mut dyn Target,
    books: &[Planned],
    sent: &Sent,
    written: &mut Vec<Record>,
    tick: Tick<'_>,
) -> Result<Transferred> {
    let existing = target.existing()?;
    let mut result = Transferred::default();
    let mut todo = Vec::new();
    let mut replaced = 0u64;
    let mut kept = 0u64;
    for book in books {
        let key = book.name.to_lowercase();
        let on_device = existing.get(&key).copied();
        let mut item = Todo {
            book,
            size: book.size,
            data: Data::File,
            stamp: None,
        };
        if let Some(embed) = &book.embed {
            if let Some(size) = on_device
                && sent.get(&key) == Some(&(size, embed.stamp))
            {
                result.already += 1;
                continue;
            }
            // Копию не удалось собрать (книгу не разобрать) — уходит файл как есть.
            if let Ok(bytes) = embed.produce(&book.source) {
                item.size = bytes.len() as u64;
                item.stamp = Some(embed.stamp);
                item.data = if kept + item.size <= KEEP_BYTES {
                    kept += item.size;
                    Data::Bytes(bytes)
                } else {
                    Data::Again
                };
            }
            // Копии собираются до записи: между ними — проверка отмены.
            tick(0, 0)?;
        }
        match on_device {
            Some(size) if size == item.size && item.stamp.is_none() => result.already += 1,
            Some(size) => {
                replaced += size;
                todo.push(item);
            }
            None => todo.push(item),
        }
    }
    let total: u64 = todo.iter().map(|t| t.size).sum();
    if let Some(free) = target.free_space()
        && total > free + replaced
    {
        return Err(Error::DeviceFull(total - free - replaced));
    }
    tick(0, total)?;
    let mut done = 0u64;
    for item in todo {
        let start = done;
        done += item.size;
        let book = item.book;
        let mut data: Box<dyn Read> = match item.data {
            Data::Bytes(bytes) => Box::new(Cursor::new(bytes)),
            Data::Again => match book.embed.as_ref().map(|e| e.produce(&book.source)) {
                Some(Ok(bytes)) if bytes.len() as u64 == item.size => Box::new(Cursor::new(bytes)),
                _ => {
                    result.failed += 1;
                    continue;
                }
            },
            Data::File => match File::open(&book.source) {
                Ok(file) => Box::new(file),
                Err(_) => {
                    result.failed += 1;
                    continue;
                }
            },
        };
        let outcome = target.write(&book.name, item.size, &mut *data, &mut |n| {
            tick((start + n).min(done), total)
        });
        match outcome {
            Ok(()) => {
                result.sent += 1;
                result.bytes += item.size;
                if let Some(stamp) = item.stamp {
                    written.push((book.name.to_lowercase(), item.size, stamp));
                }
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

/// Папка на устройстве в учёте копий: id устройства, хранилище, папка в нижнем регистре.
struct Place<'a> {
    device: &'a str,
    storage: &'a str,
    folder: String,
}

fn load_sent(conn: &Connection, place: &Place<'_>) -> Result<Sent> {
    let mut stmt = conn.prepare_cached(
        "SELECT name, size, stamp FROM device_files
         WHERE device = ?1 AND storage = ?2 AND folder = ?3",
    )?;
    let rows = stmt.query_map(params![place.device, place.storage, place.folder], |r| {
        Ok((
            r.get::<_, String>(0)?,
            (r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64),
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn save_sent(conn: &Connection, place: &Place<'_>, written: &[Record]) -> Result<()> {
    // Учёт копий — не главное: занятая база не держит отправку дольше пары секунд.
    conn.busy_timeout(Duration::from_secs(2))?;
    let tx = conn.unchecked_transaction()?;
    {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO device_files (device, storage, folder, name, size, stamp)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (device, storage, folder, name)
             DO UPDATE SET size = excluded.size, stamp = excluded.stamp",
        )?;
        for (name, size, stamp) in written {
            stmt.execute(params![
                place.device,
                place.storage,
                place.folder,
                name,
                *size as i64,
                *stamp as i64
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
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

/// Отправляет книги `ids` на устройство с id `device` в папку `folder` хранилища `storage`;
/// `embed` — вписывать в копии EPUB и FB2 метаданные и обложку библиотеки.
pub fn run(
    lib: &Library,
    ids: &[i64],
    device: &str,
    storage: &str,
    folder: &str,
    embed: bool,
    tick: Progress<'_>,
) -> Result<SendResult> {
    send_to(
        lib,
        ids,
        &super::locate(device)?,
        storage,
        folder,
        embed,
        tick,
    )
}

/// Отправляет книги `ids` на устройство `device`.
pub fn send_to(
    lib: &Library,
    ids: &[i64],
    device: &Device,
    storage: &str,
    folder: &str,
    embed: bool,
    tick: Progress<'_>,
) -> Result<SendResult> {
    let conn = lib.connect()?;
    let plan = plan(&conn, lib, ids, &device.kind.formats(), embed)?;
    let place = Place {
        device: &device.id,
        storage,
        folder: folder.to_lowercase(),
    };
    let sent = if embed {
        load_sent(&conn, &place)?
    } else {
        Sent::new()
    };
    let mut written = Vec::new();
    let done = if plan.books.is_empty() {
        Ok(Transferred::default())
    } else {
        match &device.location {
            Location::Dir(root) => drive::DirTarget::open(root, folder).and_then(|mut target| {
                transfer(&mut target, &plan.books, &sent, &mut written, tick)
            }),
            #[cfg(windows)]
            Location::Mtp(pnp) => super::mtp::send(pnp, storage, folder, |target| {
                transfer(target, &plan.books, &sent, &mut written, tick)
            }),
            #[cfg(not(windows))]
            Location::Mtp(_) => Err(Error::DeviceGone),
        }
    };
    // Записанные копии запоминаются и после отмены. Не запомнились (база занята) —
    // в следующий раз они просто запишутся снова.
    if !written.is_empty() {
        let _ = save_sent(&conn, &place, &written);
    }
    let done = done?;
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
                embed: None,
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
        let r = transfer(
            &mut device,
            &books,
            &Sent::new(),
            &mut Vec::new(),
            &mut |done, total| {
                ticks.push((done, total));
                Ok(())
            },
        )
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
        let err = transfer(
            &mut small,
            &books,
            &Sent::new(),
            &mut Vec::new(),
            &mut |_, _| Ok(()),
        )
        .unwrap_err();
        assert!(matches!(err, Error::DeviceFull(5)), "{err:?}");
        assert!(small.files.is_empty());
        small.files.insert("b.epub".into(), b"old".to_vec());
        small.free = Some(9);
        assert_eq!(
            transfer(
                &mut small,
                &books,
                &Sent::new(),
                &mut Vec::new(),
                &mut |_, _| Ok(())
            )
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
        let r = transfer(
            &mut picky,
            &gone,
            &Sent::new(),
            &mut Vec::new(),
            &mut |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!((r.sent, r.failed), (1, 2));

        // Отмена посреди файла: файла нет.
        let mut cancelled = Memory::default();
        let err = transfer(
            &mut cancelled,
            &books,
            &Sent::new(),
            &mut Vec::new(),
            &mut |done, _| {
                if done > 5 {
                    Err(Error::Cancelled)
                } else {
                    Ok(())
                }
            },
        )
        .unwrap_err();
        assert!(matches!(err, Error::Cancelled));
        assert!(!cancelled.files.contains_key("b.epub"));
    }
}

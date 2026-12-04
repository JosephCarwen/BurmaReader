//! Импорт книг в фоне.
//!
//! Разбор файлов и миниатюры считаются параллельно (rayon, потоки с пониженным приоритетом,
//! чтобы интерфейс не тормозил). Запись в базу и копирование файлов делает один поток
//! пачками в транзакциях.

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use rayon::prelude::*;
use rusqlite::TransactionBehavior;
use serde::Serialize;

use crate::covers::{self, PreparedCover};
use crate::error::{Error, Result};
use crate::formats::{self, BookMeta, Format};
use crate::library::write::{self, NewBook, Outcome};
use crate::library::{self, Library};

const BATCH_SIZE: usize = 100;
const BATCH_TIME: Duration = Duration::from_millis(250);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const CHANGED_INTERVAL: Duration = Duration::from_millis(500);
const MAX_ERRORS: usize = 500;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// Ещё ищем файлы в папках.
    pub scanning: bool,
    pub total: usize,
    pub processed: usize,
    pub added: usize,
    pub merged: usize,
    pub duplicates: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportError {
    pub path: String,
    pub code: &'static str,
    pub detail: String,
}

impl ImportError {
    fn new(path: &Path, error: &Error) -> Self {
        Self {
            path: path.display().to_string(),
            code: error.code(),
            detail: error.to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub progress: Progress,
    pub errors: Vec<ImportError>,
    pub cancelled: bool,
    pub elapsed_ms: u64,
}

/// Куда импорт сообщает о ходе работы.
pub trait Observer {
    fn progress(&mut self, progress: &Progress);
    /// В базе появились новые книги (вызывается не чаще раза в CHANGED_INTERVAL).
    fn library_changed(&mut self);
}

struct Prepared {
    path: PathBuf,
    format: Format,
    size: u64,
    meta: BookMeta,
    cover: Option<PreparedCover>,
}

/// Импортирует файлы и папки (рекурсивно). Блокирует поток до конца импорта.
pub fn run(
    lib: &Library,
    inputs: &[PathBuf],
    cancel: &AtomicBool,
    observer: &mut dyn Observer,
) -> Summary {
    let started = Instant::now();
    let mut progress = Progress {
        scanning: true,
        ..Progress::default()
    };
    observer.progress(&progress);

    let mut errors = Vec::new();
    let files = collect_files(inputs, lib.root(), &mut errors, cancel);
    progress.scanning = false;
    progress.total = files.len() + errors.len();
    progress.processed = errors.len();
    progress.failed = errors.len();
    observer.progress(&progress);

    let (sender, receiver) =
        crossbeam_channel::bounded::<std::result::Result<Prepared, ImportError>>(64);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let pool = match worker_pool("import") {
                Ok(pool) => pool,
                Err(_) => return,
            };
            pool.install(|| {
                files
                    .par_iter()
                    .for_each_with(sender, |sender, (path, format)| {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let item = prepare(path, *format).map_err(|e| ImportError::new(path, &e));
                        let _ = sender.send(item);
                    });
            });
        });

        if let Err(e) = write_loop(lib, &receiver, cancel, &mut progress, &mut errors, observer) {
            cancel.store(true, Ordering::Relaxed);
            errors.push(ImportError::new(lib.root(), &e));
        }
        // Дочитываем канал, чтобы рабочие потоки не повисли на send().
        for _ in receiver.iter() {}
    });

    errors.truncate(MAX_ERRORS);
    observer.progress(&progress);
    Summary {
        progress,
        errors,
        cancelled: cancel.load(Ordering::Relaxed),
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    }
}

fn write_loop(
    lib: &Library,
    receiver: &Receiver<std::result::Result<Prepared, ImportError>>,
    cancel: &AtomicBool,
    progress: &mut Progress,
    errors: &mut Vec<ImportError>,
    observer: &mut dyn Observer,
) -> Result<()> {
    let mut conn = lib.connect()?;
    let mut last_progress = Instant::now();
    let mut last_changed = Instant::now();
    let mut unreported = false;

    while let Ok(first) = receiver.recv() {
        let mut tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deadline = Instant::now() + BATCH_TIME;
        let now = library::now();
        let mut next = Some(first);
        let mut in_batch = 0;
        while let Some(item) = next.take() {
            match item {
                Err(e) => {
                    progress.failed += 1;
                    errors.push(e);
                }
                Ok(book) => {
                    let savepoint = tx.savepoint()?;
                    let new_book = NewBook {
                        meta: &book.meta,
                        format: book.format,
                        source: &book.path,
                        size: book.size,
                        cover: book.cover.as_ref(),
                    };
                    match write::add_book(&savepoint, lib, &new_book, now) {
                        Ok(outcome) => {
                            savepoint.commit()?;
                            match outcome {
                                Outcome::Added(_) => progress.added += 1,
                                Outcome::Merged(_) => progress.merged += 1,
                                Outcome::Duplicate(_) => progress.duplicates += 1,
                            }
                        }
                        Err(e) => {
                            drop(savepoint);
                            progress.failed += 1;
                            errors.push(ImportError::new(&book.path, &e));
                        }
                    }
                }
            }
            progress.processed += 1;
            in_batch += 1;
            if last_progress.elapsed() >= PROGRESS_INTERVAL {
                observer.progress(progress);
                last_progress = Instant::now();
            }
            if in_batch >= BATCH_SIZE || cancel.load(Ordering::Relaxed) {
                break;
            }
            // Пачка заканчивается по времени или когда разбор всех файлов завершён.
            next = receiver.recv_deadline(deadline).ok();
        }
        tx.commit()?;
        unreported = true;
        if last_changed.elapsed() >= CHANGED_INTERVAL {
            observer.library_changed();
            last_changed = Instant::now();
            unreported = false;
        }
        if cancel.load(Ordering::Relaxed) {
            break;
        }
    }
    if unreported {
        observer.library_changed();
    }
    Ok(())
}

fn prepare(path: &Path, format: Format) -> Result<Prepared> {
    let size = fs::metadata(path)?.len();
    let parsed = catch_unwind(AssertUnwindSafe(|| formats::parse(path, format)))
        .map_err(|_| Error::InvalidBook("parser crashed".into()))??;
    // Битая обложка — не повод отказываться от книги.
    let cover = parsed.cover.and_then(|bytes| {
        catch_unwind(AssertUnwindSafe(|| covers::prepare(bytes)))
            .ok()?
            .ok()
    });
    Ok(Prepared {
        path: path.to_path_buf(),
        format,
        size,
        meta: parsed.meta,
        cover,
    })
}

/// Файлы поддерживаемых форматов. Явно указанные файлы других форматов попадают в ошибки,
/// в папках они молча пропускаются. Содержимое самой библиотеки не импортируется.
fn collect_files(
    inputs: &[PathBuf],
    library_root: &Path,
    errors: &mut Vec<ImportError>,
    cancel: &AtomicBool,
) -> Vec<(PathBuf, Format)> {
    let library_root = fs::canonicalize(library_root).ok();
    let inside_library = |p: &Path| {
        library_root
            .as_ref()
            .is_some_and(|root| fs::canonicalize(p).is_ok_and(|c| c.starts_with(root)))
    };
    let mut files = Vec::new();
    let mut stack: Vec<PathBuf> = Vec::new();
    for input in inputs {
        if input.is_dir() {
            stack.push(input.clone());
        } else if let Some(format) = Format::detect(input) {
            if !inside_library(input) {
                files.push((input.clone(), format));
            }
        } else {
            errors.push(ImportError::new(input, &Error::UnsupportedFormat));
        }
    }
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if inside_library(&dir) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            match entry.file_type() {
                Ok(t) if t.is_dir() => stack.push(path),
                Ok(_) => {
                    if let Some(format) = Format::detect(&path) {
                        files.push((path, format));
                    }
                }
                Err(_) => {}
            }
        }
    }
    files
}

/// Пул для разбора и преобразования книг: все ядра, кроме одного, с пониженным приоритетом
/// потоков; потоки называются `<name>-<номер>`.
pub(crate) fn worker_pool(
    name: &'static str,
) -> std::result::Result<rayon::ThreadPool, rayon::ThreadPoolBuildError> {
    let threads =
        std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1).max(1));
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(move |i| format!("{name}-{i}"))
        .start_handler(|_| lower_thread_priority())
        .build()
}

#[cfg(windows)]
pub(crate) fn lower_thread_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };
    // SAFETY: псевдодескриптор текущего потока всегда действителен.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[cfg(not(windows))]
pub(crate) fn lower_thread_priority() {}

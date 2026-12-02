//! Слежение за папками (настройки и учёт взятых файлов — library::watch).
//!
//! Уведомления файловой системы (notify: ReadDirectoryChangesW) будят поток слежения; он ждёт,
//! пока в папке станет тихо, находит новые файлы книг и добавляет их обычным импортом: прогресс
//! и итог приходят в окно теми же событиями, что у импорта кнопкой. Книги, появившиеся, пока
//! программа была закрыта, находит просмотр папок через несколько секунд после запуска (не мешая
//! открытию окна). Без папок слежения поток только ждёт сообщений.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use tauri::{AppHandle, Manager, State};

use crate::error::{Error, Result};
use crate::formats::Format;
use crate::import::Summary;
use crate::library::watch::{self, FileStamp, WatchSettings};
use crate::library::{Library, now};
use crate::state::AppState;

/// Первый просмотр папок — через столько после запуска.
const STARTUP_DELAY: Duration = Duration::from_secs(5);
/// Папка просматривается, когда в ней столько времени тихо.
const QUIET: Duration = Duration::from_millis(1500);
/// Файл берётся, если за это время не изменился и его никто не держит открытым.
const SETTLE: Duration = Duration::from_secs(1);
/// Идёт другой импорт или файлы ещё пишутся — посмотреть снова через столько.
const RETRY: Duration = Duration::from_secs(5);
/// Так часто проверяются папки, которые не удалось начать отслеживать (диск отключён).
const MISSING_CHECK: Duration = Duration::from_secs(300);
/// Ждать сообщений, когда просматривать нечего.
const IDLE: Duration = Duration::from_secs(3600);

enum Message {
    /// Папки слежения или библиотека сменились.
    Reload,
    /// В отслеживаемой папке что-то изменилось.
    Changed(PathBuf),
}

/// Связь команд с потоком слежения.
#[derive(Default)]
pub struct Service {
    sender: Mutex<Option<Sender<Message>>>,
}

impl Service {
    /// Перечитать папки (их изменили или открыли другую библиотеку).
    pub fn reload(&self) {
        if let Some(sender) = &*self.sender.lock().unwrap_or_else(PoisonError::into_inner) {
            let _ = sender.send(Message::Reload);
        }
    }
}

pub fn spawn(app: AppHandle) -> std::io::Result<()> {
    let (sender, receiver) = crossbeam_channel::unbounded();
    *app.state::<AppState>()
        .watch
        .sender
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(sender.clone());
    std::thread::Builder::new()
        .name("watch".into())
        .spawn(move || run(&app, &receiver, &sender))?;
    Ok(())
}

/// Отслеживаемые папки открытой библиотеки.
struct Watching {
    lib: Arc<Library>,
    settings: WatchSettings,
    /// Подписка на уведомления (пока жива).
    _watcher: Option<RecommendedWatcher>,
    /// Папки, которые не удалось начать отслеживать.
    missing: Vec<PathBuf>,
}

fn run(app: &AppHandle, receiver: &Receiver<Message>, sender: &Sender<Message>) {
    crate::import::lower_thread_priority();
    std::thread::sleep(STARTUP_DELAY);
    let state = app.state::<AppState>();
    let mut watching: Option<Watching> = None;
    // Когда просмотреть папку.
    let mut due: HashMap<PathBuf, Instant> = HashMap::new();
    let mut reload = true;
    let mut missing_check = Instant::now() + MISSING_CHECK;
    loop {
        if reload {
            reload = false;
            due.clear();
            watching = setup(&state, sender);
            let now = Instant::now();
            if let Some(w) = &watching {
                for folder in &w.settings.folders {
                    due.insert(folder.clone(), now);
                }
            }
            missing_check = now + MISSING_CHECK;
        }
        let has_missing = watching.as_ref().is_some_and(|w| !w.missing.is_empty());
        let mut wake = due.values().min().copied();
        if has_missing {
            wake = Some(wake.map_or(missing_check, |t| t.min(missing_check)));
        }
        let timeout = wake.map_or(IDLE, |t| t.saturating_duration_since(Instant::now()));
        match receiver.recv_timeout(timeout) {
            Ok(Message::Reload) => {
                reload = true;
                continue;
            }
            Ok(Message::Changed(folder)) => {
                due.insert(folder, Instant::now() + QUIET);
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let Some(w) = &watching else {
            continue;
        };
        let now = Instant::now();
        if has_missing && now >= missing_check {
            if w.missing.iter().any(|f| f.is_dir()) {
                reload = true;
                continue;
            }
            missing_check = now + MISSING_CHECK;
        }
        let ready: Vec<PathBuf> = due
            .iter()
            .filter(|(_, t)| **t <= now)
            .map(|(f, _)| f.clone())
            .collect();
        for folder in ready {
            due.remove(&folder);
            if let Some(again) = process(app, &state, w, &folder) {
                due.insert(folder, Instant::now() + again);
            }
        }
    }
}

/// Подписка на уведомления о папках открытой библиотеки.
fn setup(state: &AppState, sender: &Sender<Message>) -> Option<Watching> {
    let lib = state.library().ok()?;
    let settings = lib.connect().and_then(|c| watch::settings(&c)).ok()?;
    if settings.folders.is_empty() {
        return Some(Watching {
            lib,
            settings,
            _watcher: None,
            missing: Vec::new(),
        });
    }
    let folders = settings.folders.clone();
    let library_root = lib.root().to_path_buf();
    let tx = sender.clone();
    let handler = move |event: notify::Result<notify::Event>| {
        let paths = match &event {
            Ok(e) if matches!(e.kind, EventKind::Access(_)) => return,
            Ok(e) => e.paths.clone(),
            Err(e) => e.paths.clone(),
        };
        // Без пути (переполнение буфера уведомлений) — просмотреть все папки.
        if paths.is_empty() {
            for folder in &folders {
                let _ = tx.send(Message::Changed(folder.clone()));
            }
            return;
        }
        for path in paths {
            // Книги в самой библиотеке (если она внутри папки) и посторонние файлы — не повод.
            if path.starts_with(&library_root)
                || !(Format::detect(&path).is_some() || path.is_dir())
            {
                continue;
            }
            if let Some(folder) = folders.iter().find(|f| path.starts_with(f)) {
                let _ = tx.send(Message::Changed(folder.clone()));
            }
        }
    };
    let mut watcher = notify::recommended_watcher(handler).ok();
    let mut missing = Vec::new();
    for folder in &settings.folders {
        let watched = watcher
            .as_mut()
            .is_some_and(|w| w.watch(folder, RecursiveMode::Recursive).is_ok());
        if !watched {
            missing.push(folder.clone());
        }
    }
    Some(Watching {
        lib,
        settings,
        _watcher: watcher,
        missing,
    })
}

/// Просматривает папку и добавляет новые книги; Some — посмотреть снова через это время.
fn process(app: &AppHandle, state: &AppState, w: &Watching, folder: &Path) -> Option<Duration> {
    // Библиотеку сменили, а сообщение об этом ещё не дошло.
    if !state
        .ready_library()
        .is_some_and(|lib| Arc::ptr_eq(&lib, &w.lib))
    {
        return None;
    }
    if !folder.is_dir() {
        return None;
    }
    let files = watch::scan(folder, w.lib.root());
    let unseen = {
        let conn = w.lib.connect().ok()?;
        watch::unseen(&conn, folder, &files).ok()?
    };
    if unseen.is_empty() {
        return None;
    }
    // Файлы, которые ещё копируются или скачиваются, подождут.
    std::thread::sleep(SETTLE);
    let (ready, writing): (Vec<FileStamp>, Vec<FileStamp>) = unseen.into_iter().partition(settled);
    if ready.is_empty() {
        return Some(RETRY);
    }
    let started =
        state
            .import
            .start_watched(app.clone(), w.lib.clone(), ready, w.settings.delete_added);
    (started.is_err() || !writing.is_empty()).then_some(RETRY)
}

/// Файл не изменился и в него никто не пишет: копирование или загрузка закончились.
fn settled(file: &FileStamp) -> bool {
    FileStamp::of(&file.path).as_ref() == Some(file) && not_in_use(&file.path)
}

#[cfg(windows)]
fn not_in_use(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    // Совместно только чтение: файл не откроется, пока он открыт кем-то на запись
    // (а открытый на чтение, например в просмотрщике, — не помеха).
    const FILE_SHARE_READ: u32 = 1;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .is_ok()
}

#[cfg(not(windows))]
fn not_in_use(_: &Path) -> bool {
    true
}

/// После импорта из папки: файлы запоминаются как взятые (и с ошибкой — до их изменения),
/// добавленные уносятся в Корзину, если так настроено. Остановленный импорт файлы тоже запоминает
/// (иначе он сразу начался бы снова), но в Корзину ничего не уносит.
pub fn finish(lib: &Library, files: &[FileStamp], summary: &Summary, delete_added: bool) {
    if let Ok(conn) = lib.connect() {
        let _ = watch::mark_seen(&conn, files, now());
    }
    if !delete_added || summary.cancelled {
        return;
    }
    let added = added_files(files, summary);
    if !added.is_empty() {
        let _ = trash::delete_all(&added);
    }
}

/// Файлы, которые импорт добавил (или нашёл уже в библиотеке): без ошибок и ещё на месте.
pub fn added_files<'a>(files: &'a [FileStamp], summary: &Summary) -> Vec<&'a PathBuf> {
    // Список ошибок ограничен: если он неполный, неизвестно, какие файлы не добавлены.
    if summary.errors.len() < summary.progress.failed {
        return Vec::new();
    }
    let failed: HashSet<&str> = summary.errors.iter().map(|e| e.path.as_str()).collect();
    files
        .iter()
        .map(|f| &f.path)
        .filter(|p| !failed.contains(p.display().to_string().as_str()) && p.exists())
        .collect()
}

/// Работа с диском и базой — в отдельном потоке, не в потоках async-команд.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| Error::Other(e.to_string()))?
}

/// Папки слежения открытой библиотеки.
#[tauri::command]
pub async fn watch_settings(state: State<'_, AppState>) -> Result<WatchSettings> {
    let lib = state.library()?;
    blocking(move || watch::settings(&lib.connect()?)).await
}

/// Проверяет папку для слежения и считает книги, которые в ней уже лежат (их предлагается
/// добавить сразу).
#[tauri::command]
pub async fn count_watch_files(state: State<'_, AppState>, folder: PathBuf) -> Result<usize> {
    let lib = state.library()?;
    blocking(move || {
        let conn = lib.connect()?;
        let settings = watch::settings(&conn)?;
        watch::check_folder(&folder, lib.root(), &settings.folders)?;
        let files = watch::scan(&folder, lib.root());
        Ok(watch::unseen(&conn, &folder, &files)?.len())
    })
    .await
}

/// Добавляет папку слежения; existing — добавить и книги, которые уже в ней лежат (иначе они
/// запоминаются как взятые, и добавляются только новые).
#[tauri::command]
pub async fn add_watch_folder(
    state: State<'_, AppState>,
    folder: PathBuf,
    existing: bool,
) -> Result<WatchSettings> {
    let lib = state.library()?;
    let settings = blocking(move || {
        let conn = lib.connect()?;
        let mut settings = watch::settings(&conn)?;
        watch::check_folder(&folder, lib.root(), &settings.folders)?;
        if !existing {
            watch::mark_seen(&conn, &watch::scan(&folder, lib.root()), now())?;
        }
        settings.folders.push(folder);
        watch::save_settings(&conn, &settings)?;
        Ok(settings)
    })
    .await?;
    state.watch.reload();
    Ok(settings)
}

#[tauri::command]
pub async fn remove_watch_folder(
    state: State<'_, AppState>,
    folder: PathBuf,
) -> Result<WatchSettings> {
    let lib = state.library()?;
    let settings = blocking(move || {
        let conn = lib.connect()?;
        let mut settings = watch::settings(&conn)?;
        settings.folders.retain(|f| f != &folder);
        watch::save_settings(&conn, &settings)?;
        watch::forget_folder(&conn, &folder)?;
        Ok(settings)
    })
    .await?;
    state.watch.reload();
    Ok(settings)
}

/// Уносить ли добавленные из папок файлы в Корзину.
#[tauri::command]
pub async fn set_watch_delete(state: State<'_, AppState>, enabled: bool) -> Result<WatchSettings> {
    let lib = state.library()?;
    let settings = blocking(move || {
        let conn = lib.connect()?;
        let mut settings = watch::settings(&conn)?;
        settings.delete_added = enabled;
        watch::save_settings(&conn, &settings)?;
        Ok(settings)
    })
    .await?;
    state.watch.reload();
    Ok(settings)
}

//! Словари в программе: соединение с индексом, открытые файлы словарей, проверка папки в фоне
//! и команды для окон.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::config::DictSettings;
use crate::error::{Error, Result};
use crate::state::AppState;

use super::{DictRow, Kind, Lookup, Prefs, Progress, Readers, Store};

/// Событие окнам: идёт индексация (прогресс) или словари изменились (null).
pub const EVENT_DICTIONARIES: &str = "dictionaries-changed";
/// Прогресс индексации — не чаще.
const PROGRESS_EVERY: Duration = Duration::from_millis(150);

pub struct Service {
    store: Store,
    conn: Mutex<Option<Connection>>,
    readers: Mutex<Readers>,
    sync: Mutex<SyncState>,
    cancel: AtomicBool,
    /// Папка уже проверялась в этом запуске программы.
    checked: AtomicBool,
}

#[derive(Default)]
struct SyncState {
    running: bool,
    again: bool,
    progress: Option<Progress>,
    error: Option<ErrorInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ErrorInfo {
    code: &'static str,
    detail: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionariesInfo {
    folder: Option<String>,
    dictionaries: Vec<DictionaryInfo>,
    progress: Option<Progress>,
    error: Option<ErrorInfo>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryInfo {
    path: String,
    name: String,
    kind: Kind,
    lang_from: Option<String>,
    lang_to: Option<String>,
    entries: u64,
    enabled: bool,
    error: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn prefs(settings: &DictSettings) -> Prefs {
    Prefs {
        disabled: settings.disabled.iter().cloned().collect(),
        order: settings.order.clone(),
    }
}

impl Service {
    pub fn new(cache_root: &Path) -> Self {
        Self {
            store: Store::new(cache_root),
            conn: Mutex::new(None),
            readers: Mutex::default(),
            sync: Mutex::default(),
            cancel: AtomicBool::new(false),
            checked: AtomicBool::new(false),
        }
    }

    fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut guard = lock(&self.conn);
        if guard.is_none() {
            *guard = Some(self.store.open()?);
        }
        f(guard.as_ref().expect("соединение открыто"))
    }

    /// Закрыто последнее окно читалки: файлы словарей больше не держим.
    pub fn release(&self) {
        lock(&self.readers).clear();
    }

    fn list(&self, settings: &DictSettings) -> Result<Vec<DictRow>> {
        if settings.folder.is_none() {
            return Ok(Vec::new());
        }
        self.with_conn(|conn| super::list(conn, &prefs(settings)))
    }

    fn info(&self, settings: &DictSettings) -> Result<DictionariesInfo> {
        let prefs = prefs(settings);
        let dictionaries = self
            .list(settings)?
            .into_iter()
            .map(|d| DictionaryInfo {
                enabled: !prefs.disabled.contains(&d.path),
                path: d.path,
                name: d.name,
                kind: d.kind,
                lang_from: d.lang_from,
                lang_to: d.lang_to,
                entries: d.entries,
                error: d.error,
            })
            .collect();
        let sync = lock(&self.sync);
        Ok(DictionariesInfo {
            folder: settings.folder.as_ref().map(|f| f.display().to_string()),
            dictionaries,
            progress: if sync.running {
                Some(sync.progress.clone().unwrap_or_default())
            } else {
                None
            },
            error: sync.error.clone(),
        })
    }

    fn lookup(&self, settings: &DictSettings, query: &str) -> Result<Lookup> {
        let mut result = if settings.folder.is_none() {
            Lookup {
                query: super::clean_query(query),
                ..Lookup::default()
            }
        } else {
            self.with_conn(|conn| {
                super::lookup(conn, &mut lock(&self.readers), &prefs(settings), query)
            })?
        };
        result.indexing = lock(&self.sync).running;
        Ok(result)
    }

    /// Проверяет папку в фоне. Уже идёт — проверит ещё раз после неё (`restart` — прервав текущую).
    fn start_sync(&self, app: &AppHandle, restart: bool) {
        self.checked.store(true, Ordering::Relaxed);
        let mut sync = lock(&self.sync);
        if sync.running {
            sync.again = true;
            if restart {
                self.cancel.store(true, Ordering::Relaxed);
            }
            return;
        }
        sync.running = true;
        sync.error = None;
        drop(sync);
        let handle = app.clone();
        let spawned = std::thread::Builder::new()
            .name("dictionaries".into())
            .spawn(move || run_sync(&handle));
        if spawned.is_err() {
            lock(&self.sync).running = false;
        }
    }

    /// Словари понадобились впервые за запуск: не изменилась ли папка.
    fn check_once(&self, app: &AppHandle, settings: &DictSettings) {
        if settings.folder.is_some() && !self.checked.load(Ordering::Relaxed) {
            self.start_sync(app, false);
        }
    }
}

fn run_sync(app: &AppHandle) {
    lower_thread_priority();
    let state = app.state::<AppState>();
    let service = &state.dictionaries;
    loop {
        service.cancel.store(false, Ordering::Relaxed);
        let folder: Option<PathBuf> = state.settings().dictionaries.folder;
        let mut last = Instant::now()
            .checked_sub(PROGRESS_EVERY)
            .unwrap_or_else(Instant::now);
        // Файлы словарей не держим открытыми: их могут заменить, а сжатые копии — удалить.
        service.release();
        let result = match &folder {
            None => super::clear(&service.store),
            // Папки нет (отключён диск) — индекс не трогаем.
            Some(folder) if !folder.is_dir() => Err(Error::NotFound),
            Some(folder) => super::sync(&service.store, folder, &service.cancel, &mut |p| {
                lock(&service.sync).progress = Some(p.clone());
                if last.elapsed() >= PROGRESS_EVERY {
                    last = Instant::now();
                    let _ = app.emit(EVENT_DICTIONARIES, Some(p));
                }
            }),
        };
        if matches!(result, Ok(true)) {
            service.release();
        }
        let mut sync = lock(&service.sync);
        sync.progress = None;
        sync.error = match result {
            Ok(_) | Err(Error::Cancelled) => None,
            Err(e) => {
                eprintln!("dictionaries: {e}");
                Some(ErrorInfo {
                    code: e.code(),
                    detail: e.to_string(),
                })
            }
        };
        if sync.again {
            sync.again = false;
            continue;
        }
        sync.running = false;
        drop(sync);
        let _ = app.emit(EVENT_DICTIONARIES, None::<Progress>);
        return;
    }
}

/// Индексация не мешает интерфейсу: процессор — ниже обычного.
#[cfg(windows)]
fn lower_thread_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };
    // SAFETY: псевдодескриптор текущего потока всегда действителен.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[cfg(not(windows))]
fn lower_thread_priority() {}

fn info_of(app: &AppHandle, state: &AppState) -> Result<DictionariesInfo> {
    let settings = state.settings().dictionaries;
    state.dictionaries.check_once(app, &settings);
    state.dictionaries.info(&settings)
}

#[tauri::command]
pub async fn dictionaries(app: AppHandle, state: State<'_, AppState>) -> Result<DictionariesInfo> {
    info_of(&app, &state)
}

#[tauri::command]
pub async fn set_dictionaries_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Option<PathBuf>,
) -> Result<DictionariesInfo> {
    state.update_settings(|s| {
        if s.dictionaries.folder != path {
            // Выбор словарей — по путям внутри папки: к другой папке он не относится.
            s.dictionaries = DictSettings {
                folder: path.clone(),
                ..DictSettings::default()
            };
        }
    })?;
    state.dictionaries.start_sync(&app, true);
    info_of(&app, &state)
}

#[tauri::command]
pub async fn rescan_dictionaries(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DictionariesInfo> {
    state.dictionaries.start_sync(&app, false);
    info_of(&app, &state)
}

#[tauri::command]
pub async fn set_dictionary_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    enabled: bool,
) -> Result<DictionariesInfo> {
    state.update_settings(|s| {
        let disabled = &mut s.dictionaries.disabled;
        disabled.retain(|p| p != &path);
        if !enabled {
            disabled.push(path.clone());
        }
    })?;
    let _ = app.emit(EVENT_DICTIONARIES, None::<Progress>);
    info_of(&app, &state)
}

/// Сдвигает словарь в порядке на `delta` мест (−1 — выше).
#[tauri::command]
pub async fn move_dictionary(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    delta: i32,
) -> Result<DictionariesInfo> {
    let settings = state.settings().dictionaries;
    let mut order: Vec<String> = state
        .dictionaries
        .list(&settings)?
        .into_iter()
        .map(|d| d.path)
        .collect();
    let from = order
        .iter()
        .position(|p| p == &path)
        .ok_or(Error::NotFound)?;
    let to = (from as i64 + i64::from(delta)).clamp(0, order.len() as i64 - 1) as usize;
    let item = order.remove(from);
    order.insert(to, item);
    state.update_settings(|s| s.dictionaries.order = order)?;
    let _ = app.emit(EVENT_DICTIONARIES, None::<Progress>);
    info_of(&app, &state)
}

#[tauri::command]
pub async fn lookup_word(
    app: AppHandle,
    state: State<'_, AppState>,
    query: String,
) -> Result<Lookup> {
    let settings = state.settings().dictionaries;
    state.dictionaries.check_once(&app, &settings);
    state.dictionaries.lookup(&settings, &query)
}

//! Общее состояние приложения: открытая библиотека, настройки, импорт.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use tauri::{AppHandle, Emitter, Manager};

use crate::config::{self, Settings};
use crate::error::{Error, Result};
use crate::import::{self, Observer, Progress, Summary};
use crate::jobs::{JobInfo, Jobs, Reporter};
use crate::library::Library;

pub const EVENT_IMPORT_PROGRESS: &str = "import-progress";
pub const EVENT_IMPORT_FINISHED: &str = "import-finished";
pub const EVENT_LIBRARY_CHANGED: &str = "library-changed";
pub const EVENT_JOB: &str = "job";

/// Переопределение папки библиотеки (для замеров и тестов); в настройки не сохраняется.
const LIBRARY_DIR_ENV: &str = "BURMA_LIBRARY_DIR";
/// Переопределение папки кэша (миниатюр) — чтобы замеры не оставляли файлов в AppData.
const CACHE_DIR_ENV: &str = "BURMA_CACHE_DIR";
const DEFAULT_LIBRARY_NAME: &str = "Библиотека BurmaReader";

enum Slot {
    Opening,
    Ready(Arc<Library>),
    Failed { path: PathBuf, error: Arc<Error> },
}

pub struct AppState {
    settings_path: PathBuf,
    /// Настройки пишут и окна читалки при закрытии: чтение-изменение-запись по одному.
    settings_lock: Mutex<()>,
    cache_root: PathBuf,
    default_library: PathBuf,
    slot: Mutex<Slot>,
    opened: Condvar,
    pub import: ImportManager,
    pub jobs: Arc<Jobs>,
    pub dictionaries: crate::dict::service::Service,
    /// Слежение за папками (crate::watch).
    pub watch: crate::watch::Service,
    /// Сервер для телефона (crate::server).
    pub server: crate::server::service::Service,
    /// Поиски метаданных в интернете (crate::online).
    pub online: crate::online::Service,
    /// Отправка на устройство — своя очередь заданий (crate::device).
    pub device_jobs: Arc<Jobs>,
    /// Слежение за подключением устройств (crate::device).
    pub devices: crate::device::Service,
}

/// Задания сообщают о себе событиями окну.
pub struct EventReporter(pub AppHandle);

impl Reporter for EventReporter {
    fn update(&self, info: &JobInfo) {
        let _ = self.0.emit(EVENT_JOB, info);
    }

    fn library_changed(&self) {
        let _ = self.0.emit(EVENT_LIBRARY_CHANGED, ());
    }
}

impl AppState {
    pub fn new(app: &AppHandle) -> Result<Self> {
        let path = app.path();
        let to_err = |e: tauri::Error| Error::Other(e.to_string());
        let settings_path = path.app_config_dir().map_err(to_err)?.join("settings.json");
        let cache_root = match std::env::var_os(CACHE_DIR_ENV) {
            Some(dir) => PathBuf::from(dir),
            None => path.app_cache_dir().map_err(to_err)?,
        };
        let documents = path
            .document_dir()
            .or_else(|_| path.home_dir())
            .map_err(to_err)?;
        Ok(Self {
            settings_path,
            settings_lock: Mutex::new(()),
            dictionaries: crate::dict::service::Service::new(&cache_root),
            cache_root,
            default_library: documents.join(DEFAULT_LIBRARY_NAME),
            slot: Mutex::new(Slot::Opening),
            opened: Condvar::new(),
            import: ImportManager::default(),
            jobs: Arc::default(),
            watch: crate::watch::Service::default(),
            server: crate::server::service::Service::default(),
            online: crate::online::Service::default(),
            device_jobs: Arc::new(Jobs::named("devices")),
            devices: crate::device::Service::default(),
        })
    }

    /// Путь библиотеки при запуске: переменная окружения, настройки или папка по умолчанию.
    fn startup_path(&self) -> PathBuf {
        if let Some(dir) = std::env::var_os(LIBRARY_DIR_ENV) {
            return PathBuf::from(dir);
        }
        config::load(&self.settings_path)
            .library_path
            .unwrap_or_else(|| self.default_library.clone())
    }

    /// Открывает библиотеку при запуске (вызывается из фонового потока).
    pub fn open_startup_library(&self) {
        let path = self.startup_path();
        let slot = match Library::open(&path, &self.cache_root) {
            Ok(lib) => Slot::Ready(Arc::new(lib)),
            Err(error) => Slot::Failed {
                path,
                error: Arc::new(error),
            },
        };
        *self.slot.lock().unwrap_or_else(PoisonError::into_inner) = slot;
        self.opened.notify_all();
    }

    /// Открытая библиотека; при запуске ждёт, пока фоновый поток её откроет.
    pub fn library(&self) -> Result<Arc<Library>> {
        let guard = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let guard = self
            .opened
            .wait_while(guard, |slot| matches!(slot, Slot::Opening))
            .unwrap_or_else(PoisonError::into_inner);
        match &*guard {
            Slot::Ready(lib) => Ok(lib.clone()),
            Slot::Failed { error, .. } => Err(Error::LibraryUnavailable(error.to_string())),
            Slot::Opening => unreachable!("wait_while"),
        }
    }

    /// Открытая библиотека без ожидания (None — ещё открывается или не открылась).
    pub fn ready_library(&self) -> Option<Arc<Library>> {
        match &*self.slot.lock().unwrap_or_else(PoisonError::into_inner) {
            Slot::Ready(lib) => Some(lib.clone()),
            _ => None,
        }
    }

    /// Путь библиотеки и ошибка открытия, если была.
    pub fn library_status(&self) -> (PathBuf, Option<(&'static str, String)>) {
        let _ = self.library();
        match &*self.slot.lock().unwrap_or_else(PoisonError::into_inner) {
            Slot::Ready(lib) => (lib.root().to_path_buf(), None),
            Slot::Failed { path, error } => (path.clone(), Some((error.code(), error.to_string()))),
            Slot::Opening => (PathBuf::new(), None),
        }
    }

    /// Открывает другую библиотеку и запоминает её в настройках.
    pub fn switch_library(&self, path: &Path) -> Result<Arc<Library>> {
        if self.import.is_running() {
            return Err(Error::ImportRunning);
        }
        if self.jobs.busy() {
            return Err(Error::JobsRunning);
        }
        let lib = Arc::new(Library::open(path, &self.cache_root)?);
        self.update_settings(|s| s.library_path = Some(path.to_path_buf()))?;
        *self.slot.lock().unwrap_or_else(PoisonError::into_inner) = Slot::Ready(lib.clone());
        self.watch.reload();
        Ok(lib)
    }

    pub fn settings(&self) -> Settings {
        config::load(&self.settings_path)
    }

    /// Меняет настройки и сохраняет их.
    pub fn update_settings(&self, change: impl FnOnce(&mut Settings)) -> Result<()> {
        let _guard = self
            .settings_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut settings = config::load(&self.settings_path);
        change(&mut settings);
        config::save(&self.settings_path, &settings)
    }
}

#[derive(Default)]
pub struct ImportManager {
    current: Mutex<Option<(u64, Arc<AtomicBool>)>>,
    next_job: AtomicU64,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent<'a> {
    job: u64,
    #[serde(flatten)]
    progress: &'a Progress,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishedEvent {
    pub job: u64,
    #[serde(flatten)]
    pub summary: Summary,
    /// Книги из отслеживаемой папки.
    pub watched: bool,
}

/// Что сделать после импорта (в потоке импорта, до сообщения о конце).
pub type AfterImport = Box<dyn FnOnce(&Library, &Summary) + Send>;

struct EventObserver {
    app: AppHandle,
    job: u64,
}

impl Observer for EventObserver {
    fn progress(&mut self, progress: &Progress) {
        let _ = self.app.emit(
            EVENT_IMPORT_PROGRESS,
            ProgressEvent {
                job: self.job,
                progress,
            },
        );
    }

    fn library_changed(&mut self) {
        let _ = self.app.emit(EVENT_LIBRARY_CHANGED, ());
    }
}

impl ImportManager {
    pub fn is_running(&self) -> bool {
        self.current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// Запускает импорт в отдельном потоке и сразу возвращает номер задания.
    pub fn start(&self, app: AppHandle, lib: Arc<Library>, paths: Vec<PathBuf>) -> Result<u64> {
        self.start_with(app, lib, paths, None)
    }

    /// Импорт новых файлов из отслеживаемой папки (crate::watch::finish — после него).
    pub fn start_watched(
        &self,
        app: AppHandle,
        lib: Arc<Library>,
        files: Vec<crate::library::watch::FileStamp>,
        delete_added: bool,
    ) -> Result<u64> {
        let paths = files.iter().map(|f| f.path.clone()).collect();
        let after: AfterImport = Box::new(move |lib, summary| {
            crate::watch::finish(lib, &files, summary, delete_added);
        });
        self.start_with(app, lib, paths, Some(after))
    }

    /// Импорт с действием после него (в потоке импорта, до события import-finished).
    pub fn start_after(
        &self,
        app: AppHandle,
        lib: Arc<Library>,
        paths: Vec<PathBuf>,
        after: AfterImport,
    ) -> Result<u64> {
        self.start_with(app, lib, paths, Some(after))
    }

    fn start_with(
        &self,
        app: AppHandle,
        lib: Arc<Library>,
        paths: Vec<PathBuf>,
        after: Option<AfterImport>,
    ) -> Result<u64> {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if current.is_some() {
            return Err(Error::ImportRunning);
        }
        let job = self.next_job.fetch_add(1, Ordering::Relaxed) + 1;
        let cancel = Arc::new(AtomicBool::new(false));
        *current = Some((job, cancel.clone()));
        drop(current);

        let spawned = std::thread::Builder::new()
            .name("import".into())
            .spawn(move || {
                let mut observer = EventObserver {
                    app: app.clone(),
                    job,
                };
                let summary = import::run(&lib, &paths, &cancel, &mut observer);
                let watched = after.is_some();
                if let Some(after) = after {
                    after(&lib, &summary);
                }
                // Полнотекстовый индекс сожмёт фоновый поток (crate::backup) в паузе.
                let _ = lib
                    .connect()
                    .and_then(|c| crate::library::derived::mark_fragmented(&c));
                let state = app.state::<AppState>();
                *state
                    .import
                    .current
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = None;
                crate::window::on_import_finished(&summary);
                let _ = app.emit(
                    EVENT_IMPORT_FINISHED,
                    FinishedEvent {
                        job,
                        summary,
                        watched,
                    },
                );
            });
        if let Err(e) = spawned {
            *self.current.lock().unwrap_or_else(PoisonError::into_inner) = None;
            return Err(e.into());
        }
        Ok(job)
    }

    pub fn cancel(&self) {
        if let Some((_, cancel)) = &*self.current.lock().unwrap_or_else(PoisonError::into_inner) {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

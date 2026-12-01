//! Фоновое обслуживание базы библиотеки: запись metadata.opf (library/opf.rs), сжатие
//! полнотекстового индекса после массовых правок (derived::optimize_if_marked) и контрольные
//! точки WAL (Library::checkpoint: сами соединения их не делают). В фоновом режиме Windows (низкий
//! приоритет процессора и диска) и только когда интерфейс ничего не просит (crate::activity).
//! Пока идёт импорт или задание — ждёт: они важнее, а отметки никуда не денутся.

use std::thread;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use tauri::{AppHandle, Manager};

use crate::activity;
use crate::error::Result;
use crate::library::{Library, derived, opf};
use crate::state::AppState;

/// Первая проверка — после запуска, чтобы не мешать открытию окна.
const START_DELAY: Duration = Duration::from_secs(10);
const INTERVAL: Duration = Duration::from_secs(3);
/// Сколько интерфейс должен молчать, чтобы начать или продолжить запись.
const QUIET: Duration = Duration::from_millis(1500);
const BATCH: usize = 50;
const PAUSE: Duration = Duration::from_millis(50);
/// Своё соединение — с небольшим кэшем: поток почти всё время спит.
const CACHE_KIB: i64 = -1024;
/// Контрольная точка не реже этого, даже если интерфейс не замолкает (но не во время заданий).
const CHECKPOINT_AT_LEAST: Duration = Duration::from_secs(60);

pub fn spawn(app: AppHandle) -> std::io::Result<()> {
    thread::Builder::new()
        .name("opf-backup".into())
        .spawn(move || {
            background_mode();
            thread::sleep(START_DELAY);
            // Соединение с базой открытой библиотеки (id библиотеки, соединение).
            let mut conn: Option<(String, Connection)> = None;
            let mut last_checkpoint = Instant::now();
            loop {
                let state = app.state::<AppState>();
                let quiet = may_write(&state);
                let overdue = !busy(&state) && last_checkpoint.elapsed() >= CHECKPOINT_AT_LEAST;
                if let Some(lib) = state.ready_library()
                    && (quiet || overdue)
                {
                    if conn.as_ref().is_none_or(|(id, _)| id != lib.id()) {
                        conn = connect(&lib).map(|c| (lib.id().to_string(), c));
                    }
                    if let Some((_, c)) = &conn {
                        if quiet && let Err(e) = write_pending(&state, &lib, c) {
                            eprintln!("metadata.opf: {e}");
                        }
                        if quiet && let Err(e) = derived::optimize_if_marked(c) {
                            eprintln!("books_fts: {e}");
                        }
                        match Library::checkpoint(c) {
                            Ok(_) => last_checkpoint = Instant::now(),
                            Err(e) => eprintln!("checkpoint: {e}"),
                        }
                    }
                }
                thread::sleep(INTERVAL);
            }
        })?;
    Ok(())
}

fn connect(lib: &Library) -> Option<Connection> {
    let conn = lib.connect().ok()?;
    conn.pragma_update(None, "cache_size", CACHE_KIB).ok()?;
    Some(conn)
}

fn busy(state: &AppState) -> bool {
    state.import.is_running() || state.jobs.busy()
}

/// Можно писать: нет импорта и заданий, интерфейс молчит.
fn may_write(state: &AppState) -> bool {
    !busy(state) && activity::idle_for(QUIET)
}

/// Один проход по отмеченным книгам; прерывается, как только интерфейс снова что-то просит.
fn write_pending(state: &AppState, lib: &Library, conn: &Connection) -> Result<()> {
    if opf::pending(conn)? == 0 {
        return Ok(());
    }
    let mut after = 0;
    while let (Some(last), remaining) = opf::write_dirty(conn, lib, after, BATCH)? {
        if remaining == 0 {
            break;
        }
        after = last;
        thread::sleep(PAUSE);
        if !may_write(state) {
            break;
        }
    }
    Ok(())
}

/// Фоновый режим потока: низкий приоритет процессора и ввода-вывода.
#[cfg(windows)]
fn background_mode() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
    };
    // SAFETY: псевдодескриптор текущего потока, вызов без побочных эффектов для других потоков.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
}

#[cfg(not(windows))]
fn background_mode() {}

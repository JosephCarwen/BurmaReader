//! Фоновая запись metadata.opf (library/opf.rs): раз в несколько секунд, пачками, в фоновом
//! режиме Windows (низкий приоритет процессора и диска). Пока идёт импорт или задание — ждёт:
//! они важнее, а отметки никуда не денутся.

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tauri::{AppHandle, Manager};

use crate::error::Result;
use crate::library::{Library, opf};
use crate::state::AppState;

/// Первая проверка — после запуска, чтобы не мешать открытию окна.
const START_DELAY: Duration = Duration::from_secs(10);
const INTERVAL: Duration = Duration::from_secs(3);
const BATCH: usize = 50;
const PAUSE: Duration = Duration::from_millis(50);
/// Своё соединение — с небольшим кэшем: поток почти всё время спит.
const CACHE_KIB: i64 = -1024;

pub fn spawn(app: AppHandle) -> std::io::Result<()> {
    thread::Builder::new()
        .name("opf-backup".into())
        .spawn(move || {
            background_mode();
            thread::sleep(START_DELAY);
            loop {
                let state = app.state::<AppState>();
                if let Some(lib) = state.ready_library()
                    && !busy(&state)
                    && let Err(e) = write_pending(&state, &lib)
                {
                    eprintln!("metadata.opf: {e}");
                }
                thread::sleep(INTERVAL);
            }
        })?;
    Ok(())
}

fn busy(state: &AppState) -> bool {
    state.import.is_running() || state.jobs.busy()
}

fn write_pending(state: &AppState, lib: &Arc<Library>) -> Result<()> {
    let conn = lib.connect()?;
    if opf::pending(&conn)? == 0 {
        return Ok(());
    }
    conn.pragma_update(None, "cache_size", CACHE_KIB)?;
    while opf::write_dirty(&conn, lib, BATCH)? > 0 && !busy(state) {
        thread::sleep(PAUSE);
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

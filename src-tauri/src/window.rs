//! Окно: тема, показ после загрузки интерфейса, режим замеров.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use tauri::window::Color;
use tauri::{AppHandle, Manager, Theme, WebviewWindow};

use crate::import::Summary;
use crate::state::AppState;

const MAIN_WINDOW: &str = "main";

/// Окно создаётся скрытым и показывается, когда фронтенд отрисовал интерфейс.
/// Если фронтенд за это время так и не ответил (ошибка в JS), окно всё равно показываем.
const SHOW_FALLBACK: Duration = Duration::from_secs(3);

/// При заданной переменной окружения в stdout печатается время готовности окна
/// (её читает scripts/bench-startup.mjs).
const BENCH_ENV: &str = "BURMA_BENCH_STARTUP";

/// Замер импорта (scripts/bench-import.mjs): после показа окна импортируется указанная папка,
/// в stdout печатаются время импорта и отзывчивость интерфейса, затем программа закрывается.
const BENCH_IMPORT_ENV: &str = "BURMA_BENCH_IMPORT";
static BENCH_IMPORT_STARTED: AtomicBool = AtomicBool::new(false);
const BENCH_IMPORT_DELAY: Duration = Duration::from_millis(1500);

static PROCESS_START: OnceLock<Instant> = OnceLock::new();

/// Запоминает момент старта процесса. Вызывается первой строкой в `main`.
pub fn mark_process_start() {
    PROCESS_START.get_or_init(Instant::now);
}

fn millis_since_start() -> u64 {
    PROCESS_START.get().map_or(0, |start| {
        u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiTheme {
    Light,
    Dark,
}

impl UiTheme {
    fn native(self) -> Theme {
        match self {
            Self::Light => Theme::Light,
            Self::Dark => Theme::Dark,
        }
    }

    /// Фон окна. Должен совпадать с `--bg` в src/app.css, иначе при ресайзе мелькает другой цвет.
    fn background(self) -> Color {
        match self {
            Self::Light => Color(0xf3, 0xf3, 0xf3, 0xff),
            Self::Dark => Color(0x1f, 0x20, 0x23, 0xff),
        }
    }
}

fn apply_theme(window: &WebviewWindow, theme: UiTheme) -> tauri::Result<()> {
    window.set_theme(Some(theme.native()))?;
    window.set_background_color(Some(theme.background()))
}

/// Синхронизирует заголовок и фон окна с темой интерфейса.
#[tauri::command]
pub fn set_ui_theme(window: WebviewWindow, theme: UiTheme) -> Result<(), String> {
    apply_theme(&window, theme).map_err(|e| e.to_string())
}

/// Отметки времени фронтенда (performance.timeOrigin и performance.now()), мс.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendTimings {
    /// Начало навигации страницы, мс от эпохи Unix.
    time_origin: f64,
    /// Начало тела main.ts (импорты уже вычислены), мс от time_origin.
    script_start: f64,
    /// Интерфейс смонтирован, мс от time_origin.
    mounted: f64,
}

/// Фронтенд смонтирован: применяем тему и показываем окно.
/// Возвращает миллисекунды с момента старта процесса.
#[tauri::command]
pub fn frontend_ready(
    app: AppHandle,
    window: WebviewWindow,
    theme: UiTheme,
    timings: Option<FrontendTimings>,
) -> Result<u64, String> {
    apply_theme(&window, theme).map_err(|e| e.to_string())?;
    if !window.is_visible().unwrap_or(false) {
        window.show().map_err(|e| e.to_string())?;
        window.set_focus().map_err(|e| e.to_string())?;
    }
    let since_start = millis_since_start();
    if std::env::var_os(BENCH_ENV).is_some() {
        print_bench_line(since_start, timings.unwrap_or_default());
    }
    start_bench_import(&app);
    Ok(since_start)
}

/// Если окно так и не показали (ошибка во фронтенде), показываем его через SHOW_FALLBACK.
pub fn spawn_show_fallback(app: &tauri::App) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        std::thread::spawn(move || {
            std::thread::sleep(SHOW_FALLBACK);
            if !window.is_visible().unwrap_or(true) {
                let _ = window.show();
            }
        });
    }
}

fn start_bench_import(app: &AppHandle) {
    let Some(dir) = std::env::var_os(BENCH_IMPORT_ENV) else {
        return;
    };
    if BENCH_IMPORT_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        // Как у пользователя: окно уже открыто и отрисовано, когда начинается импорт.
        std::thread::sleep(BENCH_IMPORT_DELAY);
        let state = app.state::<AppState>();
        let started = state
            .library()
            .and_then(|lib| state.import.start(app.clone(), lib, vec![dir.into()]));
        if let Err(e) = started {
            println!("BURMA_IMPORT_FAILED {e}");
            app.exit(1);
        }
    });
}

/// Вызывается из потока импорта по его окончании.
pub fn on_import_finished(summary: &Summary) {
    if std::env::var_os(BENCH_IMPORT_ENV).is_none() {
        return;
    }
    let p = &summary.progress;
    println!(
        "BURMA_IMPORT_DONE elapsed_ms={} total={} added={} merged={} duplicates={} failed={}",
        summary.elapsed_ms, p.total, p.added, p.merged, p.duplicates, p.failed
    );
}

/// Отзывчивость интерфейса во время импорта (меряет фронтенд).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiStats {
    frames: u32,
    max_frame_ms: f64,
    max_frame_at_ms: f64,
    long_frames: u32,
    max_ipc_ms: f64,
    ipc_calls: u32,
}

#[tauri::command]
pub fn report_ui_stats(app: AppHandle, stats: UiStats) {
    if std::env::var_os(BENCH_IMPORT_ENV).is_none() {
        return;
    }
    println!(
        "BURMA_UI_STATS frames={} max_frame_ms={:.0} max_frame_at_ms={:.0} long_frames={} max_ipc_ms={:.0} ipc_calls={}",
        stats.frames,
        stats.max_frame_ms,
        stats.max_frame_at_ms,
        stats.long_frames,
        stats.max_ipc_ms,
        stats.ipc_calls
    );
    app.exit(0);
}

/// Строка для scripts/bench-startup.mjs: момент готовности и разбивка по фазам запуска.
fn print_bench_line(since_start: u64, t: FrontendTimings) {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
    #[allow(clippy::cast_precision_loss)]
    let process_start_ms = now_ms - since_start as f64;
    // До начала навигации: инициализация Tauri, создание окна и WebView2.
    let webview = t.time_origin - process_start_ms;
    // Загрузка HTML, разбор и вычисление JS-модулей.
    let load = t.script_start;
    // Монтирование интерфейса Svelte.
    let mount = t.mounted - t.script_start;
    // Вызов frontend_ready по IPC и показ окна.
    let ipc = now_ms - (t.time_origin + t.mounted);
    println!(
        "BURMA_READY epoch_ms={now_ms:.0} since_start_ms={since_start} \
         webview_ms={webview:.0} load_ms={load:.0} mount_ms={mount:.0} ipc_show_ms={ipc:.0}"
    );
}

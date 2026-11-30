//! Ядро BurmaReader.

use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use tauri::window::Color;
use tauri::{Manager, Theme, WebviewWindow};

const MAIN_WINDOW: &str = "main";

/// Окно создаётся скрытым и показывается, когда фронтенд отрисовал интерфейс.
/// Если фронтенд за это время так и не ответил (ошибка в JS), окно всё равно показываем.
const SHOW_FALLBACK: Duration = Duration::from_secs(3);

/// При заданной переменной окружения в stdout печатается время готовности окна
/// (её читает scripts/bench-startup.mjs).
const BENCH_ENV: &str = "BURMA_BENCH_STARTUP";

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
fn set_ui_theme(window: WebviewWindow, theme: UiTheme) -> Result<(), String> {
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
fn frontend_ready(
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
    Ok(since_start)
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

pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![frontend_ready, set_ui_theme])
        .setup(|app| {
            if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
                std::thread::spawn(move || {
                    std::thread::sleep(SHOW_FALLBACK);
                    if !window.is_visible().unwrap_or(true) {
                        let _ = window.show();
                    }
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("не удалось запустить BurmaReader");
}

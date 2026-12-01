//! Память WebView2. Пока окно свёрнуто, WebView2 просят держать меньше памяти (уровень Low):
//! он освобождает кэши, в том числе картинок в процессе GPU, которые после просмотра сетки
//! обложек иначе занимают десятки мегабайт. Когда окно разворачивают — обычный уровень.
//!
//! Только для свёрнутого окна: при уровне Low видимое окно рисуется заметно хуже
//! (картинки выгружаются и декодируются заново), а неактивное окно тоже бывает видно
//! и его прокручивают колесом.

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use tauri::{Manager, Runtime, WebviewWindow, Window, WindowEvent};

/// Окна (по метке), у которых сейчас уровень Low.
static LOW: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Обработчик событий окна: при сворачивании и разворачивании меняет уровень памяти.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    let minimized = match event {
        WindowEvent::Resized(_) => window.is_minimized().unwrap_or(false),
        WindowEvent::Destroyed => false,
        _ => return,
    };
    let changed = {
        let mut low = LOW.lock().unwrap_or_else(PoisonError::into_inner);
        let low = low.get_or_insert_with(HashSet::new);
        if minimized {
            low.insert(window.label().to_string())
        } else {
            low.remove(window.label())
        }
    };
    if !changed || matches!(event, WindowEvent::Destroyed) {
        return;
    }
    if let Some(webview) = window.app_handle().get_webview_window(window.label()) {
        set_low(&webview, minimized);
    }
}

#[cfg(windows)]
fn set_low<R: Runtime>(window: &WebviewWindow<R>, low: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        ICoreWebView2_19,
    };
    use windows::core::Interface;

    let _ = window.with_webview(move |webview| {
        // SAFETY: with_webview вызывает замыкание в потоке интерфейса, где живут объекты WebView2.
        unsafe {
            let Ok(core) = webview.controller().CoreWebView2() else {
                return;
            };
            // Старые версии среды выполнения WebView2 этого не умеют — тогда ничего не делаем.
            let Ok(core) = core.cast::<ICoreWebView2_19>() else {
                return;
            };
            let level = if low {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            };
            let _ = core.SetMemoryUsageTargetLevel(level);
        }
    });
}

#[cfg(not(windows))]
fn set_low<R: Runtime>(_window: &WebviewWindow<R>, _low: bool) {}

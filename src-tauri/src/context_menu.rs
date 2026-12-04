//! Меню правой кнопки в окнах читалки. Стандартное меню WebView2 («Сохранить картинку как»,
//! «Копировать изображение») ядро гасит для всего окна, во всех фреймах: у страниц книги своё меню
//! (src/reader/menu.ts), а документы разделов и страниц PDF живут во фреймах, куда обработчик
//! документа окна не достаёт. Стандартное меню остаётся только у полей ввода (вырезать, вставить,
//! орфография).

use tauri::{Runtime, WebviewWindow};

/// Гасит стандартное меню окна, кроме полей ввода. В отладочной сборке меню остаётся: в нём
/// «Проверить» (инструменты разработчика).
#[cfg(windows)]
pub fn limit<R: Runtime>(window: &WebviewWindow<R>) {
    use webview2_com::ContextMenuRequestedEventHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_11;
    use windows::core::{BOOL, Interface};

    if cfg!(debug_assertions) {
        return;
    }
    let _ = window.with_webview(|webview| {
        let handler = ContextMenuRequestedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut editable = BOOL::default();
            // SAFETY: WebView2 вызывает обработчик в потоке интерфейса, args действительны во время вызова.
            unsafe {
                args.ContextMenuTarget()?.IsEditable(&mut editable)?;
                if !editable.as_bool() {
                    // Обработано без своих пунктов: меню не показывается.
                    args.SetHandled(true)?;
                }
            }
            Ok(())
        }));
        // SAFETY: with_webview вызывает замыкание в потоке интерфейса, где живут объекты WebView2.
        unsafe {
            let Ok(core) = webview.controller().CoreWebView2() else {
                return;
            };
            // Старые версии среды выполнения WebView2 этого не умеют — тогда меню гасит только читалка.
            let Ok(core) = core.cast::<ICoreWebView2_11>() else {
                return;
            };
            let mut token = 0;
            let _ = core.add_ContextMenuRequested(&handler, &mut token);
        }
    });
}

#[cfg(not(windows))]
pub fn limit<R: Runtime>(_window: &WebviewWindow<R>) {}

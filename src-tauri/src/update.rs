//! Автообновление (tauri-plugin-updater): выпуски и latest.json — в GitHub Releases
//! (plugins.updater.endpoints в tauri.conf.json), установщик подписан: открытый ключ —
//! plugins.updater.pubkey, закрытый хранит автор (scripts/release.mjs подписывает им сборку).
//!
//! Проверка — в фоне через CHECK_DELAY после запуска, не задерживая окно; только у release-сборки,
//! если она включена в настройках и программа запущена не для замеров и проверок (`BURMA_LIBRARY_DIR`,
//! `BURMA_NO_UPDATE`). Найденное обновление ставится только по нажатию в строке состояния: установщик
//! NSIS запускается в режиме passive, программа при этом закрывается.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::error::{Error, Result};
use crate::state::AppState;

const CHECK_DELAY: Duration = Duration::from_secs(8);
/// Событие главному окну: найдено обновление (UpdateInfo).
const EVENT_AVAILABLE: &str = "update-available";
/// Ход загрузки обновления (UpdateProgress).
const EVENT_PROGRESS: &str = "update-progress";
const MAIN_WINDOW: &str = "main";
/// Переменные окружения, при которых программа в фоне обновления не ищет.
const SKIP_ENV: [&str; 2] = ["BURMA_NO_UPDATE", "BURMA_LIBRARY_DIR"];

/// Найденное и ещё не установленное обновление.
static PENDING: Mutex<Option<Update>> = Mutex::new(None);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    version: String,
    current: String,
    notes: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateProgress {
    received: u64,
    total: Option<u64>,
}

fn info(update: &Update) -> UpdateInfo {
    UpdateInfo {
        version: update.version.clone(),
        current: update.current_version.clone(),
        notes: update.body.clone().filter(|b| !b.trim().is_empty()),
    }
}

fn network(e: &tauri_plugin_updater::Error) -> Error {
    Error::Network(e.to_string())
}

/// Ищет обновление; найденное запоминает до установки.
async fn check(app: &AppHandle) -> Result<Option<UpdateInfo>> {
    let update = match app.updater().map_err(|e| network(&e))?.check().await {
        Ok(update) => update,
        // Выпусков ещё нет (latest.json не найден) — обновлять не на что.
        Err(tauri_plugin_updater::Error::ReleaseNotFound) => None,
        Err(e) => return Err(network(&e)),
    };
    let found = update.as_ref().map(info);
    *PENDING.lock().unwrap_or_else(PoisonError::into_inner) = update;
    Ok(found)
}

/// Фоновая проверка после запуска.
pub fn spawn(app: AppHandle) {
    if cfg!(debug_assertions) || SKIP_ENV.iter().any(|v| std::env::var_os(v).is_some()) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("update".into())
        .spawn(move || {
            std::thread::sleep(CHECK_DELAY);
            use tauri::Manager;
            if app.state::<AppState>().settings().skip_update_check {
                return;
            }
            // Нет сети или выпусков — тихо: проверка повторится при следующем запуске.
            if let Ok(Some(found)) = tauri::async_runtime::block_on(check(&app)) {
                let _ = app.emit_to(MAIN_WINDOW, EVENT_AVAILABLE, found);
            }
        });
    if let Err(e) = spawned {
        eprintln!("update: {e}");
    }
}

/// Найденное обновление (если фоновая проверка закончилась раньше, чем окно подписалось на событие).
#[tauri::command]
pub fn update_status() -> Option<UpdateInfo> {
    PENDING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(info)
}

/// «Проверить сейчас» в настройках.
#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Option<UpdateInfo>> {
    check(&app).await
}

/// Скачивает и запускает установщик (программа закрывается); ход — событием update-progress.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<()> {
    let update = PENDING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .ok_or(Error::NotFound)?;
    let mut received = 0u64;
    let result = update
        .download_and_install(
            |chunk, total| {
                received += chunk as u64;
                let _ = app.emit_to(
                    MAIN_WINDOW,
                    EVENT_PROGRESS,
                    UpdateProgress { received, total },
                );
            },
            || {},
        )
        .await;
    if let Err(e) = result {
        // Можно попробовать ещё раз.
        *PENDING.lock().unwrap_or_else(PoisonError::into_inner) = Some(update);
        return Err(network(&e));
    }
    Ok(())
}

#[tauri::command]
pub fn update_check_enabled(state: State<'_, AppState>) -> bool {
    !state.settings().skip_update_check
}

#[tauri::command]
pub fn set_update_check(state: State<'_, AppState>, enabled: bool) -> Result<()> {
    state.update_settings(|s| s.skip_update_check = !enabled)
}

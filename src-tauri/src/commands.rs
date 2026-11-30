//! Команды для интерфейса.

use std::fs;
use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::error::{Error, Result};
use crate::library::queries::{self, BookDetails, BookPage, Cursor, FilterCategory, Sort};
use crate::library::write;
use crate::state::{AppState, EVENT_LIBRARY_CHANGED};

const MAX_PAGE: u32 = 1000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorInfo {
    code: &'static str,
    detail: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryInfo {
    path: String,
    total: i64,
    error: Option<ErrorInfo>,
}

fn library_info_of(state: &AppState) -> Result<LibraryInfo> {
    let (path, error) = state.library_status();
    let total = match state.library() {
        Ok(lib) => lib.read(queries::count_books)?,
        Err(_) => 0,
    };
    Ok(LibraryInfo {
        path: path.display().to_string(),
        total,
        error: error.map(|(code, detail)| ErrorInfo { code, detail }),
    })
}

#[tauri::command]
pub async fn library_info(state: State<'_, AppState>) -> Result<LibraryInfo> {
    library_info_of(&state)
}

#[tauri::command]
pub async fn list_books(
    state: State<'_, AppState>,
    sort: Sort,
    query: String,
    offset: u32,
    limit: u32,
    after: Option<Cursor>,
    with_total: bool,
) -> Result<BookPage> {
    state.library()?.read(|c| {
        queries::list_books(
            c,
            sort,
            &query,
            offset,
            limit.min(MAX_PAGE),
            after.as_ref(),
            with_total,
        )
    })
}

#[tauri::command]
pub async fn book_ids(
    state: State<'_, AppState>,
    sort: Sort,
    query: String,
    offset: u32,
    limit: u32,
) -> Result<Vec<i64>> {
    state
        .library()?
        .read(|c| queries::book_ids(c, sort, &query, offset, limit))
}

#[tauri::command]
pub async fn book_details(state: State<'_, AppState>, id: i64) -> Result<BookDetails> {
    state.library()?.read(|c| queries::book_details(c, id))
}

#[tauri::command]
pub async fn filter_tree(state: State<'_, AppState>) -> Result<Vec<FilterCategory>> {
    state.library()?.read(queries::filter_tree)
}

#[tauri::command]
pub async fn import_books(
    app: AppHandle,
    state: State<'_, AppState>,
    paths: Vec<PathBuf>,
) -> Result<u64> {
    let lib = state.library()?;
    state.import.start(app, lib, paths)
}

#[tauri::command]
pub fn cancel_import(state: State<'_, AppState>) {
    state.import.cancel();
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteResult {
    deleted: usize,
    /// Сколько папок не удалось переместить в Корзину (они остались на диске).
    trash_failed: usize,
}

#[tauri::command]
pub async fn delete_books(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<i64>,
) -> Result<DeleteResult> {
    if state.import.is_running() {
        return Err(Error::ImportRunning);
    }
    let lib = state.library()?;
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<DeleteResult> {
        let mut conn = lib.connect()?;
        let dirs = write::delete_books(&mut conn, &lib, &ids)?;
        let existing: Vec<&PathBuf> = dirs.iter().filter(|d| d.exists()).collect();
        let trash_failed = if existing.is_empty() || trash::delete_all(&existing).is_ok() {
            0
        } else {
            existing.len()
        };
        // Папки авторов, оставшиеся пустыми.
        for dir in &dirs {
            if let Some(parent) = dir.parent().filter(|p| *p != lib.root()) {
                let _ = fs::remove_dir(parent);
            }
        }
        Ok(DeleteResult {
            deleted: dirs.len(),
            trash_failed,
        })
    })
    .await
    .map_err(|e| Error::Other(e.to_string()))??;
    let _ = app.emit(EVENT_LIBRARY_CHANGED, ());
    Ok(result)
}

#[tauri::command]
pub async fn switch_library(
    app: AppHandle,
    state: State<'_, AppState>,
    path: PathBuf,
) -> Result<LibraryInfo> {
    state.switch_library(&path)?;
    let _ = app.emit(EVENT_LIBRARY_CHANGED, ());
    library_info_of(&state)
}

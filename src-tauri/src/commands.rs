//! Команды для интерфейса.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::error::{Error, Result};
use crate::formats::Format;
use crate::jobs::{Job, JobInfo};
use crate::library::catalog::{self, CatalogItem, Category};
use crate::library::check::{self, BookIssue, Fix};
use crate::library::convert;
use crate::library::custom::{self, ColumnDef, CustomColumn};
use crate::library::derived;
use crate::library::edit::{self, BookChanges, BulkChanges, EditResult};
use crate::library::export::{self, ExportOptions};
use crate::library::files;
use crate::library::merge;
use crate::library::moon;
use crate::library::paths::{self, FolderTemplate};
use crate::library::queries::FormatInfo;
use crate::library::queries::{self, BookDetails, BookPage, Cursor, FilterCategory, Sort};
use crate::library::replace::{self, ReplacePreview, ReplaceSpec};
use crate::library::searches::{self, NamedSearch, SearchKind};
use crate::library::sort::fold;
use crate::library::{Library, now, now_ms, write};
use crate::state::{AppState, EVENT_LIBRARY_CHANGED, EventReporter};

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
    /// Книг в библиотеке (в текущей виртуальной библиотеке, если она выбрана).
    total: i64,
    virtual_library: Option<String>,
    error: Option<ErrorInfo>,
}

fn library_info_of(state: &AppState) -> Result<LibraryInfo> {
    let (path, error) = state.library_status();
    let (total, virtual_library) = match state.library() {
        Ok(lib) => {
            let scope = lib.scoped("");
            (
                lib.read(|c| queries::count_matching(c, &scope))?,
                lib.virtual_library().map(|v| v.name),
            )
        }
        Err(_) => (0, None),
    };
    Ok(LibraryInfo {
        path: path.display().to_string(),
        total,
        virtual_library,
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
    crate::activity::touch();
    let lib = state.library()?;
    let query = lib.scoped(&query);
    lib.read(|c| {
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
    crate::activity::touch();
    let lib = state.library()?;
    let query = lib.scoped(&query);
    lib.read(|c| queries::book_ids(c, sort, &query, offset, limit))
}

#[tauri::command]
pub async fn book_details(state: State<'_, AppState>, id: i64) -> Result<BookDetails> {
    crate::activity::touch();
    state.library()?.read(|c| queries::book_details(c, id))
}

#[tauri::command]
pub async fn filter_tree(state: State<'_, AppState>) -> Result<Vec<FilterCategory>> {
    crate::activity::touch();
    let lib = state.library()?;
    let scope = lib.scoped("");
    lib.read(|c| queries::filter_tree(c, &scope))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchesInfo {
    saved: Vec<NamedSearch>,
    virtual_libraries: Vec<NamedSearch>,
    /// Текущая виртуальная библиотека.
    current: Option<String>,
}

/// Сохранённые поиски и виртуальные библиотеки.
#[tauri::command]
pub async fn searches(state: State<'_, AppState>) -> Result<SearchesInfo> {
    let lib = state.library()?;
    let (saved, virtual_libraries) = lib.read(|c| {
        Ok((
            searches::list(c, SearchKind::Saved)?,
            searches::list(c, SearchKind::Virtual)?,
        ))
    })?;
    Ok(SearchesInfo {
        saved,
        virtual_libraries,
        current: lib.virtual_library().map(|v| v.name),
    })
}

/// Сохраняет поиск или виртуальную библиотеку; `previous` — прежнее имя при переименовании.
#[tauri::command]
pub async fn save_search(
    app: AppHandle,
    state: State<'_, AppState>,
    kind: SearchKind,
    name: String,
    query: String,
    previous: Option<String>,
) -> Result<String> {
    let lib = state.library()?;
    let mut conn = lib.connect()?;
    let saved = searches::save(&mut conn, kind, &name, &query, previous.as_deref())?;
    // Переименовали текущую виртуальную библиотеку — выбор следует за ней.
    let current = lib.virtual_library().map(|v| v.name);
    if kind == SearchKind::Virtual
        && let (Some(previous), Some(current)) = (&previous, &current)
        && fold(previous) == fold(current)
    {
        searches::set_current_virtual(&conn, Some(&saved))?;
    }
    // Текущая виртуальная библиотека могла измениться (или ссылаться на изменённый поиск).
    lib.reload_virtual_library(&conn)?;
    let _ = app.emit(EVENT_LIBRARY_CHANGED, ());
    Ok(saved)
}

#[tauri::command]
pub async fn remove_search(
    app: AppHandle,
    state: State<'_, AppState>,
    kind: SearchKind,
    name: String,
) -> Result<()> {
    let lib = state.library()?;
    let conn = lib.connect()?;
    searches::remove(&conn, kind, &name)?;
    lib.reload_virtual_library(&conn)?;
    let _ = app.emit(EVENT_LIBRARY_CHANGED, ());
    Ok(())
}

/// Выбирает виртуальную библиотеку (None — все книги).
#[tauri::command]
pub async fn set_virtual_library(
    state: State<'_, AppState>,
    name: Option<String>,
) -> Result<LibraryInfo> {
    let lib = state.library()?;
    lib.set_virtual_library(&lib.connect()?, name.as_deref())?;
    library_info_of(&state)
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
        Ok(DeleteResult {
            deleted: dirs.len(),
            trash_failed: trash_book_dirs(&lib, &dirs),
        })
    })
    .await
    .map_err(|e| Error::Other(e.to_string()))??;
    let _ = app.emit(EVENT_LIBRARY_CHANGED, ());
    Ok(result)
}

/// Уносит папки удалённых книг в корзину и убирает опустевшие папки авторов.
/// Возвращает, сколько папок не удалось унести.
fn trash_book_dirs(lib: &Library, dirs: &[PathBuf]) -> usize {
    let existing: Vec<&PathBuf> = dirs.iter().filter(|d| d.exists()).collect();
    let failed = if existing.is_empty() || trash::delete_all(&existing).is_ok() {
        0
    } else {
        existing.len()
    };
    for dir in dirs {
        if let Some(parent) = dir.parent().filter(|p| *p != lib.root()) {
            let _ = fs::remove_dir(parent);
        }
    }
    failed
}

/// Запись в библиотеку в фоновом потоке; после неё интерфейс перечитывает данные.
async fn write_in_background<T: Send + 'static>(
    app: &AppHandle,
    state: &State<'_, AppState>,
    f: impl FnOnce(&Library) -> Result<T> + Send + 'static,
) -> Result<T> {
    let lib = state.library()?;
    let result = tauri::async_runtime::spawn_blocking(move || f(&lib))
        .await
        .map_err(|e| Error::Other(e.to_string()))??;
    let _ = app.emit(EVENT_LIBRARY_CHANGED, ());
    Ok(result)
}

#[tauri::command]
pub async fn update_book(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    changes: BookChanges,
) -> Result<EditResult> {
    write_in_background(&app, &state, move |lib| {
        edit::update_book(&mut lib.connect()?, lib, id, changes, now())
    })
    .await
}

/// Ставит задание в очередь фоновых заданий; возвращает его номер.
fn submit_job<T: Serialize>(
    app: &AppHandle,
    state: &AppState,
    kind: &'static str,
    work: impl FnOnce(&Library, &Job) -> Result<T> + Send + 'static,
) -> Result<u64> {
    let lib = state.library()?;
    // Задания, которые только читают: после них индекс сжимать незачем.
    let writes = !matches!(kind, "libraryCheck" | "export" | "exportCsv");
    state.jobs.submit(
        Arc::new(EventReporter(app.clone())),
        kind,
        Box::new(move |job| {
            let result = work(&lib, job);
            if writes {
                // Полнотекстовый индекс сожмёт фоновый поток (crate::backup) в паузе.
                let _ = lib.connect().and_then(|c| derived::mark_fragmented(&c));
            }
            serde_json::to_value(result?).map_err(|e| Error::Other(e.to_string()))
        }),
    )
}

#[tauri::command]
pub fn jobs(state: State<'_, AppState>) -> Vec<JobInfo> {
    let mut list = state.jobs.list();
    list.extend(state.device_jobs.list());
    list.sort_by_key(|j| j.id);
    list
}

#[tauri::command]
pub fn cancel_job(state: State<'_, AppState>, id: u64) {
    state.jobs.cancel(id);
    state.device_jobs.cancel(id);
}

/// Изменение нескольких книг — фоновым заданием (итог — EditResult).
#[tauri::command]
pub fn update_books(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<i64>,
    changes: BulkChanges,
) -> Result<u64> {
    submit_job(&app, &state, "bulkEdit", move |lib, job| {
        edit::update_books(
            &mut lib.connect()?,
            lib,
            &ids,
            changes,
            now(),
            &mut |done, total| {
                job.library_changed();
                job.progress(done, total)
            },
        )
    })
}

/// Преобразование книг в формат `format` (код: EPUB, FB2) — фоновым заданием (итог —
/// ConvertResult).
#[tauri::command]
pub fn convert_books(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<i64>,
    format: String,
) -> Result<u64> {
    let to = Format::from_code(&format).ok_or(Error::UnsupportedFormat)?;
    submit_job(&app, &state, "convert", move |lib, job| {
        convert::convert_books(
            lib,
            &ids,
            to,
            now(),
            &|| job.cancelled(),
            &mut |done, total| {
                job.library_changed();
                job.progress(done, total)
            },
        )
    })
}

/// Обложка из файла картинки; возвращает новую версию обложки.
#[tauri::command]
pub async fn set_cover(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    path: PathBuf,
) -> Result<i64> {
    write_in_background(&app, &state, move |lib| {
        let image = fs::read(&path)?;
        edit::set_cover(&lib.connect()?, lib, id, image, now_ms())
    })
    .await
}

#[tauri::command]
pub async fn remove_cover(app: AppHandle, state: State<'_, AppState>, id: i64) -> Result<()> {
    write_in_background(&app, &state, move |lib| {
        edit::remove_cover(&lib.connect()?, lib, id)
    })
    .await
}

#[tauri::command]
pub async fn switch_library(
    app: AppHandle,
    state: State<'_, AppState>,
    path: PathBuf,
) -> Result<LibraryInfo> {
    state.switch_library(&path)?;
    crate::reader::close_all(&app);
    let _ = app.emit(EVENT_LIBRARY_CHANGED, ());
    library_info_of(&state)
}

/// Значения справочника (авторы, серии, теги, издатели) с числом книг — по всей библиотеке.
#[tauri::command]
pub async fn catalog_items(
    state: State<'_, AppState>,
    category: Category,
) -> Result<Vec<CatalogItem>> {
    crate::activity::touch();
    state.library()?.read(|c| catalog::items(c, category))
}

/// Переименование (или объединение) значения справочника — фоновым заданием.
#[tauri::command]
pub fn rename_catalog_item(
    app: AppHandle,
    state: State<'_, AppState>,
    category: Category,
    from: String,
    to: String,
) -> Result<u64> {
    submit_job(&app, &state, "catalogRename", move |lib, job| {
        catalog::rename(
            &mut lib.connect()?,
            lib,
            category,
            &from,
            &to,
            now(),
            &mut |done, total| {
                job.library_changed();
                job.progress(done, total)
            },
        )
    })
}

/// Удаление значения справочника из всех книг — фоновым заданием (итог — число книг).
#[tauri::command]
pub fn remove_catalog_item(
    app: AppHandle,
    state: State<'_, AppState>,
    category: Category,
    name: String,
) -> Result<u64> {
    submit_job(&app, &state, "catalogRemove", move |lib, _| {
        catalog::remove(&mut lib.connect()?, lib, category, &name, now())
    })
}

/// Статусы и полки выделенных книг (меню книги).
#[tauri::command]
pub async fn book_marks(
    state: State<'_, AppState>,
    ids: Vec<i64>,
) -> Result<crate::library::shelves::Marks> {
    state
        .library()?
        .read(|c| crate::library::shelves::marks(c, &ids))
}

/// Новая полка (такая уже есть — она); возвращает имя, как оно записано.
#[tauri::command]
pub async fn create_shelf(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<String> {
    write_in_background(&app, &state, move |lib| {
        crate::library::shelves::create(&lib.connect()?, &name)
    })
    .await
}

#[tauri::command]
pub async fn set_author_sort(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    sort: String,
) -> Result<usize> {
    write_in_background(&app, &state, move |lib| {
        catalog::set_author_sort(&mut lib.connect()?, &name, &sort)
    })
    .await
}

/// Свои столбцы.
#[tauri::command]
pub async fn custom_columns(state: State<'_, AppState>) -> Result<Vec<CustomColumn>> {
    state.library()?.read(custom::list)
}

#[tauri::command]
pub async fn create_custom_column(
    app: AppHandle,
    state: State<'_, AppState>,
    def: ColumnDef,
) -> Result<CustomColumn> {
    write_in_background(&app, &state, move |lib| {
        custom::create(&mut lib.connect()?, &def)
    })
    .await
}

/// Меняет заголовок столбца и значения перечисления.
#[tauri::command]
pub async fn update_custom_column(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    name: String,
    values: Vec<String>,
) -> Result<CustomColumn> {
    write_in_background(&app, &state, move |lib| {
        custom::update(&lib.connect()?, id, &name, &values)
    })
    .await
}

#[tauri::command]
pub async fn remove_custom_column(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
) -> Result<()> {
    write_in_background(&app, &state, move |lib| custom::remove(&lib.connect()?, id)).await
}

/// Поиск и замена: было и станет у первых книг.
#[tauri::command]
pub async fn replace_preview(
    state: State<'_, AppState>,
    ids: Vec<i64>,
    spec: ReplaceSpec,
) -> Result<Vec<ReplacePreview>> {
    state.library()?.read(|c| replace::preview(c, &ids, &spec))
}

/// Поиск и замена в книгах — фоновым заданием (итог — EditResult).
#[tauri::command]
pub fn replace_in_books(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<i64>,
    spec: ReplaceSpec,
) -> Result<u64> {
    submit_job(&app, &state, "bulkReplace", move |lib, job| {
        replace::apply(
            &mut lib.connect()?,
            lib,
            &ids,
            &spec,
            now(),
            &mut |done, total| {
                job.library_changed();
                job.progress(done, total)
            },
        )
    })
}

/// Добавляет файл книге (такой формат уже есть — заменяет).
#[tauri::command]
pub async fn add_format(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    path: PathBuf,
) -> Result<FormatInfo> {
    write_in_background(&app, &state, move |lib| {
        files::add_format(&mut lib.connect()?, lib, id, &path, now(), now_ms())
    })
    .await
}

/// Убирает формат книги; файл — в корзину.
#[tauri::command]
pub async fn remove_format(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    format: String,
) -> Result<()> {
    write_in_background(&app, &state, move |lib| {
        let file = files::remove_format(&mut lib.connect()?, lib, id, &format, now())?;
        if file.exists() && trash::delete(&file).is_err() {
            fs::remove_file(&file)?;
        }
        Ok(())
    })
    .await
}

/// Обложка из файлов книги.
#[tauri::command]
pub async fn cover_from_book(app: AppHandle, state: State<'_, AppState>, id: i64) -> Result<i64> {
    write_in_background(&app, &state, move |lib| {
        files::cover_from_book(&lib.connect()?, lib, id, now_ms())
    })
    .await
}

/// Обрезает однотонные поля обложки; null — полей нет.
#[tauri::command]
pub async fn trim_cover(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
) -> Result<Option<i64>> {
    write_in_background(&app, &state, move |lib| {
        files::trim_cover(&lib.connect()?, lib, id, now_ms())
    })
    .await
}

/// Обложка из картинки, переданной байтами (вставка из буфера обмена, созданная обложка);
/// id книги — в заголовке `book-id`.
#[tauri::command]
pub async fn set_cover_bytes(
    app: AppHandle,
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> Result<i64> {
    let id: i64 = request
        .headers()
        .get("book-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| Error::InvalidInput("book-id".into()))?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(Error::InvalidInput("body".into()));
    };
    let bytes = bytes.clone();
    write_in_background(&app, &state, move |lib| {
        edit::set_cover(&lib.connect()?, lib, id, bytes, now_ms())
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeResult {
    /// Сколько книг влилось в первую.
    merged: usize,
    /// Сколько форматов перешло.
    formats: usize,
    trash_failed: usize,
}

/// Объединяет книги `others` в `target` (остальные удаляются, папки — в корзину).
/// Обложка из поиска в интернете (crate::online) становится обложкой книги; ответ — версия обложки.
#[tauri::command]
pub async fn online_cover_apply(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    search: u64,
    key: u32,
) -> Result<i64> {
    let handle = app.clone();
    let image = tauri::async_runtime::spawn_blocking(move || {
        handle.state::<AppState>().online.cover(search, key)
    })
    .await
    .map_err(|e| Error::Other(e.to_string()))??;
    let bytes = image.bytes.clone();
    write_in_background(&app, &state, move |lib| {
        edit::set_cover(&lib.connect()?, lib, id, bytes, now_ms())
    })
    .await
}

#[tauri::command]
pub async fn merge_books(
    app: AppHandle,
    state: State<'_, AppState>,
    target: i64,
    others: Vec<i64>,
) -> Result<MergeResult> {
    if state.import.is_running() {
        return Err(Error::ImportRunning);
    }
    write_in_background(&app, &state, move |lib| {
        let merged =
            merge::merge_books(&mut lib.connect()?, lib, target, &others, now(), now_ms())?;
        Ok(MergeResult {
            merged: merged.removed.len(),
            formats: merged.formats,
            trash_failed: trash_book_dirs(lib, &merged.removed),
        })
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderTemplateInfo {
    template: String,
    default: &'static str,
    fields: [&'static str; 9],
}

/// Шаблон папок книг текущей библиотеки.
#[tauri::command]
pub async fn folder_template(state: State<'_, AppState>) -> Result<FolderTemplateInfo> {
    Ok(FolderTemplateInfo {
        template: state.library()?.folder_template().as_str().to_string(),
        default: paths::DEFAULT_TEMPLATE,
        fields: paths::TEMPLATE_FIELDS,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelocateResult {
    /// Сколько книг не перенесено (файлы заняты другой программой).
    not_moved: usize,
}

/// Новый шаблон папок: все книги переносятся фоновым заданием.
#[tauri::command]
pub fn set_folder_template(
    app: AppHandle,
    state: State<'_, AppState>,
    template: String,
) -> Result<u64> {
    let template = FolderTemplate::parse(&template)?;
    submit_job(&app, &state, "relocateAll", move |lib, job| {
        let mut conn = lib.connect()?;
        lib.set_folder_template(&conn, template)?;
        let ids: Vec<i64> = conn
            .prepare("SELECT id FROM books ORDER BY id")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let not_moved = edit::relocate_books(&mut conn, lib, &ids, &mut |done, total| {
            job.library_changed();
            job.progress(done, total)
        })?;
        Ok(RelocateResult { not_moved })
    })
}

/// Проверка библиотеки — фоновым заданием (итог — CheckReport).
#[tauri::command]
pub fn check_library(app: AppHandle, state: State<'_, AppState>) -> Result<u64> {
    submit_job(&app, &state, "libraryCheck", move |lib, job| {
        check::check(&lib.connect()?, lib, &mut |done, total| {
            job.progress(done, total)
        })
    })
}

/// Исправляет записи отчёта проверки.
#[tauri::command]
pub async fn fix_library(
    app: AppHandle,
    state: State<'_, AppState>,
    what: Fix,
    issues: Vec<BookIssue>,
) -> Result<usize> {
    write_in_background(&app, &state, move |lib| {
        check::fix(&mut lib.connect()?, lib, what, &issues)
    })
    .await
}

/// Лишние файлы и папки из отчёта проверки — в корзину. Возвращает, сколько не удалось.
#[tauri::command]
pub async fn trash_extra(
    app: AppHandle,
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<usize> {
    write_in_background(&app, &state, move |lib| {
        let mut failed = 0;
        for relative in &paths {
            let path = check::extra_path(lib, relative)?;
            if path.exists() && trash::delete(&path).is_err() {
                failed += 1;
            }
        }
        Ok(failed)
    })
    .await
}

/// Экспорт файлов книг в папку по шаблону — фоновым заданием (итог — ExportResult).
#[tauri::command]
pub fn export_books(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<i64>,
    options: ExportOptions,
) -> Result<u64> {
    submit_job(&app, &state, "export", move |lib, job| {
        export::export_files(&lib.connect()?, lib, &ids, &options, &mut |done, total| {
            job.progress(done, total)
        })
    })
}

/// Таблица CSV по книгам — фоновым заданием (итог — число книг).
#[tauri::command]
pub fn export_csv(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<i64>,
    path: PathBuf,
    labels: Option<export::CsvLabels>,
) -> Result<u64> {
    let labels = labels.unwrap_or_default();
    submit_job(&app, &state, "exportCsv", move |lib, job| {
        export::export_csv(&lib.connect()?, &ids, &path, &labels, &mut |done, total| {
            job.progress(done, total)
        })
    })
}

/// Что перенесётся из резервной копии MoonReader (ничего не меняет).
#[tauri::command]
pub async fn moon_preview(state: State<'_, AppState>, path: PathBuf) -> Result<moon::Preview> {
    let lib = state.library()?;
    tauri::async_runtime::spawn_blocking(move || {
        let backup = moon::Backup::read(&path)?;
        moon::preview(&lib.connect()?, &backup)
    })
    .await
    .map_err(|e| Error::Other(e.to_string()))?
}

/// Переносит из резервной копии MoonReader позиции, закладки, выделения и статистику чтения.
#[tauri::command]
pub async fn moon_import(
    app: AppHandle,
    state: State<'_, AppState>,
    path: PathBuf,
) -> Result<moon::Summary> {
    let summary = write_in_background(&app, &state, move |lib| {
        let backup = moon::Backup::read(&path)?;
        moon::apply(&mut lib.connect()?, &backup, now())
    })
    .await?;
    // Панель подробностей и окно статистики перечитывают чтение.
    let _ = app.emit(crate::reader::EVENT_READING_CHANGED, Option::<i64>::None);
    Ok(summary)
}

/// Статистика чтения с `from` (секунды Unix; None — за всё время).
#[tauri::command]
pub async fn reading_stats(
    state: State<'_, AppState>,
    from: Option<i64>,
) -> Result<crate::library::reading::ReadingStats> {
    state
        .library()?
        .read(|c| crate::library::reading::stats(c, from.unwrap_or(0), now()))
}

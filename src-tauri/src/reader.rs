//! Окна читалки: одно окно на книгу и формат.
//!
//! Окно создаётся скрытым и показывается командой `reader_ready`, когда страница уже отрисована
//! на сохранённой позиции. Позиция чтения, закладки и выделения хранятся в базе библиотеки; команды
//! проверяют id библиотеки, чтобы после её смены окно не писало в чужую базу.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::window::Color;
use tauri::{
    AppHandle, Emitter, Manager, Runtime, State, Theme, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, Window, WindowEvent,
};

use crate::book_files::{self, ArchiveEntry, Source, SplitEntry};
use crate::config::WindowSize;
use crate::error::{Error, Result};
use crate::formats::Format;
use crate::formats::fb2_html::Manifest;
use crate::library::reading::{
    self, Bookmark, FoundPlace, Highlight, HighlightChanges, NewBookmark, NewHighlight, Progress,
    ReadingSpeed, SavedSession, SessionData,
};
use crate::library::shelves::{self, ReadStatus};
use crate::library::{Library, now};
use crate::open_with;
use crate::state::{AppState, EVENT_LIBRARY_CHANGED};

const LABEL_PREFIX: &str = "reader-";
const MAIN_WINDOW: &str = "main";
/// Если фронтенд так и не сообщил о готовности (ошибка в JS), окно показывается через этот срок.
const SHOW_FALLBACK: Duration = Duration::from_secs(4);
const MIN_SIZE: (f64, f64) = (420.0, 360.0);
/// Окно по умолчанию: ширина в логических пикселях и доля высоты рабочей области экрана.
const DEFAULT_WIDTH: f64 = 900.0;
const DEFAULT_HEIGHT_SHARE: f64 = 0.92;
/// Примерная высота заголовка окна: inner_size задаёт только клиентскую часть.
const TITLE_BAR: f64 = 32.0;
/// Замер открытия (scripts/bench-reader.mjs): в stdout печатается момент готовности окна.
const BENCH_ENV: &str = "BURMA_BENCH_READER";

/// Начало open_reader и время клика в мс от эпохи.
type Opening = (Instant, Option<f64>);

/// Окна, которые сейчас открываются, по меткам.
static OPENING: Mutex<Option<HashMap<String, Opening>>> = Mutex::new(None);
/// Последний размер окна читалки; сохраняется в настройки, когда окно закрывают.
static LAST_SIZE: Mutex<Option<WindowSize>> = Mutex::new(None);

pub fn is_reader(label: &str) -> bool {
    label.starts_with(LABEL_PREFIX)
}

fn label_for(id: i64, format: Format) -> String {
    format!("{LABEL_PREFIX}{id}-{}", format.code().to_ascii_lowercase())
}

/// Открывает книгу в окне читалки (или показывает уже открытое окно этой книги).
/// `format` — код формата; если не задан, выбирается сам (см. reading::choose_format).
/// `requested_at` — момент клика в интерфейсе (мс от эпохи), только для замеров.
#[tauri::command]
pub async fn open_reader(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    format: Option<String>,
    requested_at: Option<f64>,
) -> Result<()> {
    let lib = state.library()?;
    open_book(&app, &lib, id, format.as_deref(), requested_at).map(|_| ())
}

/// Окно книги библиотеки; возвращает его метку.
pub fn open_book(
    app: &AppHandle,
    lib: &Library,
    id: i64,
    format: Option<&str>,
    requested_at: Option<f64>,
) -> Result<String> {
    let started = Instant::now();
    let (format, title, authors) = lib.read(|c| {
        let format = reading::choose_format(c, id, format)?;
        let (title, authors) = reading::title(c, id)?;
        Ok((format, title, authors))
    })?;
    let url = format!(
        "reader.html?library={}&id={id}&format={}",
        lib.id(),
        format.code()
    );
    open_window(
        app,
        label_for(id, format),
        &window_title(&title, &authors),
        url,
        (started, requested_at),
    )
}

/// Окно файла, открытого без импорта (crate::open_with); возвращает его метку.
pub fn open_external(app: &AppHandle, id: i64, book: &open_with::External) -> Result<String> {
    let label = format!(
        "{LABEL_PREFIX}x{id}-{}",
        book.format.code().to_ascii_lowercase()
    );
    let url = format!(
        "reader.html?library={}&id={id}&format={}",
        open_with::LIBRARY,
        book.format.code()
    );
    let title = window_title(&book.title, &book.authors);
    open_window(app, label, &title, url, (Instant::now(), None))
}

fn open_window(
    app: &AppHandle,
    label: String,
    title: &str,
    url: String,
    opening: Opening,
) -> Result<String> {
    if let Some(window) = app.get_webview_window(&label) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(label);
    }
    {
        let mut pending = lock(&OPENING);
        let pending = pending.get_or_insert_with(HashMap::new);
        // Двойной щелчок и Enter подряд: окно уже создаётся.
        if pending.contains_key(&label) {
            return Ok(label);
        }
        pending.insert(label.clone(), opening);
    }

    let saved = app.state::<AppState>().settings().reader_window;
    let place = placement(app, saved);
    let size = WindowSize {
        width: place.width,
        height: place.height,
        maximized: saved.is_some_and(|s| s.maximized),
    };
    *lock(&LAST_SIZE) = Some(size);
    let built = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .title(title)
        .inner_size(place.width, place.height)
        .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
        .position(place.x, place.y)
        .maximized(size.maximized)
        .visible(false)
        .build();
    match built {
        Ok(window) => {
            crate::context_menu::limit(&window);
            spawn_show_fallback(window);
            Ok(label)
        }
        Err(e) => {
            if let Some(pending) = lock(&OPENING).as_mut() {
                pending.remove(&label);
            }
            Err(Error::Other(e.to_string()))
        }
    }
}

/// Книгу из окна без импорта добавили в библиотеку: открывается окно книги библиотеки, а это
/// закрывается, когда новое показано (не дольше SHOW_FALLBACK).
#[tauri::command]
pub async fn replace_reader(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, AppState>,
    id: i64,
    format: String,
) -> Result<()> {
    let lib = state.library()?;
    let label = open_book(&app, &lib, id, Some(&format), None)?;
    std::thread::spawn(move || {
        let started = Instant::now();
        while started.elapsed() < SHOW_FALLBACK {
            let shown = app
                .get_webview_window(&label)
                .is_some_and(|w| w.is_visible().unwrap_or(false));
            if shown {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let _ = window.destroy();
    });
    Ok(())
}

/// Цвета окна под тему читалки: заголовок окна и фон (виден при изменении размера).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderLook {
    dark: bool,
    background: [u8; 3],
}

fn apply_look(window: &WebviewWindow, look: ReaderLook) {
    let _ = window.set_theme(Some(if look.dark { Theme::Dark } else { Theme::Light }));
    let [r, g, b] = look.background;
    let _ = window.set_background_color(Some(Color(r, g, b, 0xff)));
}

/// Страница отрисована: окно читалки показывается. Возвращает мс с начала open_reader.
#[tauri::command]
pub fn reader_ready(window: WebviewWindow, look: ReaderLook) -> Result<f64, String> {
    apply_look(&window, look);
    if !window.is_visible().unwrap_or(false) {
        window.show().map_err(|e| e.to_string())?;
        window.set_focus().map_err(|e| e.to_string())?;
    }
    let opened = lock(&OPENING)
        .as_mut()
        .and_then(|m| m.remove(window.label()));
    let open_ms = opened.map_or(0.0, |(t, _)| t.elapsed().as_secs_f64() * 1000.0);
    if std::env::var_os(BENCH_ENV).is_some() {
        let now_ms = epoch_ms();
        let total_ms = opened.and_then(|(_, r)| r).map_or(open_ms, |r| now_ms - r);
        println!(
            "BURMA_READER_READY label={} total_ms={total_ms:.1} open_ms={open_ms:.1} epoch_ms={now_ms:.0}",
            window.label()
        );
    }
    Ok(open_ms)
}

/// Тема читалки изменилась.
#[tauri::command]
pub fn set_reader_look(window: WebviewWindow, look: ReaderLook) {
    apply_look(&window, look);
}

/// Всё, что нужно читалке для открытия книги.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderBook {
    pub library: String,
    pub id: i64,
    pub title: String,
    pub authors: Vec<String>,
    pub format: &'static str,
    /// Размер файла на диске (PDF читается кусками и должен знать его заранее).
    pub size: u64,
    /// Файлы архива EPUB, у CBZ — страницы по порядку (для остальных форматов пусто).
    pub entries: Vec<ArchiveEntry>,
    /// Большие файлы XHTML книги EPUB, которые читалка берёт частями.
    pub splits: Vec<SplitEntry>,
    /// Разделы и оглавление книги FB2 (FB2.ZIP), переведённой ядром в XHTML.
    pub fb2: Option<Manifest>,
    pub progress: Option<Progress>,
    pub bookmarks: Vec<Bookmark>,
    pub highlights: Vec<Highlight>,
    /// Скорость чтения (для оставшегося времени до конца главы и книги).
    pub speed: ReadingSpeed,
}

/// Данные книги для читалки (без файлов: их окно берёт по протоколу book://).
pub fn load_reader_book(lib: &Library, id: i64, format: Format) -> Result<ReaderBook> {
    let ((title, authors), file, progress, (bookmarks, highlights), speed) = lib.read(|c| {
        Ok((
            reading::title(c, id)?,
            reading::format_file(c, id, format)?,
            reading::progress(c, id, format)?,
            (
                reading::bookmarks(c, id, format)?,
                reading::highlights(c, id, format)?,
            ),
            reading::speed(c, id, format, now())?,
        ))
    })?;
    let file = file.ok_or(Error::NotFound)?;
    let path = lib.book_dir(&file.dir).join(&file.file_name);
    let contents = contents(Source::Library(lib), id, format, &path)?;
    Ok(ReaderBook {
        library: lib.id().to_string(),
        id,
        title,
        authors,
        format: format.code(),
        size: contents.size,
        entries: contents.entries,
        splits: contents.splits,
        fb2: contents.fb2,
        progress,
        bookmarks,
        highlights,
        speed,
    })
}

/// Файл, открытый без импорта: позиции и выделений нет, скорость чтения — общая по библиотеке.
fn load_external_book(lib: Option<&Library>, id: i64, format: Format) -> Result<ReaderBook> {
    let book = open_with::get(id)?;
    if book.format != format {
        return Err(Error::NotFound);
    }
    let speed = match lib {
        Some(lib) => lib.read(|c| reading::speed(c, 0, format, now()))?,
        None => ReadingSpeed::default(),
    };
    let contents = contents(Source::External, id, format, &book.path)?;
    Ok(ReaderBook {
        library: open_with::LIBRARY.to_string(),
        id,
        title: book.title.clone(),
        authors: book.authors.clone(),
        format: format.code(),
        size: contents.size,
        entries: contents.entries,
        splits: contents.splits,
        fb2: contents.fb2,
        progress: None,
        bookmarks: Vec::new(),
        highlights: Vec::new(),
        speed,
    })
}

struct Contents {
    size: u64,
    entries: Vec<ArchiveEntry>,
    splits: Vec<SplitEntry>,
    fb2: Option<Manifest>,
}

/// Устройство файла книги: файлы архива, большие файлы XHTML, разделы FB2.
fn contents(src: Source<'_>, id: i64, format: Format, path: &Path) -> Result<Contents> {
    let size = std::fs::metadata(path)?.len();
    let entries = match format {
        Format::Epub => book_files::epub_entries(path)?,
        Format::Cbz => book_files::cbz_pages(path)?,
        _ => Vec::new(),
    };
    let splits = if format == Format::Epub {
        book_files::epub_splits(src, id, &entries)?.entries()
    } else {
        Vec::new()
    };
    let fb2 = if matches!(format, Format::Fb2 | Format::Fbz) {
        Some(book_files::fb2_book(src, id, format)?.manifest.clone())
    } else {
        None
    };
    Ok(Contents {
        size,
        entries,
        splits,
        fb2,
    })
}

#[tauri::command]
pub async fn reader_book(
    state: State<'_, AppState>,
    library: String,
    id: i64,
    format: String,
) -> Result<ReaderBook> {
    let format = parse_format(&format)?;
    if library == open_with::LIBRARY {
        let lib = state.ready_library();
        return blocking(move || load_external_book(lib.as_deref(), id, format)).await;
    }
    let lib = library_for(&state, &library)?;
    blocking(move || load_reader_book(&lib, id, format)).await
}

#[tauri::command]
pub async fn save_reading_progress(
    state: State<'_, AppState>,
    library: String,
    id: i64,
    format: String,
    position: String,
    percent: f64,
    moon: Option<String>,
) -> Result<()> {
    let lib = library_for(&state, &library)?;
    let format = parse_format(&format)?;
    blocking(move || {
        reading::save_progress_moon(
            &lib.connect()?,
            id,
            format,
            &position,
            percent,
            moon.as_deref(),
            now(),
        )
    })
    .await
}

/// Событие главному окну: чтение книги изменилось (панель подробностей перечитывает его).
pub const EVENT_READING_CHANGED: &str = "reading-changed";

/// Сохраняет сессию чтения (новую или продолжение); возвращает её номер и смену статуса чтения
/// (читалка показывает «Отмечена как прочитанная» с отменой).
#[tauri::command]
pub async fn save_reading_session(
    app: AppHandle,
    state: State<'_, AppState>,
    library: String,
    id: i64,
    format: String,
    session: SessionData,
) -> Result<SavedSession> {
    let lib = library_for(&state, &library)?;
    let format = parse_format(&format)?;
    let saved =
        blocking(move || reading::save_session_and_status(&lib.connect()?, id, format, &session))
            .await?;
    if saved.status.is_some() {
        let _ = app.emit_to(MAIN_WINDOW, EVENT_LIBRARY_CHANGED, ());
    }
    let _ = app.emit_to(MAIN_WINDOW, EVENT_READING_CHANGED, id);
    Ok(saved)
}

/// Статус чтения книги из читалки (отмена автоматической смены).
#[tauri::command]
pub async fn set_reading_status(
    app: AppHandle,
    state: State<'_, AppState>,
    library: String,
    id: i64,
    status: ReadStatus,
) -> Result<()> {
    let lib = library_for(&state, &library)?;
    let changed = blocking(move || shelves::set_status(&lib.connect()?, id, status, now())).await?;
    if changed {
        let _ = app.emit_to(MAIN_WINDOW, EVENT_LIBRARY_CHANGED, ());
        let _ = app.emit_to(MAIN_WINDOW, EVENT_READING_CHANGED, id);
    }
    Ok(())
}

#[tauri::command]
pub async fn add_bookmark(
    state: State<'_, AppState>,
    library: String,
    id: i64,
    format: String,
    bookmark: NewBookmark,
) -> Result<Bookmark> {
    let lib = library_for(&state, &library)?;
    let format = parse_format(&format)?;
    blocking(move || reading::add_bookmark(&lib.connect()?, id, format, &bookmark, now())).await
}

#[tauri::command]
pub async fn remove_bookmark(
    state: State<'_, AppState>,
    library: String,
    bookmark: i64,
) -> Result<()> {
    let lib = library_for(&state, &library)?;
    blocking(move || reading::remove_bookmark(&lib.connect()?, bookmark).map(|_| ())).await
}

#[tauri::command]
pub async fn add_highlight(
    state: State<'_, AppState>,
    library: String,
    id: i64,
    format: String,
    highlight: NewHighlight,
) -> Result<Highlight> {
    let lib = library_for(&state, &library)?;
    let format = parse_format(&format)?;
    blocking(move || reading::add_highlight(&lib.connect()?, id, format, &highlight, now())).await
}

/// Места выделений и закладок, перенесённых из MoonReader, которые читалка нашла по тексту.
#[tauri::command]
pub async fn resolve_imported(
    state: State<'_, AppState>,
    library: String,
    id: i64,
    places: Vec<FoundPlace>,
) -> Result<usize> {
    let lib = library_for(&state, &library)?;
    blocking(move || reading::resolve_imported(&mut lib.connect()?, id, &places)).await
}

#[tauri::command]
pub async fn update_highlight(
    state: State<'_, AppState>,
    library: String,
    highlight: i64,
    changes: HighlightChanges,
) -> Result<Highlight> {
    let lib = library_for(&state, &library)?;
    blocking(move || reading::update_highlight(&lib.connect()?, highlight, &changes, now())).await
}

#[tauri::command]
pub async fn remove_highlight(
    state: State<'_, AppState>,
    library: String,
    highlight: i64,
) -> Result<()> {
    let lib = library_for(&state, &library)?;
    blocking(move || reading::remove_highlight(&lib.connect()?, highlight).map(|_| ())).await
}

/// Сохраняет выделения книги в Markdown (текст готовит читалка). Файл выбирают в окне сохранения
/// ядра, а не читалки: окно книги не может записать файл без спроса. None — сохранение отменили.
#[tauri::command]
pub async fn export_highlights(
    window: WebviewWindow,
    file_name: String,
    text: String,
) -> Result<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let name = format!(
        "{}.md",
        crate::library::paths::sanitize(&file_name, 120, "highlights")
    );
    blocking(move || {
        let Some(path) = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_file_name(name)
            .add_filter("Markdown", &["md"])
            .blocking_save_file()
        else {
            return Ok(None);
        };
        let path = path.into_path().map_err(|e| Error::Other(e.to_string()))?;
        std::fs::write(&path, text)?;
        Ok(Some(path.display().to_string()))
    })
    .await
}

/// Файл для картинки (страница PDF или CBZ, картинка из книги), выбранный в окне сохранения, — по
/// окнам читалки. Путь не приходит из страницы: save_image пишет только сюда.
static IMAGE_PATHS: Mutex<Option<HashMap<String, PathBuf>>> = Mutex::new(None);
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Окно сохранения картинки PNG; false — сохранение отменили. Картинку читалка тем временем рисует
/// и передаёт потом в save_image.
#[tauri::command]
pub async fn choose_image_path(window: WebviewWindow, file_name: String) -> Result<bool> {
    use tauri_plugin_dialog::DialogExt;
    let name = format!(
        "{}.png",
        crate::library::paths::sanitize(&file_name, 120, "page")
    );
    blocking(move || {
        let chosen = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_file_name(name)
            .add_filter("PNG", &["png"])
            .blocking_save_file()
            .map(|path| path.into_path().map_err(|e| Error::Other(e.to_string())))
            .transpose()?;
        let mut paths = lock(&IMAGE_PATHS);
        let paths = paths.get_or_insert_with(HashMap::new);
        let label = window.label().to_string();
        Ok(match chosen {
            Some(path) => {
                paths.insert(label, path);
                true
            }
            None => {
                paths.remove(&label);
                false
            }
        })
    })
    .await
}

/// Записывает картинку PNG (тело запроса — её байты) в файл, выбранный в choose_image_path; путь файла.
#[tauri::command]
pub async fn save_image(window: WebviewWindow, request: tauri::ipc::Request<'_>) -> Result<String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(Error::Other("PNG bytes expected".into()));
    };
    if !bytes.starts_with(PNG_SIGNATURE) {
        return Err(Error::Other("not a PNG image".into()));
    }
    let path = lock(&IMAGE_PATHS)
        .as_mut()
        .and_then(|paths| paths.remove(window.label()))
        .ok_or_else(|| Error::Other("no file chosen".into()))?;
    let bytes = bytes.clone();
    blocking(move || {
        std::fs::write(&path, bytes)?;
        Ok(path.display().to_string())
    })
    .await
}

/// Закрывает все окна читалки (после смены библиотеки их книги недоступны).
pub fn close_all<R: Runtime>(app: &AppHandle<R>) {
    for (label, window) in app.webview_windows() {
        if is_reader(&label) {
            let _ = window.destroy();
        }
    }
}

/// События окон: запоминаем размер окна читалки и сохраняем его, когда окно закрывают.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if !is_reader(window.label()) {
        return;
    }
    match event {
        WindowEvent::Resized(_) => remember_size(window),
        WindowEvent::Destroyed => {
            // Окно закрыли, не дождавшись показа: его можно открыть снова.
            if let Some(opening) = lock(&OPENING).as_mut() {
                opening.remove(window.label());
            }
            let size = *lock(&LAST_SIZE);
            if let Some(size) = size {
                let _ = window
                    .app_handle()
                    .state::<AppState>()
                    .update_settings(|s| s.reader_window = Some(size));
            }
            // Закрыто последнее окно читалки: разобранные книги больше не нужны.
            let others = window
                .app_handle()
                .webview_windows()
                .keys()
                .any(|label| is_reader(label) && label != window.label());
            if !others {
                book_files::clear_caches();
                window
                    .app_handle()
                    .state::<AppState>()
                    .dictionaries
                    .release();
            }
        }
        _ => {}
    }
}

fn remember_size<R: Runtime>(window: &Window<R>) {
    if !window.is_visible().unwrap_or(false)
        || window.is_minimized().unwrap_or(true)
        || window.is_fullscreen().unwrap_or(true)
    {
        return;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    let mut last = lock(&LAST_SIZE);
    if maximized {
        if let Some(size) = last.as_mut() {
            size.maximized = true;
        }
        return;
    }
    let (Ok(size), Ok(scale)) = (window.inner_size(), window.scale_factor()) else {
        return;
    };
    *last = Some(WindowSize {
        width: f64::from(size.width) / scale,
        height: f64::from(size.height) / scale,
        maximized: false,
    });
}

struct Placement {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// Размер (сохранённый или по умолчанию), вписанный в рабочую область экрана главного окна,
/// и положение по центру этого экрана. Всё в логических пикселях.
fn placement<R: Runtime>(app: &AppHandle<R>, saved: Option<WindowSize>) -> Placement {
    let monitor = app
        .get_webview_window(MAIN_WINDOW)
        .and_then(|w| w.current_monitor().ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let (ax, ay, aw, ah) = monitor.map_or((0.0, 0.0, 1280.0, 800.0), |m| {
        let scale = m.scale_factor();
        let area = m.work_area();
        (
            f64::from(area.position.x) / scale,
            f64::from(area.position.y) / scale,
            f64::from(area.size.width) / scale,
            f64::from(area.size.height) / scale,
        )
    });
    let (width, height) = saved.map_or(
        (DEFAULT_WIDTH, ah * DEFAULT_HEIGHT_SHARE - TITLE_BAR),
        |s| (s.width, s.height),
    );
    let width = width.min(aw).max(MIN_SIZE.0);
    let height = height.min(ah - TITLE_BAR).max(MIN_SIZE.1);
    Placement {
        x: ax + ((aw - width) / 2.0).max(0.0),
        y: ay + ((ah - height - TITLE_BAR) / 2.0).max(0.0),
        width,
        height,
    }
}

fn window_title(title: &str, authors: &[String]) -> String {
    if authors.is_empty() {
        title.to_string()
    } else {
        format!("{title} — {}", authors.join(", "))
    }
}

fn spawn_show_fallback(window: WebviewWindow) {
    std::thread::spawn(move || {
        std::thread::sleep(SHOW_FALLBACK);
        if !window.is_visible().unwrap_or(true) {
            let _ = window.show();
            let _ = window.set_focus();
        }
    });
}

/// Открытая библиотека, если это та, из которой открыта книга.
fn library_for(state: &AppState, library: &str) -> Result<std::sync::Arc<Library>> {
    let lib = state.library()?;
    if lib.id() == library {
        Ok(lib)
    } else {
        Err(Error::LibraryUnavailable("the library was switched".into()))
    }
}

fn parse_format(code: &str) -> Result<Format> {
    Format::from_code(code).ok_or(Error::UnsupportedFormat)
}

/// Работа с диском и базой — в отдельном потоке, не в потоках async-команд.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| Error::Other(e.to_string()))?
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn epoch_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

/// Семейства шрифтов Windows для настроек читалки (DirectWrite; в пуле потоков, не в потоке окна).
#[tauri::command]
pub async fn system_fonts() -> Vec<String> {
    tauri::async_runtime::spawn_blocking(crate::fonts::system_families)
        .await
        .unwrap_or_default()
}

//! «Открыть с помощью»: книга из Проводника — аргумент запуска или второй запуск программы
//! (tauri-plugin-single-instance передаёт его аргументы уже открытой).
//!
//! Книга уже в библиотеке — открывается она, со своей позицией. Иначе — без импорта: файл
//! запоминается здесь, читалка берёт его по `book://<LIBRARY>/<n>/<формат>`; позиция, закладки и
//! выделения живут только в окне, пока книгу не добавят в библиотеку (`add_external_book`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::error::{Error, Result};
use crate::formats::{self, BookMeta, Format};
use crate::library::{Library, moon, sort};
use crate::state::AppState;

/// «Библиотека» файлов без импорта в адресах читалки и протокола book:// (id библиотек — без «~»).
pub const LIBRARY: &str = "~file";
/// Событие главному окну: файл не открылся.
const EVENT_OPEN_FAILED: &str = "open-failed";
const MAIN_WINDOW: &str = "main";

/// Файл книги, открытый без импорта.
pub struct External {
    pub path: PathBuf,
    pub format: Format,
    pub title: String,
    pub authors: Vec<String>,
}

/// Открытые без импорта файлы; номер в адресе — место в списке с 1.
static FILES: Mutex<Vec<Arc<External>>> = Mutex::new(Vec::new());

fn register(book: External) -> (i64, Arc<External>) {
    let mut files = FILES.lock().unwrap_or_else(PoisonError::into_inner);
    let index = match files
        .iter()
        .position(|f| f.path == book.path && f.format == book.format)
    {
        Some(index) => {
            files[index] = Arc::new(book);
            index
        }
        None => {
            files.push(Arc::new(book));
            files.len() - 1
        }
    };
    (
        i64::try_from(index).unwrap_or(i64::MAX) + 1,
        files[index].clone(),
    )
}

pub fn get(id: i64) -> Result<Arc<External>> {
    let index = usize::try_from(id - 1).map_err(|_| Error::NotFound)?;
    FILES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(index)
        .cloned()
        .ok_or(Error::NotFound)
}

/// Путь файла для протокола book://.
pub fn path(id: i64, format: Format) -> Result<PathBuf> {
    let book = get(id)?;
    if book.format == format {
        Ok(book.path.clone())
    } else {
        Err(Error::NotFound)
    }
}

/// Адрес протокола book:// — файл без импорта.
pub fn is_external(path: &str) -> bool {
    path.trim_start_matches('/')
        .strip_prefix(LIBRARY)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Книги среди аргументов командной строки (первый — сама программа); относительные пути — от `cwd`.
pub fn book_args(args: &[String], cwd: &Path) -> Vec<PathBuf> {
    args.iter()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .map(|a| cwd.join(a))
        .filter(|p| Format::detect(p).is_some() && p.is_file())
        .collect()
}

/// Как ошибка ядра во фронтенде (`{ code, detail }`), с именем файла.
#[derive(Clone, Serialize)]
struct OpenFailed {
    file: String,
    code: &'static str,
    detail: String,
}

/// Открывает файлы в окнах читалки (в своём потоке: при запуске ждёт открытия библиотеки).
pub fn open_files(app: &AppHandle, files: Vec<PathBuf>) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("open-with".into())
        .spawn(move || {
            for path in files {
                if let Err(error) = open_file(&app, &path) {
                    let file = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |n| n.to_string_lossy().into_owned(),
                    );
                    let _ = app.emit_to(
                        MAIN_WINDOW,
                        EVENT_OPEN_FAILED,
                        OpenFailed {
                            file,
                            code: error.code(),
                            detail: error.to_string(),
                        },
                    );
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("open-with: {e}");
    }
}

fn open_file(app: &AppHandle, path: &Path) -> Result<()> {
    let format = Format::detect(path).ok_or(Error::UnsupportedFormat)?;
    let meta = formats::parse_meta(path, format)?;
    // Библиотека недоступна (отключён диск) — книга всё равно открывается, без неё.
    if let Ok(lib) = app.state::<AppState>().library()
        && let Some(id) = lib.read(|c| find(c, &lib, path, format, &meta))?
    {
        return crate::reader::open_book(app, &lib, id, Some(format.code()), None).map(|_| ());
    }
    let (id, book) = register(External {
        path: path.to_path_buf(),
        format,
        title: meta.title.clone().unwrap_or_default(),
        authors: meta.authors.iter().map(|a| a.name.clone()).collect(),
    });
    crate::reader::open_external(app, id, &book).map(|_| ())
}

/// Книга библиотеки с этим файлом в этом формате: сам файл из папки библиотеки, исходный файл
/// импорта (имя и размер) или та же книга по названию и авторам (как её узнаёт импорт).
pub fn find(
    conn: &Connection,
    lib: &Library,
    path: &Path,
    format: Format,
    meta: &BookMeta,
) -> Result<Option<i64>> {
    if let Ok(relative) = path.strip_prefix(lib.root())
        && let (Some(dir), Some(name)) = (relative.parent(), relative.file_name())
    {
        let dir: Vec<String> = dir
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let id = conn
            .prepare_cached(
                "SELECT f.book_id FROM formats f JOIN books b ON b.id = f.book_id
                 WHERE b.path = ?1 AND f.file_name = ?2 AND f.format = ?3",
            )?
            .query_row(
                params![dir.join("/"), name.to_string_lossy(), format.code()],
                |r| r.get(0),
            )
            .optional()?;
        if id.is_some() {
            return Ok(id);
        }
    }
    if let Some(key) = moon::source_key(path) {
        let size = i64::try_from(std::fs::metadata(path)?.len()).unwrap_or(i64::MAX);
        let id = conn
            .prepare_cached(
                "SELECT book_id FROM formats WHERE source_key = ?1 AND size = ?2 AND format = ?3
                 ORDER BY book_id LIMIT 1",
            )?
            .query_row(params![key, size, format.code()], |r| r.get(0))
            .optional()?;
        if id.is_some() {
            return Ok(id);
        }
    }
    let names: Vec<String> = meta.authors.iter().map(|a| a.name.clone()).collect();
    let key = sort::dedup_key(meta.title.as_deref().unwrap_or("—"), &names);
    Ok(conn
        .prepare_cached(
            "SELECT b.id FROM books b JOIN formats f ON f.book_id = b.id
             WHERE b.dedup_key = ?1 AND f.format = ?2 ORDER BY b.id LIMIT 1",
        )?
        .query_row(params![key, format.code()], |r| r.get(0))
        .optional()?)
}

/// Книга библиотеки, в которую добавлен файл.
#[derive(Serialize)]
pub struct Added {
    library: String,
    id: i64,
}

/// «Добавить в библиотеку» из окна файла без импорта: обычный импорт (с прогрессом в главном
/// окне), затем книга находится так же, как при открытии файла.
#[tauri::command]
pub async fn add_external_book(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
) -> Result<Added> {
    let book = get(id)?;
    let lib = state.library()?;
    let (sender, receiver) = std::sync::mpsc::channel();
    state.import.start_after(
        app,
        lib.clone(),
        vec![book.path.clone()],
        Box::new(move |_, summary| {
            let _ = sender.send(summary.errors.first().map(|e| e.detail.clone()));
        }),
    )?;
    tauri::async_runtime::spawn_blocking(move || {
        let failed = receiver.recv().map_err(|_| Error::Cancelled)?;
        let meta = formats::parse_meta(&book.path, book.format)?;
        match lib.read(|c| find(c, &lib, &book.path, book.format, &meta))? {
            Some(id) => Ok(Added {
                library: lib.id().to_string(),
                id,
            }),
            None => Err(failed.map_or(Error::NotFound, Error::Other)),
        }
    })
    .await
    .map_err(|e| Error::Other(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_external_paths() {
        assert!(is_external("/~file/1/EPUB"));
        assert!(is_external("/~file/2/EPUB/OEBPS/a.xhtml"));
        assert!(!is_external("/~filex/1/EPUB"));
        assert!(!is_external("/abc/1/EPUB"));
    }

    #[test]
    fn registers_files_once() {
        let book = |title: &str| External {
            path: PathBuf::from("C:/books/test-register.epub"),
            format: Format::Epub,
            title: title.into(),
            authors: Vec::new(),
        };
        let (a, _) = register(book("a"));
        let (b, _) = register(book("b"));
        assert_eq!(a, b);
        assert_eq!(get(a).unwrap().title, "b");
        assert!(path(a, Format::Pdf).is_err());
        assert!(get(0).is_err());
    }
}

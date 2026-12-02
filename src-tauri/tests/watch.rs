//! Слежение за папками: настройки, проверка папки, поиск новых файлов и учёт взятых.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use burmareader_lib::error::Error;
use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::watch::{self, FileStamp, WatchSettings};
use burmareader_lib::library::{Library, now};

mod common;

struct Quiet;

impl Observer for Quiet {
    fn progress(&mut self, _: &Progress) {}
    fn library_changed(&mut self) {}
}

fn copy(name: &str, to: &Path) -> PathBuf {
    let target = to.join(name);
    fs::copy(common::fixtures().join(name), &target).unwrap();
    target
}

fn names(files: &[FileStamp]) -> Vec<String> {
    files
        .iter()
        .map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn settings_round_trip() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = Library::open(root.path(), cache.path()).unwrap();
    let conn = lib.connect().unwrap();
    assert_eq!(watch::settings(&conn).unwrap(), WatchSettings::default());
    let settings = WatchSettings {
        folders: vec![
            PathBuf::from("C:\\Загрузки"),
            PathBuf::from("D:\\Книги\\Входящие"),
        ],
        delete_added: true,
    };
    watch::save_settings(&conn, &settings).unwrap();
    assert_eq!(watch::settings(&conn).unwrap(), settings);
}

#[test]
fn checks_folders() {
    let base = tempfile::tempdir().unwrap();
    let library_root = base.path().join("Библиотека");
    let inbox = base.path().join("Входящие");
    fs::create_dir_all(library_root.join("Автор")).unwrap();
    fs::create_dir_all(inbox.join("Вложенная")).unwrap();
    assert!(watch::check_folder(&inbox, &library_root, &[]).is_ok());
    assert!(matches!(
        watch::check_folder(&base.path().join("нет такой"), &library_root, &[]),
        Err(Error::NotFound)
    ));
    let inside = watch::check_folder(&library_root.join("Автор"), &library_root, &[]);
    assert!(
        matches!(inside, Err(Error::WatchFolder("watch_inside_library"))),
        "{inside:?}"
    );
    // Папка в отслеживаемой и папка, в которой отслеживаемая, — уже просматриваются.
    for folder in [inbox.join("Вложенная"), base.path().to_path_buf()] {
        let nested = watch::check_folder(&folder, &library_root, std::slice::from_ref(&inbox));
        assert!(
            matches!(nested, Err(Error::WatchFolder("watch_nested"))),
            "{folder:?}: {nested:?}"
        );
    }
}

#[test]
fn finds_new_and_changed_files() {
    let base = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let inbox = base.path().join("Входящие");
    let sub = inbox.join("Подпапка");
    fs::create_dir_all(&sub).unwrap();
    // Библиотека внутри отслеживаемой папки: её файлы не берутся.
    let lib = Library::open(&inbox.join("Библиотека"), cache.path()).unwrap();
    fs::write(lib.root().join("внутри.epub"), b"x").unwrap();
    let epub = copy("epub2.epub", &inbox);
    copy("fb2_utf8.fb2", &inbox);
    copy("meta.pdf", &sub);
    fs::write(inbox.join("заметки.txt"), "не книга").unwrap();
    fs::write(inbox.join("загрузка.epub.crdownload"), "ещё качается").unwrap();
    fs::write(inbox.join("заготовка загрузки.epub"), b"").unwrap();

    let files = watch::scan(&inbox, lib.root());
    assert_eq!(names(&files), ["epub2.epub", "fb2_utf8.fb2", "meta.pdf"]);
    assert_eq!(FileStamp::of(&epub).as_ref(), Some(&files[0]));

    let conn = lib.connect().unwrap();
    assert_eq!(watch::unseen(&conn, &inbox, &files).unwrap(), files);
    watch::mark_seen(&conn, &files, now()).unwrap();
    assert!(watch::unseen(&conn, &inbox, &files).unwrap().is_empty());

    // Изменившийся файл — снова новый; пропавший забывается.
    fs::write(&epub, b"another content").unwrap();
    fs::remove_file(sub.join("meta.pdf")).unwrap();
    let files = watch::scan(&inbox, lib.root());
    assert_eq!(
        names(&watch::unseen(&conn, &inbox, &files).unwrap()),
        ["epub2.epub"]
    );
    let rows: i64 = conn
        .query_row("SELECT count(*) FROM watch_files", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 2);
    // Другая папка с похожим началом пути — не эта.
    assert!(
        watch::unseen(&conn, &base.path().join("Входящие2"), &[])
            .unwrap()
            .is_empty()
    );
    assert_eq!(watch::forget_folder(&conn, &inbox).unwrap(), 2);
}

#[test]
fn import_from_folder_marks_files() {
    let base = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = Library::open(&base.path().join("lib"), cache.path()).unwrap();
    let inbox = base.path().join("inbox");
    fs::create_dir_all(&inbox).unwrap();
    copy("epub3.epub", &inbox);
    copy("fb2_cp1251.fb2", &inbox);
    fs::write(inbox.join("broken.epub"), b"not a zip").unwrap();

    let files = watch::scan(&inbox, lib.root());
    let paths: Vec<PathBuf> = files.iter().map(|f| f.path.clone()).collect();
    let summary = import::run(&lib, &paths, &AtomicBool::new(false), &mut Quiet);
    assert_eq!(
        (summary.progress.added, summary.progress.failed),
        (2, 1),
        "{summary:?}"
    );
    // Добавленные — без файла с ошибкой.
    let added = burmareader_lib::watch::added_files(&files, &summary);
    assert_eq!(added.len(), 2);
    assert!(added.iter().all(|p| !p.ends_with("broken.epub")));

    let mut truncated = summary.clone();
    truncated.errors.clear();
    assert!(burmareader_lib::watch::added_files(&files, &truncated).is_empty());

    burmareader_lib::watch::finish(&lib, &files, &summary, false);
    let conn = lib.connect().unwrap();
    // И файл с ошибкой не берётся снова, пока не изменится.
    assert!(watch::unseen(&conn, &inbox, &files).unwrap().is_empty());
    assert!(
        inbox.join("epub3.epub").exists(),
        "без настройки файлы остаются"
    );
}

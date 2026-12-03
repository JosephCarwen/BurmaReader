//! Отправка на устройство: папка вместо устройства (как диск читалки).

mod common;

use std::fs;
use std::sync::atomic::AtomicBool;

use burmareader_lib::device::{Device, send};
use burmareader_lib::error::Error;
use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::Library;
use burmareader_lib::library::queries::{self, Sort};

struct Quiet;

impl Observer for Quiet {
    fn progress(&mut self, _: &Progress) {}
    fn library_changed(&mut self) {}
}

struct Fixture {
    lib: Library,
    ids: Vec<i64>,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

fn library() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = Library::open(root.path(), cache.path()).unwrap();
    let src = common::book_folder(&common::LIBRARY_BOOKS);
    let summary = import::run(
        &lib,
        &[src.path().to_path_buf()],
        &AtomicBool::new(false),
        &mut Quiet,
    );
    assert_eq!(summary.progress.added, 7, "{summary:?}");
    let ids = lib
        .read(|c| queries::book_ids(c, Sort::default(), "", 0, 100))
        .unwrap();
    Fixture {
        lib,
        ids,
        _dirs: (root, cache),
    }
}

/// Файлы в папке: имя → размер.
fn files(dir: &std::path::Path) -> Vec<(String, u64)> {
    let mut out: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                e.metadata().unwrap().len(),
            )
        })
        .collect();
    out.sort();
    out
}

#[test]
fn sends_books_once_and_replaces_changed() {
    let f = library();
    let device_dir = tempfile::tempdir().unwrap();
    let device = Device::folder(device_dir.path().to_path_buf());
    let mut ticks = Vec::new();
    let r = send::send_to(
        &f.lib,
        &f.ids,
        &device,
        "",
        "Books/Новые",
        &mut |done, total| {
            ticks.push((done, total));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!((r.sent, r.already, r.no_format, r.failed), (7, 0, 0, 0));
    let target = device_dir.path().join("Books").join("Новые");
    let sent = files(&target);
    assert_eq!(sent.len(), 7, "{sent:?}");
    assert_eq!(r.bytes, sent.iter().map(|(_, size)| size).sum::<u64>());
    assert_eq!(ticks.last(), Some(&(r.bytes, r.bytes)));
    // Имена — как в библиотеке, временных файлов не остаётся.
    let conn = f.lib.connect().unwrap();
    for &id in &f.ids {
        let d = queries::book_details(&conn, id).unwrap();
        assert!(
            d.formats
                .iter()
                .any(|x| sent.iter().any(|(name, _)| *name == x.file_name)),
            "{:?}",
            d.formats
        );
    }
    assert!(sent.iter().all(|(name, _)| !name.ends_with(".part")));

    // Второй раз ничего не копируется.
    let again = send::send_to(
        &f.lib,
        &f.ids,
        &device,
        "",
        "Books/Новые",
        &mut |_, _| Ok(()),
    )
    .unwrap();
    assert_eq!((again.sent, again.already), (0, 7));

    // Файл на устройстве отличается (старая версия) — заменяется.
    let (name, size) = sent[0].clone();
    fs::write(target.join(&name), b"old").unwrap();
    let replaced = send::send_to(
        &f.lib,
        &f.ids,
        &device,
        "",
        "Books/Новые",
        &mut |_, _| Ok(()),
    )
    .unwrap();
    assert_eq!((replaced.sent, replaced.already), (1, 6));
    assert_eq!(fs::metadata(target.join(&name)).unwrap().len(), size);

    // Отмена: прерванный файл не остаётся на устройстве.
    let other = device_dir.path().join("Другая");
    let err = send::send_to(
        &f.lib,
        &f.ids,
        &device,
        "",
        "Другая",
        &mut |done, _| {
            if done > 0 {
                Err(Error::Cancelled)
            } else {
                Ok(())
            }
        },
    )
    .unwrap_err();
    assert!(matches!(err, Error::Cancelled), "{err:?}");
    assert!(
        files(&other)
            .iter()
            .all(|(name, _)| !name.ends_with(".part"))
    );
}

#[test]
fn kindle_gets_only_its_formats() {
    let f = library();
    let device_dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(device_dir.path().join("documents")).unwrap();
    fs::create_dir_all(device_dir.path().join("system")).unwrap();
    let device = Device::folder(device_dir.path().to_path_buf());
    let r = send::send_to(&f.lib, &f.ids, &device, "", "documents", &mut |_, _| Ok(())).unwrap();
    // Из семи книг Kindle читает только PDF; EPUB и FB2 по кабелю он не берёт.
    assert_eq!((r.sent, r.no_format), (1, 6));
    let sent = files(&device_dir.path().join("documents"));
    assert_eq!(sent.len(), 1);
    assert!(sent[0].0.ends_with(".pdf"), "{sent:?}");
}

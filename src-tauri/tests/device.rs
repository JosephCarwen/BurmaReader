//! Отправка на устройство: папка вместо устройства (как диск читалки).

mod common;

use std::fs;
use std::sync::atomic::AtomicBool;

use burmareader_lib::device::{Device, send};
use burmareader_lib::error::Error;
use burmareader_lib::formats::{self, Format};
use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::Library;
use burmareader_lib::library::edit::{self, BookChanges};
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
        false,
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
        false,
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
        false,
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
        false,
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
    let r = send::send_to(
        &f.lib,
        &f.ids,
        &device,
        "",
        "documents",
        true,
        &mut |_, _| Ok(()),
    )
    .unwrap();
    // Из семи книг Kindle читает только PDF; EPUB и FB2 по кабелю он не берёт.
    assert_eq!((r.sent, r.no_format), (1, 6));
    let sent = files(&device_dir.path().join("documents"));
    assert_eq!(sent.len(), 1);
    assert!(sent[0].0.ends_with(".pdf"), "{sent:?}");
}

/// Книга и файл её формата в библиотеке.
fn book_file(f: &Fixture, title: &str, extension: &str) -> (i64, String, std::path::PathBuf) {
    let conn = f.lib.connect().unwrap();
    for &id in &f.ids {
        let d = queries::book_details(&conn, id).unwrap();
        if d.title == title
            && let Some(x) = d.formats.iter().find(|x| x.file_name.ends_with(extension))
        {
            let path = f.lib.book_dir(&d.path).join(&x.file_name);
            return (id, x.file_name.clone(), path);
        }
    }
    panic!("no {title} {extension}");
}

fn send(f: &Fixture, device: &Device, embed: bool) -> send::SendResult {
    send::send_to(&f.lib, &f.ids, device, "", "Books", embed, &mut |_, _| {
        Ok(())
    })
    .unwrap()
}

#[test]
fn embeds_library_metadata_into_copies() {
    let f = library();
    let mut conn = f.lib.connect().unwrap();
    let (epub_id, _, _) = book_file(&f, "Капитанская дочка", ".epub");
    let (fb2_id, _, _) = book_file(&f, "Понедельник начинается в субботу", ".fb2");
    let changes = BookChanges {
        title: Some("Капитанская дочка, повесть".into()),
        series: Some(Some("Новая серия".into())),
        series_index: Some(Some(5.0)),
        ..BookChanges::default()
    };
    edit::update_book(&mut conn, &f.lib, epub_id, changes, 1_800_000_000).unwrap();
    let changes = BookChanges {
        title: Some("Понедельник".into()),
        tags: Some(vec!["Космическая фантастика".into(), "Любимое".into()]),
        ..BookChanges::default()
    };
    edit::update_book(&mut conn, &f.lib, fb2_id, changes, 1_800_000_000).unwrap();
    let (_, epub_name, epub_path) = book_file(&f, "Капитанская дочка, повесть", ".epub");
    let (_, fb2_name, fb2_path) = book_file(&f, "Понедельник", ".fb2");
    let (_, pdf_name, pdf_path) = book_file(&f, "Тестовый PDF", ".pdf");
    let before: Vec<Vec<u8>> = [&epub_path, &fb2_path, &pdf_path]
        .iter()
        .map(|p| fs::read(p).unwrap())
        .collect();

    let device_dir = tempfile::tempdir().unwrap();
    let device = Device::folder(device_dir.path().to_path_buf());
    let r = send(&f, &device, true);
    assert_eq!((r.sent, r.already, r.failed), (7, 0, 0));
    let target = device_dir.path().join("Books");
    let copy = formats::parse(&target.join(&epub_name), Format::Epub).unwrap();
    assert_eq!(
        copy.meta.title.as_deref(),
        Some("Капитанская дочка, повесть")
    );
    assert_eq!(copy.meta.series.as_deref(), Some("Новая серия"));
    assert_eq!(copy.meta.series_index, Some(5.0));
    assert!(copy.cover.is_some());
    let copy = formats::parse(&target.join(&fb2_name), Format::Fb2).unwrap();
    assert_eq!(copy.meta.title.as_deref(), Some("Понедельник"));
    assert_eq!(copy.meta.tags, vec!["Космическая фантастика".to_string()]);
    assert!(copy.cover.is_some());
    // Файлы библиотеки не меняются; PDF уходит как есть.
    let after: Vec<Vec<u8>> = [&epub_path, &fb2_path, &pdf_path]
        .iter()
        .map(|p| fs::read(p).unwrap())
        .collect();
    assert!(before == after);
    assert_eq!(fs::read(target.join(&pdf_name)).unwrap(), after[2]);
    assert_ne!(fs::read(target.join(&epub_name)).unwrap(), after[0]);

    // Второй раз ничего не пишется.
    let again = send(&f, &device, true);
    assert_eq!((again.sent, again.already), (0, 7));

    // Номер в серии другой (размер копии тот же) — копия пишется снова.
    let changes = BookChanges {
        series_index: Some(Some(6.0)),
        ..BookChanges::default()
    };
    edit::update_book(&mut conn, &f.lib, epub_id, changes, 1_800_000_100).unwrap();
    let changed = send(&f, &device, true);
    assert_eq!((changed.sent, changed.already), (1, 6));
    let copy = formats::parse(&target.join(&epub_name), Format::Epub).unwrap();
    assert_eq!(copy.meta.series_index, Some(6.0));

    // Без метаданных уходят файлы библиотеки как есть: копии заменяются (копия, в которой
    // метаданные те же, что в книге, совпадает с файлом и остаётся).
    let raw = send(&f, &device, false);
    assert_eq!(raw.sent + raw.already, 7);
    for &id in &f.ids {
        let d = queries::book_details(&conn, id).unwrap();
        for x in &d.formats {
            let library = fs::read(f.lib.book_dir(&d.path).join(&x.file_name)).unwrap();
            assert!(
                fs::read(target.join(&x.file_name)).unwrap() == library,
                "{}",
                x.file_name
            );
        }
    }
}

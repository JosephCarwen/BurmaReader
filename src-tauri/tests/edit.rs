//! Редактор метаданных: изменение книг, перенос файлов, обложки.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use burmareader_lib::error::Error;
use burmareader_lib::formats::Format as BookFormat;
use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::catalog::{self, Category};
use burmareader_lib::library::check::{self, Fix};
use burmareader_lib::library::custom::{self, ColumnDef, ColumnKind};
use burmareader_lib::library::derived;
use burmareader_lib::library::edit::{self, BookChanges, BulkChanges};
use burmareader_lib::library::export::{self, ExportOptions};
use burmareader_lib::library::files;
use burmareader_lib::library::merge;
use burmareader_lib::library::opf;
use burmareader_lib::library::paths::FolderTemplate;
use burmareader_lib::library::queries::{self, BookDetails, Sort, SortColumn};
use burmareader_lib::library::reading::{self, NewBookmark, NewHighlight, SessionData};
use burmareader_lib::library::replace::{self, ReplaceField, ReplaceSpec};
use burmareader_lib::library::{Library, now};

mod common;

struct Quiet;

impl Observer for Quiet {
    fn progress(&mut self, _: &Progress) {}
    fn library_changed(&mut self) {}
}

struct Fixture {
    lib: Library,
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
    Fixture {
        lib,
        _dirs: (root, cache),
    }
}

impl Fixture {
    fn ids(&self, query: &str) -> Vec<i64> {
        self.lib
            .read(|c| queries::book_ids(c, Sort::default(), query, 0, 100))
            .unwrap()
    }

    fn one(&self, query: &str) -> i64 {
        let ids = self.ids(query);
        assert_eq!(ids.len(), 1, "query {query:?}");
        ids[0]
    }

    fn details(&self, id: i64) -> BookDetails {
        self.lib.read(|c| queries::book_details(c, id)).unwrap()
    }

    fn count(&self, query: &str) -> i64 {
        self.lib
            .read(|c| queries::count_matching(c, query))
            .unwrap()
    }

    fn update(
        &self,
        id: i64,
        changes: BookChanges,
    ) -> burmareader_lib::error::Result<edit::EditResult> {
        edit::update_book(
            &mut self.lib.connect().unwrap(),
            &self.lib,
            id,
            changes,
            now(),
        )
    }
}

#[test]
fn edits_book_and_moves_its_files() {
    let f = library();
    let id = f.one("title:капитанская");
    let before = f.details(id);
    let old_dir = f.lib.book_dir(&before.path);
    assert!(old_dir.is_dir());

    let result = f
        .update(
            id,
            BookChanges {
                title: Some("Капитанская дочка (повесть)".into()),
                authors: Some(vec!["Александр Пушкин".into(), "Иван Петров".into()]),
                tags: Some(vec!["Классика".into(), "Повесть".into()]),
                series: Some(Some("Повести".into())),
                series_index: Some(Some(2.0)),
                rating: Some(5),
                publisher: Some(Some("Азбука".into())),
                language: Some(Some("ru".into())),
                ..BookChanges::default()
            },
        )
        .unwrap();
    assert_eq!(result.not_moved, 0);

    let after = f.details(id);
    assert_eq!(after.title, "Капитанская дочка (повесть)");
    assert_eq!(after.authors, vec!["Александр Пушкин", "Иван Петров"]);
    assert_eq!(after.tags, vec!["Классика", "Повесть"]);
    assert_eq!(after.series.as_deref(), Some("Повести"));
    assert_eq!(after.series_index, Some(2.0));
    assert_eq!(after.rating, 5);
    assert_eq!(after.publisher.as_deref(), Some("Азбука"));

    // Папка и файлы — по новым названию и авторам, старая папка убрана.
    assert_eq!(
        after.path,
        format!("Александр Пушкин & Иван Петров/Капитанская дочка (повесть) ({id})")
    );
    let new_dir = f.lib.book_dir(&after.path);
    assert!(new_dir.is_dir());
    assert!(!old_dir.exists());
    for format in &after.formats {
        assert!(
            format
                .file_name
                .starts_with("Капитанская дочка (повесть) - Александр Пушкин & Иван Петров.")
        );
        assert!(
            new_dir.join(&format.file_name).is_file(),
            "{}",
            format.file_name
        );
    }

    // Поиск и сортировка видят новые данные.
    assert_eq!(f.count("author:\"=Иван Петров\""), 1);
    assert_eq!(f.count("tag:\"=Повесть\""), 1);
    assert_eq!(f.count("series:повести"), 1);
    assert_eq!(f.count("повесть"), 1);
    let by_series = f
        .lib
        .read(|c| {
            queries::book_ids(
                c,
                Sort {
                    column: SortColumn::Series,
                    descending: false,
                },
                "",
                0,
                1,
            )
        })
        .unwrap();
    assert!(!by_series.is_empty());

    // Тот же запрос ещё раз — файлы на месте, ничего не переносится.
    let again = f.update(
        id,
        BookChanges {
            title: Some("Капитанская дочка (повесть)".into()),
            ..BookChanges::default()
        },
    );
    assert_eq!(again.unwrap().not_moved, 0);
    assert!(new_dir.is_dir());
}

#[test]
fn null_clears_and_orphans_are_removed() {
    let f = library();
    let id = f.one("series:ниич");
    let before = f.details(id);
    assert!(before.series.is_some());
    f.update(
        id,
        BookChanges {
            series: Some(None),
            publisher: Some(None),
            tags: Some(Vec::new()),
            ..BookChanges::default()
        },
    )
    .unwrap();
    let after = f.details(id);
    assert_eq!(after.series, None);
    assert_eq!(after.series_index, None);
    assert_eq!(after.publisher, None);
    assert!(after.tags.is_empty());
    // Серия была только у этой книги — её больше нет в дереве фильтров.
    let tree = f.lib.read(|c| queries::filter_tree(c, "")).unwrap();
    let series = tree.iter().find(|c| c.key == "series").unwrap();
    assert!(
        series
            .items
            .iter()
            .all(|s| !s.name.to_lowercase().contains("ниич"))
    );
    assert_eq!(f.count("series:ниич"), 0);
}

#[test]
fn rejects_invalid_values_without_changes() {
    let f = library();
    let id = f.one("title:капитанская");
    let before = f.details(id);
    for changes in [
        BookChanges {
            title: Some("   ".into()),
            ..BookChanges::default()
        },
        BookChanges {
            authors: Some(vec![String::new()]),
            ..BookChanges::default()
        },
        BookChanges {
            rating: Some(9),
            ..BookChanges::default()
        },
    ] {
        assert!(matches!(f.update(id, changes), Err(Error::InvalidInput(_))));
    }
    assert!(matches!(
        f.update(999_999, BookChanges::default()),
        Err(Error::NotFound)
    ));
    let after = f.details(id);
    assert_eq!(after.title, before.title);
    assert_eq!(after.authors, before.authors);
}

#[test]
fn bulk_edit_numbers_series_and_changes_tags() {
    let f = library();
    let mut ids = f.ids("author:стругацк");
    assert_eq!(ids.len(), 3);
    ids.reverse();
    edit::update_books(
        &mut f.lib.connect().unwrap(),
        &f.lib,
        &ids,
        BulkChanges {
            series: Some(Some("Миры Стругацких".into())),
            series_start: Some(1.0),
            rating: Some(4),
            add_tags: vec!["Советская фантастика".into()],
            remove_tags: vec!["фантастика".into()],
            ..BulkChanges::default()
        },
        now(),
        &mut |_, _| Ok(()),
    )
    .unwrap();
    for (n, &id) in ids.iter().enumerate() {
        let d = f.details(id);
        assert_eq!(d.series.as_deref(), Some("Миры Стругацких"));
        #[allow(clippy::cast_precision_loss)]
        let expected = 1.0 + n as f64;
        assert_eq!(d.series_index, Some(expected));
        assert_eq!(d.rating, 4);
        assert!(
            d.tags.contains(&"Советская фантастика".to_string()),
            "{:?}",
            d.tags
        );
        assert!(
            !d.tags.iter().any(|t| t.to_lowercase() == "фантастика"),
            "{:?}",
            d.tags
        );
    }
    assert_eq!(f.count("author:стругацк rating:4"), 3);

    // Смена авторов у нескольких книг переносит их папки.
    edit::update_books(
        &mut f.lib.connect().unwrap(),
        &f.lib,
        &ids,
        BulkChanges {
            authors: Some(vec!["Братья Стругацкие".into()]),
            ..BulkChanges::default()
        },
        now(),
        &mut |_, _| Ok(()),
    )
    .unwrap();
    for &id in &ids {
        let d = f.details(id);
        assert_eq!(d.authors, vec!["Братья Стругацкие"]);
        assert!(d.path.starts_with("Братья Стругацкие/"));
        assert!(f.lib.book_dir(&d.path).is_dir());
    }
    assert_eq!(f.count("author:\"=Борис Стругацкий\""), 0);
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([200, 80, 40]));
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn sets_and_removes_cover() {
    let f = library();
    let id = f.one("title:капитанская");
    let conn = f.lib.connect().unwrap();
    let v1 = edit::set_cover(&conn, &f.lib, id, png(60, 90), 1000).unwrap();
    assert_eq!(v1, 1000.max(f.details(id).cover.unwrap()));
    let dir = f.lib.book_dir(&f.details(id).path);
    assert!(dir.join("cover.png").is_file());
    assert!(f.lib.thumb_path(id).is_file());
    // Та же «версия» ещё раз всё равно даёт новую версию — адрес миниатюры меняется.
    let v2 = edit::set_cover(&conn, &f.lib, id, png(30, 45), 1000).unwrap();
    assert!(v2 > v1);
    assert!(matches!(
        edit::set_cover(&conn, &f.lib, id, b"not an image".to_vec(), 2000),
        Err(Error::Image(_) | Error::UnsupportedFormat)
    ));
    assert!(
        dir.join("cover.png").is_file(),
        "неудачная замена не трогает обложку"
    );

    edit::remove_cover(&conn, &f.lib, id).unwrap();
    assert_eq!(f.details(id).cover, None);
    assert!(!dir.join("cover.png").exists());
    assert!(!f.lib.thumb_path(id).exists());
}

#[test]
fn renames_and_merges_catalog_values() {
    let f = library();
    let mut conn = f.lib.connect().unwrap();
    let mut tick = |_: u64, _: u64| Ok(());

    // Автор: переименование переносит папки его книг.
    let boris = f.ids("author:\"=Борис Стругацкий\"");
    assert_eq!(boris.len(), 2);
    let result = catalog::rename(
        &mut conn,
        &f.lib,
        Category::Authors,
        "Борис Стругацкий",
        "  Борис  Натанович Стругацкий ",
        now(),
        &mut tick,
    )
    .unwrap();
    assert_eq!(
        (result.books, result.merged, result.not_moved),
        (2, false, 0)
    );
    for &id in &boris {
        let d = f.details(id);
        assert!(
            d.authors
                .contains(&"Борис Натанович Стругацкий".to_string()),
            "{:?}",
            d.authors
        );
        assert!(f.lib.book_dir(&d.path).is_dir(), "{}", d.path);
    }
    assert_eq!(f.count("author:\"=Борис Натанович Стругацкий\""), 2);
    // Новое имя ищется по словам.
    assert!(f.count("натанович") >= 2);

    // Объединение авторов: у книги, где были оба, остаётся один.
    let arkady = f.count("author:\"=Аркадий Стругацкий\"");
    let merged = catalog::rename(
        &mut conn,
        &f.lib,
        Category::Authors,
        "Аркадий Стругацкий",
        "Борис Натанович Стругацкий",
        now(),
        &mut tick,
    )
    .unwrap();
    assert!(merged.merged);
    assert_eq!(f.count("author:\"=Аркадий Стругацкий\""), 0);
    assert!(f.count("author:\"=Борис Натанович Стругацкий\"") >= arkady);
    let items = f
        .lib
        .read(|c| catalog::items(c, Category::Authors))
        .unwrap();
    assert!(items.iter().all(|a| a.name != "Аркадий Стругацкий"));

    // Ключ сортировки автора меняет порядок книг.
    // Ключ «Яяя» уводит книги автора в конец списка по авторам.
    catalog::set_author_sort(&mut conn, "Борис Натанович Стругацкий", "Яяяя").unwrap();
    let first = f
        .lib
        .read(|c| {
            queries::book_ids(
                c,
                Sort {
                    column: SortColumn::Authors,
                    descending: true,
                },
                "",
                0,
                1,
            )
        })
        .unwrap();
    assert!(
        f.details(first[0])
            .authors
            .contains(&"Борис Натанович Стругацкий".to_string())
    );
    assert!(catalog::set_author_sort(&mut conn, "Нет такого", "x").is_err());

    // Тег: переименование в существующий без учёта регистра — объединение.
    let tags = f.lib.read(|c| catalog::items(c, Category::Tags)).unwrap();
    let (a, b) = (&tags[0].name, &tags[1].name);
    let total = f.count(&format!("tag:\"={a}\" or tag:\"={b}\""));
    let r = catalog::rename(
        &mut conn,
        &f.lib,
        Category::Tags,
        a,
        &b.to_uppercase(),
        now(),
        &mut tick,
    )
    .unwrap();
    assert!(r.merged);
    assert_eq!(f.count(&format!("tag:\"={b}\"")), total);

    // Издатель: поиск по подстроке и точно, переименование и удаление из всех книг.
    assert_eq!(f.count("publisher:азбук"), 1);
    catalog::rename(
        &mut conn,
        &f.lib,
        Category::Publishers,
        "Азбука",
        "Азбука-Аттикус",
        now(),
        &mut tick,
    )
    .unwrap();
    assert_eq!(f.count("publisher:\"=азбука-аттикус\""), 1);
    assert_eq!(f.count("-publisher:аттикус"), 6);
    let tree = f.lib.read(|c| queries::filter_tree(c, "")).unwrap();
    let publishers = tree.iter().find(|c| c.key == "publishers").unwrap();
    assert!(
        publishers
            .items
            .iter()
            .any(|p| p.name == "Азбука-Аттикус" && p.count == 1)
    );
    assert_eq!(
        catalog::remove(
            &mut conn,
            &f.lib,
            Category::Publishers,
            "Азбука-Аттикус",
            now()
        )
        .unwrap(),
        1
    );
    assert_eq!(f.count("publisher:аттикус"), 0);

    // Серия: удаление из всех книг; авторов удалять нельзя.
    let series = f.lib.read(|c| catalog::items(c, Category::Series)).unwrap();
    let name = series[0].name.clone();
    assert!(catalog::remove(&mut conn, &f.lib, Category::Series, &name, now()).unwrap() >= 1);
    assert_eq!(f.count(&format!("series:\"={name}\"")), 0);
    assert!(
        f.lib
            .read(|c| catalog::items(c, Category::Series))
            .unwrap()
            .iter()
            .all(|s| s.name != name)
    );
    assert!(
        catalog::remove(
            &mut conn,
            &f.lib,
            Category::Authors,
            "Александр Пушкин",
            now()
        )
        .is_err()
    );
    assert!(matches!(
        catalog::rename(
            &mut conn,
            &f.lib,
            Category::Tags,
            "нет-такого",
            "x",
            now(),
            &mut tick
        ),
        Err(Error::NotFound)
    ));
}

#[test]
fn search_and_replace_in_books() {
    let f = library();
    let mut conn = f.lib.connect().unwrap();
    let all = f.ids("");
    let mut tick = |_: u64, _: u64| Ok(());
    let spec = |field, find: &str, replace: &str, regex| ReplaceSpec {
        field,
        find: find.into(),
        replace: replace.into(),
        regex,
        case_sensitive: false,
    };

    // Тег целиком (регулярное выражение): у всех его книг.
    let tag = f.lib.read(|c| catalog::items(c, Category::Tags)).unwrap()[0].clone();
    let s = spec(
        ReplaceField::Tags,
        &format!("^{}$", regex_escape(&tag.name)),
        "Заменённый тег",
        true,
    );
    let preview = f.lib.read(|c| replace::preview(c, &all, &s)).unwrap();
    assert_eq!(preview.len(), all.len());
    let changed: Vec<_> = preview.iter().filter(|p| p.before != p.after).collect();
    assert_eq!(changed.len() as i64, tag.count);
    assert!(changed.iter().all(|p| p.after.contains("Заменённый тег")));
    let result = replace::apply(&mut conn, &f.lib, &all, &s, now(), &mut tick).unwrap();
    assert_eq!(result.changed as i64, tag.count);
    assert_eq!(f.count(&format!("tag:\"={}\"", tag.name)), 0);
    assert_eq!(f.count("tag:\"=заменённый тег\""), tag.count);

    // Обычный текст без учёта регистра; ничего не нашлось — книги не меняются.
    let s = spec(ReplaceField::Title, "ДОЧКА", "Дочка", false);
    assert_eq!(
        replace::apply(&mut conn, &f.lib, &all, &s, now(), &mut tick)
            .unwrap()
            .changed,
        1
    );
    let s = spec(ReplaceField::Title, "нет такого текста", "x", false);
    assert_eq!(
        replace::apply(&mut conn, &f.lib, &all, &s, now(), &mut tick)
            .unwrap()
            .changed,
        0
    );
    // Пустое название не записывается.
    let s = spec(ReplaceField::Title, ".*", "", true);
    assert!(
        f.lib
            .read(|c| replace::preview(c, &all, &s))
            .unwrap()
            .iter()
            .all(|p| p.before == p.after)
    );
    assert_eq!(
        replace::apply(&mut conn, &f.lib, &all, &s, now(), &mut tick)
            .unwrap()
            .changed,
        0
    );

    // Автор: замена в каждом имени отдельно, папки книг переносятся.
    let s = spec(ReplaceField::Authors, "Пушкин", "Пушкин-Старший", false);
    let id = f.one("author:пушкин");
    replace::apply(&mut conn, &f.lib, &[id], &s, now(), &mut tick).unwrap();
    let d = f.details(id);
    assert!(
        d.authors.iter().any(|a| a.ends_with(" Пушкин-Старший")),
        "{:?}",
        d.authors
    );
    assert!(d.path.contains("Пушкин-Старший"), "{}", d.path);
    assert!(f.lib.book_dir(&d.path).is_dir());

    // Свой столбец и группы регулярного выражения.
    let column = custom::create(
        &mut conn,
        &ColumnDef {
            label: "полка".into(),
            name: "Полка".into(),
            kind: ColumnKind::Text,
            values: vec![],
        },
    )
    .unwrap();
    for (i, &book) in all.iter().enumerate() {
        let custom = HashMap::from([(column.id, serde_json::json!(format!("Шкаф {i}")))]);
        f.update(
            book,
            BookChanges {
                custom,
                ..BookChanges::default()
            },
        )
        .unwrap();
    }
    let s = spec(
        ReplaceField::Custom(column.id),
        r"Шкаф (\d+)",
        "Полка $1",
        true,
    );
    assert_eq!(
        replace::apply(&mut conn, &f.lib, &all, &s, now(), &mut tick)
            .unwrap()
            .changed,
        all.len()
    );
    assert_eq!(f.count("#полка:\"=полка 0\""), 1);
    assert_eq!(f.count("#полка:шкаф"), 0);

    assert!(matches!(
        f.lib
            .read(|c| replace::preview(c, &all, &spec(ReplaceField::Title, "(", "", true))),
        Err(Error::InvalidRegex(_))
    ));
}

fn regex_escape(s: &str) -> String {
    s.chars()
        .map(|c| {
            if "\\.+*?()|[]{}^$".contains(c) {
                format!("\\{c}")
            } else {
                c.to_string()
            }
        })
        .collect()
}

#[test]
fn adds_and_removes_formats_and_edits_cover() {
    let f = library();
    let mut conn = f.lib.connect().unwrap();
    let fixtures = common::fixtures();
    let epub_only = f
        .ids("format:epub -format:fb2 -format:pdf -format:fbz")
        .into_iter()
        .next()
        .unwrap();
    let fb2_before = f.count("format:fb2");

    // Добавить формат: файл — в папку книги под её именем.
    let info = files::add_format(
        &mut conn,
        &f.lib,
        epub_only,
        &fixtures.join("fb2_utf8.fb2"),
        now(),
        1,
    )
    .unwrap();
    assert_eq!(info.format, "FB2");
    let d = f.details(epub_only);
    assert!(d.formats.iter().any(|x| x.format == "FB2"));
    let dir = f.lib.book_dir(&d.path);
    assert!(dir.join(&info.file_name).is_file());
    assert_eq!(f.count("format:fb2"), fb2_before + 1);
    // Тот же формат ещё раз — замена, а не второй файл.
    let again = files::add_format(
        &mut conn,
        &f.lib,
        epub_only,
        &fixtures.join("fb2_utf8.fb2"),
        now(),
        2,
    )
    .unwrap();
    assert_eq!(
        f.details(epub_only)
            .formats
            .iter()
            .filter(|x| x.format == "FB2")
            .count(),
        1
    );
    assert!(dir.join(&again.file_name).is_file());
    let fb2_files = std::fs::read_dir(&dir)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|x| x == "fb2")
        })
        .count();
    assert_eq!(fb2_files, 1);
    // Не книга — ошибка, книга не меняется.
    assert!(
        files::add_format(
            &mut conn,
            &f.lib,
            epub_only,
            &fixtures.join("broken.epub"),
            now(),
            3
        )
        .is_err()
    );

    // Убрать формат: строка из базы, путь файла — вызывающему (он уносит файл в корзину).
    let file = files::remove_format(&mut conn, &f.lib, epub_only, "FB2", now()).unwrap();
    assert!(file.is_file());
    std::fs::remove_file(file).unwrap();
    assert!(
        f.details(epub_only)
            .formats
            .iter()
            .all(|x| x.format != "FB2")
    );
    assert_eq!(f.count("format:fb2"), fb2_before);
    assert!(matches!(
        files::remove_format(&mut conn, &f.lib, epub_only, "FB2", now()),
        Err(Error::NotFound)
    ));

    // Обложка из файла книги.
    let with_cover = f
        .ids("")
        .into_iter()
        .find(|&id| f.details(id).cover.is_some())
        .unwrap();
    edit::remove_cover(&conn, &f.lib, with_cover).unwrap();
    assert!(f.details(with_cover).cover.is_none());
    let version = files::cover_from_book(&conn, &f.lib, with_cover, 10).unwrap();
    assert_eq!(f.details(with_cover).cover, Some(version));

    // Обрезка полей: белая рамка вокруг тёмной картинки.
    let mut img = image::RgbImage::from_pixel(300, 450, image::Rgb([255, 255, 255]));
    for y in 30..420 {
        for x in 20..280 {
            img.put_pixel(x, y, image::Rgb([30, 50, 80]));
        }
    }
    let mut png = Vec::new();
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    edit::set_cover(&conn, &f.lib, with_cover, png, 20).unwrap();
    let trimmed = files::trim_cover(&conn, &f.lib, with_cover, 30).unwrap();
    assert!(trimmed.is_some());
    let (path, name) = queries::cover_file(&conn, with_cover).unwrap().unwrap();
    let cover = image::open(f.lib.book_dir(&path).join(name)).unwrap();
    assert_eq!((cover.width(), cover.height()), (260, 390));
    assert_eq!(
        files::trim_cover(&conn, &f.lib, with_cover, 40).unwrap(),
        None
    );
}

#[test]
fn finds_duplicates_and_merges_books() {
    let f = library();
    let mut conn = f.lib.connect().unwrap();
    let a = f.ids("format:epub -format:fb2 -format:fbz")[0];
    let b = f.ids("format:fb2 -format:epub")[0];
    let (da, db) = (f.details(a), f.details(b));
    assert_eq!(f.count("duplicate:true"), 0);

    // Те же название и авторы — дубли (без учёта регистра).
    f.update(
        b,
        BookChanges {
            title: Some(da.title.to_uppercase()),
            authors: Some(da.authors.clone()),
            ..BookChanges::default()
        },
    )
    .unwrap();
    assert_eq!(f.count("duplicate:true"), 2);
    assert_eq!(f.count("дубли:да"), 2);
    assert!(f.count("duplicate:название") >= 2);
    assert_eq!(f.count("-duplicate:true"), 5);
    // Непонятное значение не задаёт условие (как rating:9).
    assert_eq!(f.count("duplicate:что-то"), 7);

    let db = BookDetailsLite::from(f.details(b), &db);
    let mut expected: HashSet<String> = da.formats.iter().map(|x| x.format.clone()).collect();
    expected.extend(db.formats.iter().cloned());
    // Чтение формата, который переходит в первую книгу, переходит вместе с ним.
    let moved = BookFormat::from_code(&db.formats[0]).unwrap();
    reading::save_progress(&conn, b, moved, "epubcfi(/6/4!/4)", 0.3, 1).unwrap();
    reading::add_bookmark(
        &conn,
        b,
        moved,
        &NewBookmark {
            position: "epubcfi(/6/4!/4)".into(),
            percent: 0.3,
            label: None,
            excerpt: None,
        },
        1,
    )
    .unwrap();
    let highlight = NewHighlight {
        position: "epubcfi(/6/4!/4/2,/1:0,/1:5)".into(),
        percent: 0.3,
        color: "yellow".into(),
        style: "highlight".into(),
        text: "Начало".into(),
        note: Some("Заметка".into()),
        chapter: None,
    };
    reading::add_highlight(&conn, b, moved, &highlight, 1).unwrap();
    let merged = merge::merge_books(&mut conn, &f.lib, a, &[b, a, b], now(), 7).unwrap();
    assert_eq!(merged.formats, db.formats.len());
    let progress = reading::progress(&conn, a, moved).unwrap().unwrap();
    assert_eq!(progress.position, "epubcfi(/6/4!/4)");
    assert_eq!(reading::bookmarks(&conn, a, moved).unwrap().len(), 1);
    let highlights = reading::highlights(&conn, a, moved).unwrap();
    assert_eq!(highlights[0].note.as_deref(), Some("Заметка"));
    assert_eq!(merged.removed.len(), 1);
    assert!(
        merged.removed[0].is_dir(),
        "папку удалённой книги уносит в корзину команда"
    );

    let after = f.details(a);
    let formats: HashSet<String> = after.formats.iter().map(|x| x.format.clone()).collect();
    assert_eq!(formats, expected);
    let dir = f.lib.book_dir(&after.path);
    assert!(
        after
            .formats
            .iter()
            .all(|x| dir.join(&x.file_name).is_file())
    );
    assert_eq!(after.title, da.title, "метаданные первой книги остаются");
    for tag in &db.tags {
        assert!(
            after
                .tags
                .iter()
                .any(|t| t.to_lowercase() == tag.to_lowercase()),
            "{tag}"
        );
    }
    if da.publisher.is_none() {
        assert_eq!(after.publisher, db.publisher);
    }
    assert!(matches!(
        f.lib.read(|c| queries::book_details(c, b)),
        Err(Error::NotFound)
    ));
    assert_eq!(f.count("duplicate:true"), 0);
    assert_eq!(f.ids("").len(), 6);
    assert!(merge::merge_books(&mut conn, &f.lib, a, &[a], now(), 8).is_err());
}

/// Что нужно от второй книги после того, как её сделали дублем.
struct BookDetailsLite {
    formats: Vec<String>,
    tags: Vec<String>,
    publisher: Option<String>,
}

impl BookDetailsLite {
    fn from(d: BookDetails, before: &BookDetails) -> Self {
        Self {
            formats: d.formats.iter().map(|x| x.format.clone()).collect(),
            tags: before.tags.clone(),
            publisher: d.publisher,
        }
    }
}

#[test]
fn folder_template_moves_books() {
    let f = library();
    let mut conn = f.lib.connect().unwrap();
    let all = f.ids("");
    let old_dirs: Vec<_> = all
        .iter()
        .map(|&id| f.lib.book_dir(&f.details(id).path))
        .collect();

    let template = FolderTemplate::parse("{author_sort}/{series}/{title} ({id})").unwrap();
    f.lib.set_folder_template(&conn, template.clone()).unwrap();
    let not_moved = edit::relocate_books(&mut conn, &f.lib, &all, &mut |_, _| Ok(())).unwrap();
    assert_eq!(not_moved, 0);
    for (&id, old) in all.iter().zip(&old_dirs) {
        let d = f.details(id);
        let dir = f.lib.book_dir(&d.path);
        assert!(dir.is_dir(), "{}", d.path);
        assert!(d.formats.iter().all(|x| dir.join(&x.file_name).is_file()));
        let depth = d.path.split('/').count();
        assert_eq!(depth, if d.series.is_some() { 3 } else { 2 }, "{}", d.path);
        assert!(d.path.contains(','), "фамилия, имя: {}", d.path);
        if *old != dir {
            assert!(!old.exists(), "старая папка осталась: {}", old.display());
        }
    }
    // Старые папки авторов опустели и убраны (в корне — только новые папки и база).
    for old in &old_dirs {
        let parent = old.parent().unwrap();
        assert!(!parent.exists() || std::fs::read_dir(parent).unwrap().next().is_some());
    }

    // Серия есть в шаблоне — её смена переносит книгу.
    let id = all[0];
    f.update(
        id,
        BookChanges {
            series: Some(Some("Новая серия".into())),
            ..BookChanges::default()
        },
    )
    .unwrap();
    let d = f.details(id);
    assert!(d.path.contains("/Новая серия/"), "{}", d.path);
    assert!(f.lib.book_dir(&d.path).is_dir());
    // Переименование серии в справочнике — тоже.
    catalog::rename(
        &mut conn,
        &f.lib,
        Category::Series,
        "Новая серия",
        "Другая серия",
        now(),
        &mut |_, _| Ok(()),
    )
    .unwrap();
    let d = f.details(id);
    assert!(d.path.contains("/Другая серия/"), "{}", d.path);
    assert!(f.lib.book_dir(&d.path).is_dir());

    // Шаблон хранится в базе библиотеки.
    let reopened = Library::open(f.lib.root(), f._dirs.1.path()).unwrap();
    assert_eq!(reopened.folder_template(), template);
    assert!(FolderTemplate::parse("{title}").is_err());
}

#[test]
fn writes_metadata_opf_backups() {
    let f = library();
    let conn = f.lib.connect().unwrap();
    // Импорт отметил все книги.
    assert_eq!(opf::pending(&conn).unwrap(), 7);
    let (last, left) = opf::write_dirty(&conn, &f.lib, 0, 3).unwrap();
    assert_eq!(left, 4);
    let (_, left) = opf::write_dirty(&conn, &f.lib, last.unwrap(), 100).unwrap();
    assert_eq!(left, 0);
    assert_eq!(opf::write_dirty(&conn, &f.lib, 0, 100).unwrap(), (None, 0));
    for id in f.ids("") {
        let d = f.details(id);
        let xml = std::fs::read_to_string(f.lib.book_dir(&d.path).join(opf::FILE_NAME)).unwrap();
        assert!(xml.contains("<package xmlns=\"http://www.idpf.org/2007/opf\""));
        let title = d
            .title
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        assert!(
            xml.contains(&format!("<dc:title>{title}</dc:title>")),
            "{xml}"
        );
        for author in &d.authors {
            assert!(xml.contains(&format!(">{author}</dc:creator>")), "{xml}");
        }
        if d.cover.is_some() {
            assert!(xml.contains("<reference type=\"cover\""), "{xml}");
        }
    }
    // Изменение книги — отметка и новый файл.
    let id = f.one("title:капитанская");
    f.update(
        id,
        BookChanges {
            title: Some("Капитанская дочка <новое издание>".into()),
            rating: Some(4),
            ..BookChanges::default()
        },
    )
    .unwrap();
    assert_eq!(opf::pending(&conn).unwrap(), 1);
    opf::write_dirty(&conn, &f.lib, 0, 100).unwrap();
    let d = f.details(id);
    let xml = std::fs::read_to_string(f.lib.book_dir(&d.path).join(opf::FILE_NAME)).unwrap();
    assert!(
        xml.contains("<dc:title>Капитанская дочка &lt;новое издание&gt;</dc:title>"),
        "{xml}"
    );
    assert!(
        xml.contains("<meta name=\"calibre:rating\" content=\"8\"/>"),
        "{xml}"
    );
    // Удалённая книга просто снимается с очереди.
    let other = f.ids("").into_iter().find(|&x| x != id).unwrap();
    opf::mark(&conn, other).unwrap();
    burmareader_lib::library::write::delete_books(&mut f.lib.connect().unwrap(), &f.lib, &[other])
        .unwrap();
    assert_eq!(opf::write_dirty(&conn, &f.lib, 0, 100).unwrap().1, 0);

    // Тот же текст файл не перезаписывает.
    let path = f.lib.book_dir(&f.details(id).path).join(opf::FILE_NAME);
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    opf::mark(&conn, id).unwrap();
    assert_eq!(opf::write_dirty(&conn, &f.lib, 0, 100).unwrap().1, 0);
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        before
    );
}

#[test]
fn checks_and_fixes_library() {
    let f = library();
    let mut conn = f.lib.connect().unwrap();
    let mut tick = |_: u64, _: u64| Ok(());
    let clean = check::check(&conn, &f.lib, &mut tick).unwrap();
    assert_eq!(clean.books, 7);
    assert!(clean.database.is_empty());
    for list in [
        &clean.missing_dirs,
        &clean.missing_files,
        &clean.wrong_sizes,
        &clean.missing_covers,
        &clean.missing_thumbs,
    ] {
        assert!(list.is_empty(), "{list:?}");
    }
    assert!(
        clean.extra_files.is_empty() && clean.extra_dirs.is_empty(),
        "{:?} {:?}",
        clean.extra_files,
        clean.extra_dirs
    );

    // Портим: файл формата, размер, обложку, миниатюру; лишние файл и папка.
    let books: Vec<_> = f.ids("").into_iter().map(|id| f.details(id)).collect();
    let a = &books[0];
    let b = &books[1];
    let with_cover = books
        .iter()
        .find(|d| d.cover.is_some() && d.id != a.id && d.id != b.id)
        .unwrap();
    std::fs::remove_file(f.lib.book_dir(&a.path).join(&a.formats[0].file_name)).unwrap();
    let b_file = f.lib.book_dir(&b.path).join(&b.formats[0].file_name);
    let mut bytes = std::fs::read(&b_file).unwrap();
    bytes.extend_from_slice(b"tail");
    std::fs::write(&b_file, bytes).unwrap();
    std::fs::remove_file(f.lib.thumb_path(with_cover.id)).unwrap();
    std::fs::write(f.lib.book_dir(&b.path).join("заметки.txt"), "x").unwrap();
    std::fs::create_dir_all(f.lib.root().join("Мусор").join("старое")).unwrap();

    let r = check::check(&conn, &f.lib, &mut tick).unwrap();
    assert_eq!(r.missing_files.len(), 1);
    assert_eq!(
        (r.missing_files[0].id, r.missing_files[0].detail.as_str()),
        (a.id, a.formats[0].format.as_str())
    );
    assert_eq!(r.wrong_sizes.len(), 1);
    assert_eq!(r.wrong_sizes[0].id, b.id);
    assert_eq!(r.missing_thumbs.len(), 1);
    assert!(
        r.extra_files.iter().any(|p| p.ends_with("/заметки.txt")),
        "{:?}",
        r.extra_files
    );
    assert_eq!(r.extra_dirs, vec!["Мусор".to_string()]);

    assert_eq!(
        check::fix(&mut conn, &f.lib, Fix::MissingFiles, &r.missing_files).unwrap(),
        1
    );
    assert!(
        f.details(a.id)
            .formats
            .iter()
            .all(|x| x.format != a.formats[0].format)
    );
    assert_eq!(
        check::fix(&mut conn, &f.lib, Fix::WrongSizes, &r.wrong_sizes).unwrap(),
        1
    );
    assert_eq!(
        check::fix(&mut conn, &f.lib, Fix::MissingThumbs, &r.missing_thumbs).unwrap(),
        1
    );
    assert!(f.lib.thumb_path(with_cover.id).is_file());
    // Обложка без файла убирается из базы.
    let (path, name) = queries::cover_file(&conn, with_cover.id).unwrap().unwrap();
    std::fs::remove_file(f.lib.book_dir(&path).join(name)).unwrap();
    let r = check::check(&conn, &f.lib, &mut tick).unwrap();
    assert_eq!(r.missing_covers.len(), 1);
    assert!(r.missing_files.is_empty() && r.wrong_sizes.is_empty() && r.missing_thumbs.is_empty());
    assert_eq!(
        check::fix(&mut conn, &f.lib, Fix::MissingCovers, &r.missing_covers).unwrap(),
        1
    );
    assert!(f.details(with_cover.id).cover.is_none());

    // Пропавшая папка книги — и её место среди лишних.
    let c = &books[2];
    let moved = f.lib.root().join("перенесено");
    std::fs::rename(f.lib.book_dir(&c.path), &moved).unwrap();
    let r = check::check(&conn, &f.lib, &mut tick).unwrap();
    assert_eq!(
        r.missing_dirs.iter().map(|i| i.id).collect::<Vec<_>>(),
        vec![c.id]
    );
    assert!(r.extra_dirs.contains(&"перенесено".to_string()));

    assert!(check::extra_path(&f.lib, "Мусор").is_ok());
    for bad in ["", "..", "a/../b", "burmareader.db", "BurmaReader.db-wal"] {
        assert!(check::extra_path(&f.lib, bad).is_err(), "{bad:?}");
    }
}

#[test]
fn exports_files_and_csv() {
    let f = library();
    let conn = f.lib.connect().unwrap();
    let ids = f.ids("");
    let out = tempfile::tempdir().unwrap();
    let mut tick = |_: u64, _: u64| Ok(());
    let options = ExportOptions {
        target: out.path().to_path_buf(),
        template: "{author}/{title}".into(),
        formats: None,
        cover: true,
        opf: true,
    };
    // В папку библиотеки не сохраняем.
    let inside = ExportOptions {
        target: f.lib.root().join("Экспорт"),
        ..options.clone()
    };
    assert!(export::export_files(&conn, &f.lib, &ids, &inside, &mut tick).is_err());
    assert!(!f.lib.root().join("Экспорт").exists());
    // Поиск по номерам.
    assert_eq!(f.ids(&format!("id:{},{}", ids[1], ids[0])).len(), 2);
    assert_eq!(f.ids(&format!("-id:{}", ids[0])).len(), 6);

    let r = export::export_files(&conn, &f.lib, &ids, &options, &mut tick).unwrap();
    assert_eq!(r.books, 7);
    assert_eq!(r.failed, 0);
    let books: Vec<_> = ids.iter().map(|&id| f.details(id)).collect();
    let expected: usize = books
        .iter()
        .map(|d| d.formats.len() + usize::from(d.cover.is_some()) + 1)
        .sum();
    assert_eq!(r.files, expected);
    let d = &books[0];
    let dir = out.path().join(d.authors.join(" & "));
    assert!(dir.is_dir(), "{}", dir.display());
    // Только выбранные форматы; повторный экспорт не затирает файлы, а добавляет « (2)».
    let only_fb2 = ExportOptions {
        formats: Some(vec!["fb2".into()]),
        cover: false,
        opf: false,
        ..options.clone()
    };
    let r = export::export_files(&conn, &f.lib, &ids, &only_fb2, &mut tick).unwrap();
    assert_eq!(
        r.files,
        books
            .iter()
            .filter(|d| d.formats.iter().any(|x| x.format == "FB2"))
            .count()
    );
    let twice: Vec<_> = walk(out.path())
        .into_iter()
        .filter(|p| p.contains(" (2).fb2"))
        .collect();
    assert_eq!(twice.len(), r.files, "{twice:?}");

    let csv = out.path().join("books.csv");
    assert_eq!(
        export::export_csv(&conn, &ids, &csv, &Default::default(), &mut tick).unwrap(),
        7
    );
    let text = std::fs::read_to_string(&csv).unwrap();
    assert!(text.starts_with('\u{feff}'));
    let lines: Vec<&str> = text.trim_end().split("\r\n").collect();
    assert_eq!(lines.len(), 8);
    assert!(lines[0].contains("Название;Авторы"));
    assert!(books.iter().all(|d| text.contains(&d.title)));
}

fn walk(dir: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path.to_string_lossy().into_owned());
        }
    }
    out
}

#[test]
fn optimizes_fulltext_index_when_marked() {
    let f = library();
    let conn = f.lib.connect().unwrap();
    assert!(!derived::optimize_if_marked(&conn).unwrap());
    let ids = f.ids("");
    let changes: BulkChanges =
        serde_json::from_value(serde_json::json!({ "addTags": ["сжатие индекса"] })).unwrap();
    edit::update_books(
        &mut f.lib.connect().unwrap(),
        &f.lib,
        &ids,
        changes,
        now(),
        &mut |_, _| Ok(()),
    )
    .unwrap();
    derived::mark_fragmented(&conn).unwrap();
    assert!(derived::optimize_if_marked(&conn).unwrap());
    assert!(!derived::optimize_if_marked(&conn).unwrap());
    // Поиск после сжатия — тот же.
    assert_eq!(f.ids("tag:\"=сжатие индекса\"").len(), ids.len());
    assert_eq!(f.ids("сжатие").len(), ids.len());
    assert_eq!(f.ids("капитанская").len(), 1);
}

#[test]
fn merge_keeps_reading_sessions() {
    let f = library();
    let ids = f.ids("");
    let (a, b) = (ids[0], ids[1]);
    let conn = f.lib.connect().unwrap();
    let s = SessionData {
        id: None,
        started_at: 1_764_590_400_000,
        ended_at: 1_764_590_700_000,
        active_ms: 240_000,
        start_percent: 0.0,
        end_percent: 0.1,
        bytes: 5_000,
        chars: 2_000,
        pages: 3,
        book_bytes: 50_000,
    };
    reading::save_session(&conn, a, BookFormat::Epub, &s).unwrap();
    reading::save_session(&conn, b, BookFormat::Fb2, &s).unwrap();
    merge::merge_books(&mut f.lib.connect().unwrap(), &f.lib, a, &[b], now(), 0).unwrap();
    let count: i64 = conn
        .query_row(
            "SELECT count(*) FROM reading_sessions WHERE book_id = ?1",
            [a],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 2);
}

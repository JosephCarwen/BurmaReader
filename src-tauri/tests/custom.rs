//! Свои столбцы: типы, значения, поиск `#имя:`, сортировка, дерево фильтров, справочник.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use burmareader_lib::error::Error;
use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::catalog::{self, Category};
use burmareader_lib::library::custom::{self, ColumnDef, ColumnKind, CustomColumn};
use burmareader_lib::library::edit::{self, BookChanges, BulkChanges};
use burmareader_lib::library::queries::{self, Sort, SortColumn};
use burmareader_lib::library::{Library, now};
use serde_json::{Value, json};

struct Quiet;

impl Observer for Quiet {
    fn progress(&mut self, _: &Progress) {}
    fn library_changed(&mut self) {}
}

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

struct Fixture {
    lib: Library,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

fn empty_library() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let lib = Library::open(root.path(), cache.path()).unwrap();
    Fixture {
        lib,
        _dirs: (root, cache),
    }
}

fn import_fixtures(f: &Fixture) {
    let summary = import::run(&f.lib, &[fixtures()], &AtomicBool::new(false), &mut Quiet);
    assert_eq!(summary.progress.added, 7, "{summary:?}");
}

impl Fixture {
    fn count(&self, query: &str) -> i64 {
        self.lib
            .read(|c| queries::count_matching(c, query))
            .unwrap()
    }

    fn ids(&self, sort: Sort, query: &str) -> Vec<i64> {
        self.lib
            .read(|c| queries::book_ids(c, sort, query, 0, 100))
            .unwrap()
    }

    fn column(&self, label: &str, name: &str, kind: ColumnKind, values: &[&str]) -> CustomColumn {
        custom::create(
            &mut self.lib.connect().unwrap(),
            &ColumnDef {
                label: label.into(),
                name: name.into(),
                kind,
                values: values.iter().map(|v| (*v).to_string()).collect(),
            },
        )
        .unwrap()
    }

    fn set(&self, id: i64, values: &[(&CustomColumn, Value)]) {
        let custom: HashMap<i64, Value> = values.iter().map(|(c, v)| (c.id, v.clone())).collect();
        edit::update_book(
            &mut self.lib.connect().unwrap(),
            &self.lib,
            id,
            BookChanges {
                custom,
                ..BookChanges::default()
            },
            now(),
        )
        .unwrap();
    }
}

fn by(column: SortColumn, descending: bool) -> Sort {
    Sort { column, descending }
}

#[test]
fn custom_columns_store_search_sort_and_list() {
    let f = empty_library();
    import_fixtures(&f);
    let shelf = f.column("Полка", "Полка", ColumnKind::Text, &[]);
    let marks = f.column("#метки", "Метки", ColumnKind::Tags, &[]);
    let status = f.column(
        "статус",
        "Статус",
        ColumnKind::Enum,
        &["Читаю", "Прочитано", "Хочу"],
    );
    let pages = f.column("страниц", "Страниц", ColumnKind::Int, &[]);
    let price = f.column("цена", "Цена", ColumnKind::Float, &[]);
    let stars = f.column("моя_оценка", "Моя оценка", ColumnKind::Rating, &[]);
    let bought = f.column("куплена", "Куплена", ColumnKind::Date, &[]);
    let read = f.column("прочитано", "Прочитано", ColumnKind::Bool, &[]);
    let notes = f.column("заметки", "Заметки", ColumnKind::Comments, &[]);
    assert_eq!(
        (shelf.label.as_str(), marks.label.as_str()),
        ("полка", "метки")
    );

    // Имя для поиска: буквы, цифры, «_», с буквы; занятое — отдельная ошибка.
    let mut conn = f.lib.connect().unwrap();
    for bad in ["1abc", "a b", "", "#", "a-b"] {
        let def = ColumnDef {
            label: bad.into(),
            name: "x".into(),
            kind: ColumnKind::Int,
            values: vec![],
        };
        assert!(
            matches!(custom::create(&mut conn, &def), Err(Error::InvalidInput(_))),
            "{bad:?}"
        );
    }
    let taken = ColumnDef {
        label: "ПОЛКА".into(),
        name: "x".into(),
        kind: ColumnKind::Int,
        values: vec![],
    };
    assert!(matches!(
        custom::create(&mut conn, &taken),
        Err(Error::LabelTaken)
    ));
    let no_values = ColumnDef {
        label: "e".into(),
        name: "e".into(),
        kind: ColumnKind::Enum,
        values: vec![],
    };
    assert!(custom::create(&mut conn, &no_values).is_err());

    let ids = f.ids(Sort::default(), "");
    assert_eq!(ids.len(), 7);
    f.set(
        ids[0],
        &[
            (&shelf, json!("Левая")),
            (&marks, json!(["Фантастика", "Классика", "фантастика"])),
            (&status, json!("прочитано")),
            (&pages, json!(320)),
            (&price, json!(99.5)),
            (&stars, json!(5)),
            (&bought, json!("2024-03-15")),
            (&read, json!(true)),
            (&notes, json!("  Очень интересная книга ")),
        ],
    );
    f.set(
        ids[1],
        &[
            (&shelf, json!("правая")),
            (&marks, json!("фантастика")),
            (&status, json!("Читаю")),
            (&pages, json!(120)),
            (&price, json!(250)),
            (&stars, json!(3)),
            (&bought, json!("2023-12-31")),
            (&read, json!(false)),
        ],
    );
    f.set(ids[2], &[(&shelf, json!("Левая ")), (&pages, json!(500))]);

    // Неподходящие значения не записываются.
    let mut conn = f.lib.connect().unwrap();
    let bad_values = [
        (&status, json!("Брошено")),
        (&pages, json!("много")),
        (&pages, json!(1.5)),
        (&stars, json!(6)),
        (&bought, json!("2024-13-01")),
        (&read, json!("да")),
    ];
    for (column, value) in bad_values {
        let custom = HashMap::from([(column.id, value.clone())]);
        let result = edit::update_book(
            &mut conn,
            &f.lib,
            ids[3],
            BookChanges {
                custom,
                ..BookChanges::default()
            },
            now(),
        );
        assert!(
            matches!(result, Err(Error::InvalidInput(_))),
            "{} {value}",
            column.label
        );
    }

    let cases: &[(&str, i64)] = &[
        ("#полка:=левая", 2),
        ("#полка:лев", 2),
        ("#Полка:прав", 1),
        ("#метки:фант", 2),
        ("#метки:=классика", 1),
        ("-#метки:фант", 5),
        ("#метки:true", 2),
        ("#метки:false", 5),
        ("#статус:=прочитано", 1),
        ("#статус:чит", 2),
        ("#страниц:>300", 2),
        ("#страниц:<=320", 2),
        ("#страниц:120", 1),
        ("#страниц:true", 3),
        ("#страниц:false", 4),
        ("#страниц:много", 0),
        ("#цена:<=100.5", 1),
        ("#цена:>100", 1),
        ("#цена:99,5", 1),
        ("#моя_оценка:>=3", 2),
        ("#моя_оценка:5", 1),
        ("#куплена:2024", 1),
        ("#куплена:>2023", 1),
        ("#куплена:>=2023", 2),
        ("#куплена:<2024", 1),
        ("#куплена:<=2023-12", 1),
        ("#куплена:2023-12-31", 1),
        ("#прочитано:да", 1),
        ("#прочитано:нет", 1),
        ("#прочитано:пусто", 5),
        ("#заметки:интересн", 1),
        ("#нет_такого:x", 0),
        ("-#нет_такого:x", 7),
        ("#страниц:>100 and not #полка:прав", 2),
    ];
    let actual: Vec<(&str, i64)> = cases.iter().map(|(q, _)| (*q, f.count(q))).collect();
    assert_eq!(actual, cases.to_vec());

    // Сортировка: пустые значения — в конце (по возрастанию), курсор и OFFSET дают одно и то же.
    let asc = f.ids(by(SortColumn::Custom(pages.id), false), "");
    assert_eq!(&asc[..3], &[ids[1], ids[0], ids[2]]);
    let desc = f.ids(by(SortColumn::Custom(pages.id), true), "");
    assert_eq!(&desc[4..], &[ids[2], ids[0], ids[1]]);
    for column in [
        shelf.id, marks.id, status.id, pages.id, price.id, bought.id, read.id, notes.id,
    ] {
        for descending in [false, true] {
            let sort = by(SortColumn::Custom(column), descending);
            let all = f.ids(sort, "");
            assert_eq!(all.len(), 7);
            let mut paged = Vec::new();
            let mut cursor = None;
            loop {
                let page = f
                    .lib
                    .read(|c| {
                        queries::list_books(
                            c,
                            sort,
                            "",
                            paged.len() as u32,
                            2,
                            cursor.as_ref(),
                            false,
                        )
                    })
                    .unwrap();
                paged.extend(page.rows.iter().map(|r| r.id));
                cursor = page.next;
                if page.rows.len() < 2 {
                    break;
                }
            }
            assert_eq!(paged, all, "column {column} desc {descending}");
        }
    }
    assert_eq!(
        f.ids(by(SortColumn::Custom(shelf.id), false), "#полка:true"),
        vec![ids[0].min(ids[2]), ids[0].max(ids[2]), ids[1]]
    );

    // Строки таблицы и подробности.
    let page = f
        .lib
        .read(|c| {
            queries::list_books(
                c,
                by(SortColumn::Custom(pages.id), false),
                "",
                0,
                3,
                None,
                false,
            )
        })
        .unwrap();
    let first = page.rows.iter().find(|r| r.id == ids[0]).unwrap();
    assert_eq!(first.custom["страниц"], json!(320));
    assert_eq!(first.custom["метки"], json!("Классика, Фантастика"));
    assert_eq!(first.custom["статус"], json!("Прочитано"));
    assert_eq!(first.custom["прочитано"], json!(1));
    assert_eq!(first.custom["заметки"], json!("Очень интересная книга"));
    assert!(
        !page
            .rows
            .iter()
            .find(|r| r.id == ids[2])
            .unwrap()
            .custom
            .contains_key("метки")
    );
    let details = f.lib.read(|c| queries::book_details(c, ids[0])).unwrap();
    assert_eq!(details.custom["метки"], json!(["Классика", "Фантастика"]));
    assert_eq!(details.custom["полка"], json!("Левая"));
    assert_eq!(details.custom["цена"], json!(99.5));

    // Дерево фильтров: столбцы со справочником значений.
    let tree = f.lib.read(|c| queries::filter_tree(c, "")).unwrap();
    let category = |key: &str| {
        tree.iter().find(|c| c.key == key).map(|c| {
            c.items
                .iter()
                .map(|i| (i.name.clone(), i.count))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        category("#полка"),
        Some(vec![("Левая".into(), 2), ("правая".into(), 1)])
    );
    assert_eq!(
        category("#метки"),
        Some(vec![("Классика".into(), 1), ("Фантастика".into(), 2)])
    );
    assert_eq!(
        category("#статус"),
        Some(vec![("Прочитано".into(), 1), ("Читаю".into(), 1)])
    );
    assert_eq!(category("#страниц"), None);
    let scoped = f
        .lib
        .read(|c| queries::filter_tree(c, "#полка:лев"))
        .unwrap();
    let marks_in_scope = scoped.iter().find(|c| c.key == "#метки").unwrap();
    assert_eq!(marks_in_scope.items.len(), 2);
    assert!(marks_in_scope.items.iter().all(|i| i.count == 1));

    // Справочник значений: слияние, переименование значения перечисления, удаление.
    let mut conn = f.lib.connect().unwrap();
    let mut tick = |_: u64, _: u64| Ok(());
    let r = catalog::rename(
        &mut conn,
        &f.lib,
        Category::Custom(shelf.id),
        "правая",
        "левая",
        now(),
        &mut tick,
    )
    .unwrap();
    assert!(r.merged);
    assert_eq!(f.count("#полка:=левая"), 3);
    let items = f
        .lib
        .read(|c| catalog::items(c, Category::Custom(shelf.id)))
        .unwrap();
    assert_eq!(items.len(), 1);
    catalog::rename(
        &mut conn,
        &f.lib,
        Category::Custom(status.id),
        "Читаю",
        "Читаю сейчас",
        now(),
        &mut tick,
    )
    .unwrap();
    assert_eq!(f.count("#статус:\"=читаю сейчас\""), 1);
    let status_now = custom::get(&conn, status.id).unwrap();
    assert!(
        status_now.values.contains(&"Читаю сейчас".to_string()),
        "{:?}",
        status_now.values
    );
    assert!(!status_now.values.contains(&"Читаю".to_string()));
    assert_eq!(
        catalog::remove(
            &mut conn,
            &f.lib,
            Category::Custom(marks.id),
            "классика",
            now()
        )
        .unwrap(),
        1
    );
    assert_eq!(f.count("#метки:=классика"), 0);
    let row = f
        .lib
        .read(|c| queries::list_books(c, Sort::default(), "#метки:true", 0, 10, None, false))
        .unwrap();
    assert!(
        row.rows
            .iter()
            .all(|r| r.custom["метки"] == json!("Фантастика"))
    );

    // Массовое изменение: значение своего столбца для всех книг.
    edit::update_books(
        &mut conn,
        &f.lib,
        &ids,
        BulkChanges {
            custom: HashMap::from([(read.id, json!(true))]),
            ..BulkChanges::default()
        },
        now(),
        &mut |_, _| Ok(()),
    )
    .unwrap();
    assert_eq!(f.count("#прочитано:да"), 7);

    // Заголовок и значения меняются, имя для поиска — нет; удалённый столбец ничего не находит.
    let renamed = custom::update(&conn, pages.id, "Страницы", &[]).unwrap();
    assert_eq!(
        (renamed.label.as_str(), renamed.name.as_str()),
        ("страниц", "Страницы")
    );
    custom::remove(&conn, pages.id).unwrap();
    assert_eq!(f.count("#страниц:true"), 0);
    assert!(
        custom::list(&conn)
            .unwrap()
            .iter()
            .all(|c| c.id != pages.id)
    );
    let rows = f
        .lib
        .read(|c| queries::list_books(c, Sort::default(), "", 0, 10, None, false))
        .unwrap();
    assert!(rows.rows.iter().all(|r| !r.custom.contains_key("страниц")));
}

#[test]
fn new_books_get_empty_values_of_existing_columns() {
    let f = empty_library();
    let column = f.column("тест", "Тест", ColumnKind::Int, &[]);
    import_fixtures(&f);
    // Без строки в custom_values книга пропала бы из списка, отсортированного по столбцу.
    assert_eq!(f.ids(by(SortColumn::Custom(column.id), false), "").len(), 7);
    assert_eq!(f.count("#тест:false"), 7);
}

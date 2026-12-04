//! Статус чтения и полки: редактор, поиск, сортировка, дерево фильтров, справочник, объединение
//! книг, metadata.opf, CSV и смена статуса по сессиям чтения.

use std::sync::atomic::AtomicBool;

use burmareader_lib::formats::Format as BookFormat;
use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::catalog::{self, Category};
use burmareader_lib::library::edit::{self, BookChanges, BulkChanges};
use burmareader_lib::library::export;
use burmareader_lib::library::merge;
use burmareader_lib::library::opf;
use burmareader_lib::library::queries::{self, BookDetails, Sort, SortColumn};
use burmareader_lib::library::reading::{self, SessionData, StatusChange};
use burmareader_lib::library::shelves::{self, ReadStatus};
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
        self.sorted(query, Sort::default())
    }

    fn sorted(&self, query: &str, sort: Sort) -> Vec<i64> {
        self.lib
            .read(|c| queries::book_ids(c, sort, query, 0, 100))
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

    fn count(&self, query: &str) -> usize {
        self.ids(query).len()
    }

    fn update(&self, id: i64, changes: BookChanges) {
        edit::update_book(
            &mut self.lib.connect().unwrap(),
            &self.lib,
            id,
            changes,
            now(),
        )
        .unwrap();
    }

    /// Пункты категории дерева фильтров: (имя, число книг).
    fn tree(&self, key: &str) -> Vec<(String, i64)> {
        let tree = self.lib.read(|c| queries::filter_tree(c, "")).unwrap();
        tree.into_iter()
            .find(|c| c.key == key)
            .map(|c| c.items.into_iter().map(|i| (i.name, i.count)).collect())
            .unwrap_or_default()
    }

    /// Страницы по курсору совпадают со всем списком.
    fn assert_keyset(&self, column: SortColumn) {
        for descending in [false, true] {
            let sort = Sort { column, descending };
            let all = self.sorted("", sort);
            let mut paged = Vec::new();
            let mut cursor = None;
            for page in 0..3 {
                let p = self
                    .lib
                    .read(|c| {
                        queries::list_books(c, sort, "", page * 3, 3, cursor.as_ref(), page == 0)
                    })
                    .unwrap();
                paged.extend(p.rows.iter().map(|r| r.id));
                cursor = p.next;
            }
            assert_eq!(paged, all, "{column:?} desc={descending}");
        }
    }
}

fn changes(status: Option<ReadStatus>, shelves: Option<&[&str]>) -> BookChanges {
    BookChanges {
        status,
        shelves: shelves.map(|list| list.iter().map(|s| (*s).to_string()).collect()),
        ..BookChanges::default()
    }
}

#[test]
fn status_and_shelves_in_editor_search_sort_and_tree() {
    let f = library();
    let captain = f.one("title:капитанская");
    let picnic = f.one("title:пикник");
    let monday = f.one("title:понедельник");
    assert_eq!(f.count("status:true"), 0);
    assert_eq!(f.count("status:none"), 7);
    let d = f.details(captain);
    assert_eq!((d.status, d.status_at), (ReadStatus::None, None));
    assert!(d.shelves.is_empty());
    assert!(f.tree("status").is_empty());
    assert!(f.tree("shelves").is_empty());

    f.update(
        captain,
        changes(Some(ReadStatus::Read), Some(&["Отпуск", " классика "])),
    );
    f.update(
        picnic,
        changes(Some(ReadStatus::Reading), Some(&["отпуск"])),
    );
    f.update(monday, changes(Some(ReadStatus::Want), None));

    let d = f.details(captain);
    assert_eq!(d.status, ReadStatus::Read);
    assert!(d.status_at.is_some());
    // Полка ищется без учёта регистра: «отпуск» — та же полка «Отпуск».
    assert_eq!(d.shelves, vec!["классика", "Отпуск"]);
    assert_eq!(f.details(picnic).shelves, vec!["Отпуск"]);

    // Строка таблицы.
    let rows = f
        .lib
        .read(|c| queries::list_books(c, Sort::default(), "status:read", 0, 10, None, true))
        .unwrap();
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(rows.rows[0].status, ReadStatus::Read);
    assert_eq!(rows.rows[0].shelves, "классика, Отпуск");

    // Поиск.
    assert_eq!(f.ids("status:read"), vec![captain]);
    assert_eq!(f.ids("статус:читаю"), vec![picnic]);
    assert_eq!(f.ids("status:хочу"), vec![monday]);
    assert_eq!(f.count("status:true"), 3);
    assert_eq!(f.count("-status:none"), 3);
    assert_eq!(f.count("status:none"), 4);
    assert_eq!(f.count("shelf:отпуск"), 2);
    assert_eq!(f.ids("shelf:\"=классика\""), vec![captain]);
    assert_eq!(f.ids("полка:отп status:read"), vec![captain]);
    assert_eq!(f.count("-shelf:отпуск"), 5);
    assert_eq!(f.count("shelf:\"=отп\""), 0);

    // Сортировка: по статусу (внутри — по названию) и по полкам (без полок — в конце).
    let by_status = f.sorted(
        "",
        Sort {
            column: SortColumn::Status,
            descending: true,
        },
    );
    assert_eq!(&by_status[..3], &[captain, picnic, monday]);
    let by_shelves = f.sorted(
        "",
        Sort {
            column: SortColumn::Shelves,
            descending: false,
        },
    );
    assert_eq!(&by_shelves[..2], &[captain, picnic]);
    f.assert_keyset(SortColumn::Status);
    f.assert_keyset(SortColumn::Shelves);

    // Дерево фильтров: статусы без «нет», полки — и пустые.
    assert_eq!(
        f.tree("status"),
        vec![
            ("want".to_string(), 1),
            ("reading".to_string(), 1),
            ("read".to_string(), 1)
        ]
    );
    let conn = f.lib.connect().unwrap();
    assert_eq!(shelves::create(&conn, "  Пустая  ").unwrap(), "Пустая");
    assert_eq!(shelves::create(&conn, "ОТПУСК").unwrap(), "Отпуск");
    assert!(shelves::create(&conn, "   ").is_err());
    assert_eq!(
        f.tree("shelves"),
        vec![
            ("классика".to_string(), 1),
            ("Отпуск".to_string(), 2),
            ("Пустая".to_string(), 0)
        ]
    );

    // Снять статус и полки.
    f.update(captain, changes(Some(ReadStatus::None), Some(&[])));
    let d = f.details(captain);
    assert_eq!((d.status, d.status_at), (ReadStatus::None, None));
    assert!(d.shelves.is_empty());
    assert_eq!(f.ids("shelf:отпуск"), vec![picnic]);
    // Изменение без полей статуса и полок их не трогает.
    f.update(
        picnic,
        BookChanges {
            rating: Some(4),
            ..BookChanges::default()
        },
    );
    let d = f.details(picnic);
    assert_eq!((d.status, d.shelves.len()), (ReadStatus::Reading, 1));
}

#[test]
fn marks_of_selected_books() {
    let f = library();
    let captain = f.one("title:капитанская");
    let picnic = f.one("title:пикник");
    f.update(
        captain,
        changes(Some(ReadStatus::Read), Some(&["Отпуск", "Дача"])),
    );
    f.update(picnic, changes(None, Some(&["отпуск"])));
    let marks = f
        .lib
        .read(|c| shelves::marks(c, &[captain, picnic]))
        .unwrap();
    assert_eq!(
        marks.statuses,
        vec![(ReadStatus::None, 1), (ReadStatus::Read, 1)]
    );
    assert_eq!(
        marks.shelves,
        vec![("Дача".to_string(), 1), ("Отпуск".to_string(), 2)]
    );
    assert_eq!(
        f.lib.read(|c| shelves::marks(c, &[])).unwrap(),
        shelves::Marks::default()
    );
}

#[test]
fn bulk_edit_sets_status_and_shelves() {
    let f = library();
    let ids = f.ids("author:стругацк");
    assert_eq!(ids.len(), 3);
    f.update(ids[0], changes(None, Some(&["Дача"])));
    edit::update_books(
        &mut f.lib.connect().unwrap(),
        &f.lib,
        &ids,
        BulkChanges {
            status: Some(ReadStatus::Want),
            add_shelves: vec!["Фантастика".into()],
            remove_shelves: vec!["дача".into()],
            ..BulkChanges::default()
        },
        now(),
        &mut |_, _| Ok(()),
    )
    .unwrap();
    assert_eq!(f.count("status:want"), 3);
    assert_eq!(f.count("shelf:\"=фантастика\""), 3);
    assert_eq!(f.count("shelf:дача"), 0);
    // Полка без книг остаётся (её удаляет только читатель).
    assert_eq!(
        f.tree("shelves"),
        vec![("Дача".to_string(), 0), ("Фантастика".to_string(), 3)]
    );
}

#[test]
fn catalog_renames_merges_and_removes_shelves() {
    let f = library();
    let captain = f.one("title:капитанская");
    let picnic = f.one("title:пикник");
    f.update(captain, changes(None, Some(&["Классика", "Отпуск"])));
    f.update(picnic, changes(None, Some(&["Отпуск"])));
    let mut conn = f.lib.connect().unwrap();
    let mut tick = |_: u64, _: u64| Ok(());

    let items = f
        .lib
        .read(|c| catalog::items(c, Category::Shelves))
        .unwrap();
    assert_eq!(
        items
            .iter()
            .map(|i| (i.name.as_str(), i.count))
            .collect::<Vec<_>>(),
        vec![("Классика", 1), ("Отпуск", 2)]
    );

    // Переименование.
    let r = catalog::rename(
        &mut conn,
        &f.lib,
        Category::Shelves,
        "Классика",
        "Русская классика",
        now(),
        &mut tick,
    )
    .unwrap();
    assert_eq!((r.books, r.merged), (1, false));
    assert_eq!(
        f.details(captain).shelves,
        vec!["Отпуск", "Русская классика"]
    );
    assert_eq!(f.ids("shelf:русская"), vec![captain]);

    // Объединение: у книги, что была на обеих полках, остаётся одна.
    let r = catalog::rename(
        &mut conn,
        &f.lib,
        Category::Shelves,
        "Русская классика",
        "отпуск",
        now(),
        &mut tick,
    )
    .unwrap();
    assert!(r.merged);
    assert_eq!(f.details(captain).shelves, vec!["Отпуск"]);
    assert_eq!(f.count("shelf:\"=отпуск\""), 2);
    assert_eq!(
        f.lib
            .read(|c| catalog::items(c, Category::Shelves))
            .unwrap()
            .len(),
        1
    );

    // Удаление полки: книги остаются, ключ сортировки — снова «без полок».
    assert_eq!(
        catalog::remove(&mut conn, &f.lib, Category::Shelves, "ОТПУСК", now()).unwrap(),
        2
    );
    assert!(f.details(captain).shelves.is_empty());
    assert!(f.tree("shelves").is_empty());
    assert_eq!(f.count(""), 7);
    let key: String = conn
        .query_row(
            "SELECT shelves_sort FROM books WHERE id = ?1",
            [captain],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(key, "\u{10FFFF}");
    assert!(catalog::remove(&mut conn, &f.lib, Category::Shelves, "Нет такой", now()).is_err());
}

#[test]
fn merge_keeps_furthest_status_and_all_shelves() {
    let f = library();
    let captain = f.one("title:капитанская");
    let picnic = f.one("title:пикник");
    f.update(captain, changes(Some(ReadStatus::Want), Some(&["Дача"])));
    f.update(
        picnic,
        changes(Some(ReadStatus::Read), Some(&["Отпуск", "дача"])),
    );
    merge::merge_books(
        &mut f.lib.connect().unwrap(),
        &f.lib,
        captain,
        &[picnic],
        now(),
        0,
    )
    .unwrap();
    let d = f.details(captain);
    assert_eq!(d.status, ReadStatus::Read);
    assert_eq!(d.shelves, vec!["Дача", "Отпуск"]);
    assert_eq!(
        f.tree("shelves"),
        vec![("Дача".to_string(), 1), ("Отпуск".to_string(), 1)]
    );
}

#[test]
fn opf_and_csv_include_status_and_shelves() {
    let f = library();
    let captain = f.one("title:капитанская");
    f.update(
        captain,
        changes(Some(ReadStatus::Read), Some(&["Отпуск", "Классика"])),
    );
    let conn = f.lib.connect().unwrap();
    let (_, xml) = opf::render(&conn, &f.lib, captain).unwrap();
    assert!(
        xml.contains("<meta name=\"burmareader:status\" content=\"read\"/>"),
        "{xml}"
    );
    assert!(xml.contains("<meta name=\"burmareader:shelf\" content=\"Классика\"/>"));
    assert!(xml.contains("<meta name=\"burmareader:shelf\" content=\"Отпуск\"/>"));

    let out = tempfile::tempdir().unwrap();
    let target = out.path().join("books.csv");
    export::export_csv(
        &conn,
        &[captain],
        &target,
        &Default::default(),
        &mut |_, _| Ok(()),
    )
    .unwrap();
    let csv = std::fs::read_to_string(&target).unwrap();
    let mut lines = csv.lines();
    assert!(lines.next().unwrap().contains(";Статус;Полки"));
    assert!(
        lines
            .next()
            .unwrap()
            .contains(";Прочитано;Классика, Отпуск"),
        "{csv}"
    );
}

fn session(id: Option<i64>, active_s: i64, percents: (f64, f64), pages: i64) -> SessionData {
    let started_at = 1_764_590_400_000;
    SessionData {
        id,
        started_at,
        ended_at: started_at + active_s * 1000 + 5_000,
        active_ms: active_s * 1000,
        start_percent: percents.0,
        end_percent: percents.1,
        bytes: pages * 2_000,
        chars: pages * 1_000,
        pages,
        book_bytes: 100_000,
    }
}

#[test]
fn reading_sessions_change_status() {
    let f = library();
    let id = f.one("title:капитанская");
    let conn = f.lib.connect().unwrap();
    let save =
        |s: &SessionData| reading::save_session_and_status(&conn, id, BookFormat::Epub, s).unwrap();
    let status = || shelves::status(&conn, id).unwrap();

    // Открыли и полистали 10 с — книгу ещё не читают.
    let first = save(&session(None, 10, (0.0, 0.01), 2));
    assert_eq!(first.status, None);
    assert_eq!(status(), ReadStatus::None);
    // Та же сессия набрала 40 с — «Читаю».
    let s = save(&session(Some(first.id), 40, (0.0, 0.03), 6));
    assert_eq!(s.id, first.id);
    assert_eq!(
        s.status,
        Some(StatusChange {
            from: ReadStatus::None,
            to: ReadStatus::Reading
        })
    );
    // Читатель снял статус — следующее сохранение той же сессии его не возвращает.
    assert!(shelves::set_status(&conn, id, ReadStatus::None, now()).unwrap());
    assert_eq!(
        save(&session(Some(first.id), 90, (0.0, 0.05), 10)).status,
        None
    );
    assert_eq!(status(), ReadStatus::None);

    // Дочитал листанием до конца — «Прочитано».
    let end = save(&session(None, 120, (0.9, 0.99), 30));
    assert_eq!(
        end.status,
        Some(StatusChange {
            from: ReadStatus::None,
            to: ReadStatus::Read
        })
    );
    assert_eq!(status(), ReadStatus::Read);
    // Перечитывание прочитанной книги статус не понижает.
    assert_eq!(save(&session(None, 60, (0.1, 0.2), 10)).status, None);
    assert_eq!(status(), ReadStatus::Read);

    // «Хочу» → «Читаю»; переход в конец без листания книгу прочитанной не делает.
    shelves::set_status(&conn, id, ReadStatus::Want, now()).unwrap();
    assert_eq!(save(&session(None, 0, (0.2, 0.99), 0)).status, None);
    assert_eq!(status(), ReadStatus::Want);
    let s = save(&session(None, 31, (0.2, 0.25), 3));
    assert_eq!(s.status.map(|c| c.to), Some(ReadStatus::Reading));
    // Книгу открыли уже в самом конце: статус не меняется.
    shelves::set_status(&conn, id, ReadStatus::Reading, now()).unwrap();
    assert_eq!(save(&session(None, 5, (0.985, 0.99), 1)).status, None);
}

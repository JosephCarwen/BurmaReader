//! Словари: поиск словарей в папке, индекс, поиск слова и статьи в HTML.

mod common;

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use burmareader_lib::dict::{self, Lookup, Prefs, Readers, Store};

/// Копия тестовых словарей (тесты меняют папку) и пустой кэш для индекса.
struct Setup {
    folder: tempfile::TempDir,
    cache: tempfile::TempDir,
    store: Store,
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn setup() -> Setup {
    let folder = tempfile::tempdir().unwrap();
    copy_dir(&common::fixtures().join("dict"), folder.path());
    let cache = tempfile::tempdir().unwrap();
    let store = Store::new(cache.path());
    let s = Setup {
        folder,
        cache,
        store,
    };
    assert!(s.sync());
    s
}

impl Setup {
    fn sync(&self) -> bool {
        dict::sync(
            &self.store,
            self.folder.path(),
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap()
    }

    fn lookup_with(&self, prefs: &Prefs, query: &str) -> Lookup {
        let conn = self.store.open().unwrap();
        dict::lookup(&conn, &mut Readers::default(), prefs, query).unwrap()
    }

    fn lookup(&self, query: &str) -> Lookup {
        self.lookup_with(&Prefs::default(), query)
    }

    fn ids(&self) -> Vec<(String, i64)> {
        let conn = self.store.open().unwrap();
        let mut list: Vec<(String, i64)> = dict::list(&conn, &Prefs::default())
            .unwrap()
            .into_iter()
            .map(|d| (d.path, d.id))
            .collect();
        list.sort();
        list
    }
}

fn headwords(result: &Lookup) -> Vec<(String, String)> {
    result
        .articles
        .iter()
        .map(|a| (a.dict.clone(), a.headword.clone()))
        .collect()
}

#[test]
fn scan_finds_dictionaries_in_subfolders() {
    let dir = common::fixtures().join("dict");
    let found: Vec<String> = dict::scan(&dir).into_iter().map(|f| f.path).collect();
    assert_eq!(
        found,
        [
            "broken/broken.ifo",
            "en-ru.ifo",
            "ru-en.dsl",
            "sub/de-ru.dsl.dz",
            "xdxf/cats.ifo"
        ]
    );
}

#[test]
fn indexes_names_languages_and_errors() {
    let s = setup();
    let conn = s.store.open().unwrap();
    let list = dict::list(&conn, &Prefs::default()).unwrap();
    let by_path = |path: &str| list.iter().find(|d| d.path == path).unwrap();
    assert_eq!(by_path("en-ru.ifo").name, "Test English-Russian");
    assert_eq!(by_path("en-ru.ifo").entries, 8);
    let ru = by_path("ru-en.dsl");
    assert_eq!(ru.name, "Тестовый русско-английский");
    assert_eq!(ru.lang_from.as_deref(), Some("Russian"));
    assert_eq!(ru.lang_to.as_deref(), Some("English"));
    assert_eq!(ru.entries, 9);
    assert_eq!(ru.format, "UTF-16LE");
    let de = by_path("sub/de-ru.dsl.dz");
    assert_eq!(de.name, "Testwörterbuch");
    assert_eq!(de.format, "UTF-8");
    assert!(by_path("broken/broken.ifo").error.is_some());
    assert!(by_path("xdxf/cats.ifo").error.is_none());
}

#[test]
fn finds_word_ignoring_case_and_punctuation() {
    let s = setup();
    let result = s.lookup("  Book, ");
    assert_eq!(result.query, "Book");
    assert_eq!(
        headwords(&result),
        [("en-ru.ifo".to_string(), "book".to_string())]
    );
    assert_eq!(result.articles[0].dict_name, "Test English-Russian");
    assert_eq!(
        result.articles[0].html,
        "<div><b>книга</b>; <i>v.</i> заказывать</div>"
    );
    assert_eq!(
        headwords(&s.lookup("london")),
        [("en-ru.ifo".into(), "London".into())]
    );
}

#[test]
fn finds_base_forms() {
    let s = setup();
    for (query, headword) in [
        ("books", "book"),
        ("went", "go"),
        ("children", "child"),
        ("studied", "study"),
        ("looked after", "look after"),
        ("книги", "книга"),
        ("учится", "учиться"),
        ("дня", "день"),
        ("красного", "красный"),
        ("временем", "время"),
    ] {
        let result = s.lookup(query);
        assert_eq!(
            result.articles.first().map(|a| a.headword.as_str()),
            Some(headword),
            "{query}"
        );
    }
}

#[test]
fn folds_yo_and_stress() {
    let s = setup();
    for query in ["ёлка", "елка", "Ёлки", "е\u{301}лка"] {
        let result = s.lookup(query);
        assert_eq!(result.articles.len(), 1, "{query}");
        assert_eq!(result.articles[0].headword, "ёлка");
    }
}

#[test]
fn synonyms_show_main_article() {
    let s = setup();
    let result = s.lookup("colour");
    assert_eq!(headwords(&result), [("en-ru.ifo".into(), "color".into())]);
    assert_eq!(result.articles[0].html, "<div>цвет</div>");
}

#[test]
fn reads_dictzip_across_chunks() {
    let s = setup();
    let result = s.lookup("study");
    assert_eq!(
        result.articles[0].html,
        "<div><b>study</b> <i>n.</i> 1) изучение, исследование; 2) научные занятия; \
         3) кабинет; <i>v.</i> изучать, исследовать, учиться, заниматься</div>"
    );
}

#[test]
fn renders_dsl_markup() {
    let s = setup();
    let result = s.lookup("книга");
    assert_eq!(
        result.articles[0].html,
        "<div class=\"m1\"><span class=\"trn\">book</span></div>\
         <div class=\"m2\"><span class=\"ex\"><span class=\"lang\">книга рекордов</span> — record book</span></div>\
         <div class=\"m1\">см. <a href=\"bword://том\">том</a></div>"
    );
    let red = s.lookup("красный");
    assert_eq!(
        red.articles[0].html,
        "<div class=\"m1\"><font color=\"red\">red</font></div>"
    );
    // Комментарий {{…}} не показывается.
    assert_eq!(
        s.lookup("время").articles[0].html,
        "<div class=\"m1\"><span class=\"trn\">time</span> </div>"
    );
}

#[test]
fn dsl_headword_variants_and_subentries() {
    let s = setup();
    assert_eq!(s.lookup("абзацы").articles[0].headword, "абзацы");
    assert_eq!(s.lookup("абзац").articles[0].headword, "абзац");
    // Несколько заголовков у одной статьи, неиндексируемая часть {…} не ищется.
    assert_eq!(s.lookup("томик").articles.len(), 1);
    assert!(s.lookup("уменьш").articles.is_empty());
    // Подстатья «@ читать вслух» ведёт к статье.
    let aloud = s.lookup("читать вслух");
    assert_eq!(aloud.articles.len(), 1);
    assert!(
        aloud.articles[0]
            .html
            .contains("<div class=\"sub\"><b>читать вслух</b></div>")
    );
    // DSL в UTF-8 в обычном gzip во вложенной папке.
    assert_eq!(s.lookup("Autos").articles[0].headword, "Autos");
    assert_eq!(s.lookup("gehen").articles[0].headword, "gehen");
    assert!(s.lookup("gegangen").articles.is_empty());
}

#[test]
fn xdxf_articles() {
    let s = setup();
    let result = s.lookup("cat");
    assert_eq!(
        result.articles[0].html,
        "<div><b class=\"k\">cat</b> <span class=\"t\">[kæt]</span> \
         <span class=\"trn\">кошка</span>, см. <a href=\"bword://dog\">dog</a></div>"
    );
}

#[test]
fn phrase_falls_back_to_words_and_suggestions() {
    let s = setup();
    let phrase = s.lookup("книга, красный цветок");
    assert!(phrase.articles.is_empty());
    assert_eq!(phrase.words, ["книга", "красный", "цветок"]);
    assert!(phrase.suggestions.is_empty());
    let typo = s.lookup("bookz");
    assert!(typo.articles.is_empty());
    assert_eq!(typo.suggestions, ["book"]);
    assert!(s.lookup("zzz").suggestions.is_empty());
}

#[test]
fn disabled_and_ordered_dictionaries() {
    let s = setup();
    let both = s.lookup("test");
    assert_eq!(
        headwords(&both),
        [
            ("en-ru.ifo".to_string(), "test".to_string()),
            ("sub/de-ru.dsl.dz".to_string(), "test".to_string())
        ]
    );
    assert_eq!(both.dictionaries, 4);
    let prefs = Prefs {
        order: vec!["sub/de-ru.dsl.dz".into()],
        ..Prefs::default()
    };
    assert_eq!(
        s.lookup_with(&prefs, "test").articles[0].dict,
        "sub/de-ru.dsl.dz"
    );
    let prefs = Prefs {
        disabled: ["en-ru.ifo".to_string()].into_iter().collect(),
        ..Prefs::default()
    };
    let one = s.lookup_with(&prefs, "test");
    assert_eq!(one.articles.len(), 1);
    assert_eq!(one.dictionaries, 3);
}

#[test]
fn resync_indexes_only_changed_dictionaries() {
    let s = setup();
    let before = s.ids();
    assert!(!s.sync(), "ничего не изменилось");
    assert_eq!(s.ids(), before);

    // Изменился один словарь: заново индексируется только он.
    let path = s.folder.path().join("ru-en.dsl");
    let mut bytes = fs::read(&path).unwrap();
    bytes.extend(dict_text("\r\nмир\r\n\t[m1]world[/m]\r\n"));
    fs::write(&path, bytes).unwrap();
    assert!(s.sync());
    let after = s.ids();
    for ((path, old), (_, new)) in before.iter().zip(&after) {
        assert_eq!(old != new, path == "ru-en.dsl", "{path}");
    }
    assert_eq!(s.lookup("мира").articles[0].headword, "мир");

    // Словарь удалили из папки — его нет и в индексе.
    fs::remove_file(s.folder.path().join("sub").join("de-ru.dsl.dz")).unwrap();
    assert!(s.sync());
    assert!(s.lookup("Haus").articles.is_empty());
    assert_eq!(s.ids().len(), before.len() - 1);
    drop(s.cache);
}

fn dict_text(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn other_folder_clears_index() {
    let s = setup();
    let empty = tempfile::tempdir().unwrap();
    assert!(dict::sync(&s.store, empty.path(), &AtomicBool::new(false), &mut |_| {}).unwrap());
    assert!(s.ids().is_empty());
    assert_eq!(s.lookup("book").dictionaries, 0);
}

#[test]
fn opens_new_index_from_two_threads() {
    for _ in 0..20 {
        let cache = tempfile::tempdir().unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let threads: Vec<_> = (0..2)
            .map(|_| {
                let barrier = barrier.clone();
                let path = cache.path().to_path_buf();
                std::thread::spawn(move || {
                    barrier.wait();
                    Store::new(&path)
                        .open()
                        .map(drop)
                        .map_err(|e| e.to_string())
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap().unwrap();
        }
    }
}

#[test]
fn cancelled_sync_leaves_no_partial_dictionary() {
    let s = setup();
    let other = tempfile::tempdir().unwrap();
    copy_dir(&common::fixtures().join("dict"), &other.path().join("copy"));
    let cancel = AtomicBool::new(true);
    let result = dict::sync(&s.store, other.path(), &cancel, &mut |_| {});
    assert!(result.is_err());
    assert!(s.ids().is_empty());
}

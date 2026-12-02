//! Словари StarDict и Lingvo DSL: поиск словарей в папке, индекс в SQLite, поиск слова.
//!
//! Сами словари не копируются: индекс (слово → место статьи в файле словаря) лежит в кэше
//! программы (`dictionaries.db`, index.rs), статья при поиске читается из файла словаря (у .dz —
//! сжатый кусок, dictzip.rs) и переводится в HTML (stardict.rs, dsl.rs). HTML очищает читалка
//! (src/reader/sanitize.ts): статьи словарей — чужие данные.

pub mod dictzip;
pub mod dsl;
mod html;
mod index;
pub mod morph;
pub(crate) mod service;
pub mod stardict;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use rusqlite::Connection;
use serde::Serialize;

use crate::error::{Error, Result};
use dictzip::DataFile;
pub use index::{DictRow, Store};

/// Глубина вложенных папок, в которых ищутся словари.
const MAX_DEPTH: usize = 6;
/// Статей в ответе не больше этого.
const MAX_ARTICLES: usize = 40;
/// Кроме самого слова — не больше стольких начальных форм (у русских слов их бывает несколько).
const MAX_FORMS: usize = 3;
/// Длина запроса, знаков: выделили абзац — ищется его начало.
const MAX_QUERY: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    StarDict,
    Dsl,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::StarDict => "stardict",
            Kind::Dsl => "dsl",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "stardict" => Some(Kind::StarDict),
            "dsl" => Some(Kind::Dsl),
            _ => None,
        }
    }
}

/// Словарь в папке.
#[derive(Debug, Clone)]
pub struct Found {
    /// Путь главного файла (.ifo, .dsl, .dsl.dz) относительно папки, через «/».
    pub path: String,
    pub kind: Kind,
    pub main: PathBuf,
    /// Размеры и время изменения файлов словаря: изменились — словарь индексируется заново.
    pub stamp: String,
    /// Вес в прогрессе индексации — размер индексируемого файла.
    pub weight: u64,
}

/// Итог индексации словаря.
#[derive(Debug, Clone, Default)]
pub struct Indexed {
    pub name: String,
    pub lang_from: Option<String>,
    pub lang_to: Option<String>,
    /// Статей (у StarDict — слов в .idx).
    pub entries: u64,
    /// У StarDict — sametypesequence, у DSL — кодировка.
    pub format: String,
}

/// Куда парсер отдаёт слова: слово, заголовок статьи (если это не само слово — у синонимов),
/// начало и длина статьи в данных словаря.
pub type AddWord<'a> = dyn FnMut(&str, Option<&str>, u64, u64) -> Result<()> + 'a;
/// Прогресс индексации словаря: сделано и всего (в байтах файла).
pub type IndexProgress<'a> = dyn FnMut(u64, u64) + 'a;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: u64,
    pub total: u64,
    /// Словарь, который индексируется сейчас.
    pub name: String,
}

/// Выбор пользователя: выключенные словари и порядок (пути относительно папки).
#[derive(Debug, Clone, Default)]
pub struct Prefs {
    pub disabled: HashSet<String>,
    pub order: Vec<String>,
}

impl Prefs {
    /// Место словаря в порядке: названные — по порядку, остальные — после них.
    fn rank(&self, path: &str) -> usize {
        self.order
            .iter()
            .position(|p| p == path)
            .unwrap_or(self.order.len())
    }

    /// Словари по порядку пользователя (не названные в порядке — по имени).
    pub fn sort(&self, dicts: &mut [DictRow]) {
        dicts.sort_by(|a, b| {
            self.rank(&a.path)
                .cmp(&self.rank(&b.path))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.path.cmp(&b.path))
        });
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Article {
    /// Путь словаря относительно папки.
    pub dict: String,
    pub dict_name: String,
    pub headword: String,
    pub html: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Lookup {
    /// Что искали (без знаков по краям).
    pub query: String,
    pub articles: Vec<Article>,
    /// Ничего не нашлось — похожие слова словарей.
    pub suggestions: Vec<String>,
    /// Не нашлась фраза — её слова по отдельности.
    pub words: Vec<String>,
    /// Включённых словарей с индексом.
    pub dictionaries: usize,
    /// Идёт индексация (словарей может стать больше).
    pub indexing: bool,
}

/// Открытые файлы словарей (id словаря → файл), пока открыта читалка.
#[derive(Default)]
pub struct Readers(HashMap<i64, DataFile>);

impl Readers {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    fn read(&mut self, dict: &DictRow, pos: u64, len: u64) -> Result<Vec<u8>> {
        let file = match self.0.entry(dict.id) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(DataFile::open(Path::new(&dict.data))?)
            }
        };
        file.read_at(pos, len)
    }
}

/// Словари в папке и вложенных папках.
pub fn scan(folder: &Path) -> Vec<Found> {
    let mut found = Vec::new();
    walk(folder, folder, 0, &mut found);
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<Found>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if depth < MAX_DEPTH {
                walk(root, &path, depth + 1, out);
            }
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let kind = if name.ends_with(".ifo") {
            Kind::StarDict
        } else if (name.ends_with(".dsl") || name.ends_with(".dsl.dz"))
            && !name.contains("_abrv.dsl")
        {
            Kind::Dsl
        } else {
            continue;
        };
        let files = match kind {
            Kind::StarDict => stardict::files(&path),
            Kind::Dsl => vec![path.clone()],
        };
        let mut stamp = String::new();
        for file in &files {
            if let Ok(meta) = fs::metadata(file) {
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs());
                stamp.push_str(&format!("{}:{};", meta.len(), modified));
            }
        }
        let weight = match kind {
            Kind::StarDict => stardict::index_file(&path),
            Kind::Dsl => Some(path.clone()),
        }
        .and_then(|p| fs::metadata(p).ok())
        .map_or(1, |m| m.len().max(1));
        out.push(Found {
            path: relative(root, &path),
            kind,
            main: path,
            stamp,
            weight,
        });
    }
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Приводит индекс в соответствие с папкой: убирает исчезнувшие словари, индексирует новые
/// и изменившиеся (неизменённые не трогает). true — индекс изменился.
pub fn sync(
    store: &Store,
    folder: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&Progress),
) -> Result<bool> {
    let mut conn = store.open()?;
    let mut changed = store.set_folder(&mut conn, Some(folder))?;
    let found = scan(folder);
    let existing = index::stamps(&conn)?;
    for (path, (id, _)) in &existing {
        if !found.iter().any(|f| &f.path == path) {
            store.remove(&mut conn, *id)?;
            changed = true;
        }
    }
    let todo: Vec<&Found> = found
        .iter()
        .filter(|f| {
            existing
                .get(&f.path)
                .is_none_or(|(_, stamp)| stamp != &f.stamp)
        })
        .collect();
    if todo.is_empty() {
        return Ok(changed);
    }
    let total: u64 = todo.iter().map(|f| f.weight).sum();
    let mut state = Progress {
        done: 0,
        total,
        name: String::new(),
    };
    for found in todo {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        if let Some((id, _)) = existing.get(&found.path) {
            store.remove(&mut conn, *id)?;
        }
        state.name = display_name(&found.path);
        progress(&state);
        let base = state.done;
        let weight = found.weight;
        {
            let state = &mut state;
            let progress = &mut *progress;
            store.index(&mut conn, found, cancel, &mut |done, all| {
                state.done = base + (weight as f64 * done as f64 / all.max(1) as f64) as u64;
                progress(state);
            })?;
        }
        state.done = base + weight;
    }
    state.done = total;
    progress(&state);
    store.checkpoint(&conn);
    Ok(true)
}

/// Папки словарей больше нет в настройках: индекс пуст.
pub fn clear(store: &Store) -> Result<bool> {
    let mut conn = store.open()?;
    store.set_folder(&mut conn, None)
}

/// Имя словаря, пока его описание не прочитано: имя файла без расширения.
fn display_name(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    let lower = file.to_lowercase();
    for ext in [".dsl.dz", ".dsl", ".ifo"] {
        if lower.ends_with(ext) {
            return file[..file.len() - ext.len()].to_string();
        }
    }
    file.to_string()
}

/// Индексированные словари (с ошибками тоже), по порядку пользователя.
pub fn list(conn: &Connection, prefs: &Prefs) -> Result<Vec<DictRow>> {
    let mut dicts = index::dicts(conn)?;
    prefs.sort(&mut dicts);
    Ok(dicts)
}

/// Ищет слово во включённых словарях: само слово, а если его нет — и начальные формы.
pub fn lookup(
    conn: &Connection,
    readers: &mut Readers,
    prefs: &Prefs,
    query: &str,
) -> Result<Lookup> {
    let query = clean_query(query);
    let mut dicts = list(conn, prefs)?;
    dicts.retain(|d| d.error.is_none() && d.entries > 0 && !prefs.disabled.contains(&d.path));
    let mut result = Lookup {
        query: query.clone(),
        dictionaries: dicts.len(),
        ..Lookup::default()
    };
    let key = morph::fold(&query);
    if key.is_empty() || dicts.is_empty() {
        return Ok(result);
    }
    let order: HashMap<i64, usize> = dicts.iter().enumerate().map(|(i, d)| (d.id, i)).collect();
    let candidates = morph::candidates(&key);
    let mut rows = index::find(conn, &candidates)?;
    rows.retain(|r| order.contains_key(&r.dict));
    // Само слово и не больше MAX_FORMS начальных форм (в порядке их правил).
    let rank: HashMap<&str, usize> = candidates
        .iter()
        .enumerate()
        .map(|(i, c)| (c.as_str(), i))
        .collect();
    let mut keys: Vec<usize> = rows
        .iter()
        .filter_map(|r| rank.get(r.key.as_str()).copied())
        .collect();
    keys.sort_unstable();
    keys.dedup();
    let allowed: HashSet<usize> = keys
        .iter()
        .copied()
        .filter(|&k| k > 0)
        .take(MAX_FORMS)
        .chain(std::iter::once(0))
        .collect();
    rows.retain(|r| {
        rank.get(r.key.as_str())
            .is_some_and(|k| allowed.contains(k))
    });
    rows.sort_by_key(|r| (order[&r.dict], rank[r.key.as_str()], r.pos));
    rows.dedup_by_key(|r| (r.dict, r.pos));
    let by_id: HashMap<i64, &DictRow> = dicts.iter().map(|d| (d.id, d)).collect();
    for row in rows.iter().take(MAX_ARTICLES) {
        let dict = by_id[&row.dict];
        let bytes = match readers.read(dict, row.pos, row.len) {
            Ok(bytes) => bytes,
            Err(e) => {
                eprintln!("dictionary {}: {e}", dict.path);
                continue;
            }
        };
        let headword = row.word.clone().unwrap_or_else(|| row.key.clone());
        let html = match dict.kind {
            Kind::StarDict => stardict::article_html(&bytes, &dict.format),
            Kind::Dsl => dsl::article_html(&bytes, dsl::encoding(&dict.format), &headword),
        };
        result.articles.push(Article {
            dict: dict.path.clone(),
            dict_name: dict.name.clone(),
            headword,
            html,
        });
    }
    if result.articles.is_empty() {
        let words: Vec<String> = query
            .split_whitespace()
            .map(clean_query)
            .filter(|w| w.chars().any(char::is_alphanumeric))
            .collect();
        if words.len() > 1 {
            // Фраза: её слова по отдельности (похожие слова повторяли бы первое из них).
            let mut seen = HashSet::new();
            result.words = words
                .into_iter()
                .filter(|w| seen.insert(morph::fold(w)))
                .collect();
        } else {
            let ids: Vec<i64> = dicts.iter().map(|d| d.id).collect();
            result.suggestions = index::suggest(conn, &key, &ids)?;
        }
    }
    Ok(result)
}

/// Запрос без знаков по краям («слово,» → «слово»), пробелы — по одному.
pub fn clean_query(query: &str) -> String {
    let trimmed = query.trim_matches(|c: char| !c.is_alphanumeric());
    let mut out = String::with_capacity(trimmed.len());
    for (i, word) in trimmed.split_whitespace().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(word);
    }
    match out.char_indices().nth(MAX_QUERY) {
        Some((cut, _)) => out[..cut].trim_end().to_string(),
        None => out,
    }
}

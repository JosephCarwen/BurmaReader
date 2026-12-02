//! Замер словарей: создаёт два больших словаря (StarDict и DSL в dictzip), индексирует их
//! и ищет слова, как читалка.
//!
//!     cargo run --release --example bench_dict -- ../bench-data/dict-bench [статей]

#[path = "common/dict_writer.rs"]
mod dict_writer;

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use burmareader_lib::dict::{self, Prefs, Readers, Store};
use dict_writer::StarEntry;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn word(rng: &mut Rng, syllables: &[&str]) -> String {
    let n = 2 + rng.below(3);
    (0..n)
        .map(|_| syllables[rng.below(syllables.len())])
        .collect()
}

const EN: &[&str] = &[
    "ba", "ker", "lo", "mi", "tion", "str", "an", "pre", "ous", "ing", "el", "con", "ta", "ri",
    "ble",
];
const RU: &[&str] = &[
    "ка", "ро", "ви", "сто", "ла", "пре", "ние", "ть", "ов", "ми", "за", "да", "ре", "ко", "ль",
];

fn percentile(sorted: &[f64], p: f64) -> f64 {
    sorted[((sorted.len() as f64 - 1.0) * p).round() as usize]
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let root = Path::new(
        args.get(1)
            .map(String::as_str)
            .unwrap_or("../bench-data/dict-bench"),
    )
    .to_path_buf();
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(200_000);
    let folder = root.join("dicts");
    let cache = root.join("cache");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&folder)?;

    let started = Instant::now();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut en_words = Vec::with_capacity(count);
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let w = format!(
            "{}{}",
            word(&mut rng, EN),
            if i % 7 == 0 { "s" } else { "" }
        );
        let article = format!(
            "<b>{w}</b> <i>n.</i> 1) {} {}; 2) {} — <i>пример:</i> a {w} of {}",
            word(&mut rng, RU),
            word(&mut rng, RU),
            word(&mut rng, RU),
            word(&mut rng, EN)
        );
        let mut entry = StarEntry::new(&w, &article);
        if i % 10 == 0 {
            entry.synonyms.push(format!("{w}ed"));
        }
        en_words.push(w);
        entries.push(entry);
    }
    dict_writer::write_stardict(
        &folder,
        "big-en-ru",
        "Big English-Russian",
        "h",
        entries,
        Some(58315),
    )?;
    let mut ru_words = Vec::with_capacity(count);
    let mut dsl = String::from(
        "#NAME\t\"Большой русско-английский\"\r\n#INDEX_LANGUAGE\t\"Russian\"\r\n#CONTENTS_LANGUAGE\t\"English\"\r\n\r\n",
    );
    for _ in 0..count {
        let w = word(&mut rng, RU);
        dsl.push_str(&format!(
            "{w}\r\n\t[m1][b]1.[/b] [trn]{}[/trn], [trn]{}[/trn][/m]\r\n\t[m2][ex][lang id=1049]~ {}[/lang] — {}[/ex][/m]\r\n\t[m1]см. [ref]{}[/ref][/m]\r\n\r\n",
            word(&mut rng, EN),
            word(&mut rng, EN),
            word(&mut rng, RU),
            word(&mut rng, EN),
            word(&mut rng, RU)
        ));
        ru_words.push(w);
    }
    let utf16 = dict_writer::utf16le(&dsl);
    fs::write(
        folder.join("big-ru-en.dsl.dz"),
        dict_writer::dictzip(&utf16, 58315, "big-ru-en.dsl")?,
    )?;
    println!(
        "словари созданы за {:.1} с: StarDict {count} статей, DSL {count} статей ({:.0} МБ UTF-16)",
        started.elapsed().as_secs_f64(),
        utf16.len() as f64 / 1e6
    );

    let store = Store::new(&cache);
    let started = Instant::now();
    dict::sync(&store, &folder, &AtomicBool::new(false), &mut |_| {})?;
    let index_secs = started.elapsed().as_secs_f64();
    let db_size = fs::metadata(cache.join("dictionaries.db"))?.len();
    println!(
        "индексация: {index_secs:.1} с, индекс {:.0} МБ",
        db_size as f64 / 1e6
    );

    let started = Instant::now();
    let changed = dict::sync(&store, &folder, &AtomicBool::new(false), &mut |_| {})?;
    println!(
        "проверка папки без изменений: {:.1} мс (изменения: {changed})",
        started.elapsed().as_secs_f64() * 1000.0
    );

    let conn = store.open()?;
    let mut readers = Readers::default();
    let prefs = Prefs::default();
    let mut queries: Vec<String> = Vec::new();
    for i in 0..1000 {
        queries.push(match i % 5 {
            0 => en_words[rng.below(count)].clone(),
            1 => format!("{}s", en_words[rng.below(count)]),
            2 => ru_words[rng.below(count)].clone(),
            3 => format!("{}ами", ru_words[rng.below(count)]),
            _ => word(&mut rng, EN) + "zq",
        });
    }
    let first = Instant::now();
    dict::lookup(&conn, &mut readers, &prefs, &queries[0])?;
    println!(
        "первый поиск: {:.2} мс",
        first.elapsed().as_secs_f64() * 1000.0
    );
    let mut times = Vec::new();
    let mut found = 0;
    for q in &queries {
        let t = Instant::now();
        let result = dict::lookup(&conn, &mut readers, &prefs, q)?;
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        if !result.articles.is_empty() {
            found += 1;
        }
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!(
        "поиск слова ({} запросов, найдено {found}): медиана {:.2} мс, p95 {:.2} мс, макс {:.2} мс",
        times.len(),
        percentile(&times, 0.5),
        percentile(&times, 0.95),
        times[times.len() - 1]
    );
    Ok(())
}

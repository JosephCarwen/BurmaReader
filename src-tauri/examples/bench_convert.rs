//! Время преобразования книг (crate::convert): каждая книга — в каждый выход (медиана и худший
//! из нескольких прогонов, отдельно разбор и сборка) и 100 преобразований параллельно, как
//! задание «Преобразовать» на сотне книг.
//!
//! `cargo run --release --example bench_convert -- <книга или папка>...`

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use burmareader_lib::convert;
use burmareader_lib::formats::Format;
use burmareader_lib::formats::embed::Metadata;
use rayon::prelude::*;

const RUNS: usize = 5;
const PARALLEL: usize = 100;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn main() {
    let mut books = Vec::new();
    for arg in std::env::args_os().skip(1).map(PathBuf::from) {
        let paths: Vec<PathBuf> = if arg.is_dir() {
            let mut list: Vec<PathBuf> = fs::read_dir(&arg)
                .expect("папка")
                .filter_map(|e| e.ok().map(|e| e.path()))
                .collect();
            list.sort();
            list
        } else {
            vec![arg]
        };
        for path in paths {
            if let Some(format) = Format::detect(&path)
                && matches!(format, Format::Epub | Format::Fb2 | Format::Fbz)
            {
                books.push((path, format));
            }
        }
    }
    if books.is_empty() {
        eprintln!("bench_convert -- <книга EPUB/FB2/FB2.ZIP или папка>...");
        std::process::exit(2);
    }
    let meta = Metadata {
        title: "Замер".into(),
        authors: vec![("Автор Замеров".into(), "Замеров, Автор".into())],
        language: Some("ru".into()),
        ..Metadata::default()
    };

    for (path, from) in &books {
        let name = path.file_name().unwrap().to_string_lossy();
        let size = fs::metadata(path).unwrap().len() / 1024;
        for to in convert::TARGETS {
            if !convert::can_convert(*from, to) {
                continue;
            }
            let mut times = Vec::new();
            let mut out = 0;
            for _ in 0..RUNS {
                let t = Instant::now();
                out = convert::convert(path, *from, to, &meta, None)
                    .unwrap()
                    .len();
                times.push(ms(t));
            }
            times.sort_by(f64::total_cmp);
            let t = Instant::now();
            let book = convert::read(path, *from).unwrap();
            let read = ms(t);
            let t = Instant::now();
            convert::write(&book, to, &meta, None).unwrap();
            let write = ms(t);
            println!(
                "{name} ({size} КБ) → {to:?} ({} КБ): медиана {:.0} мс, худший {:.0} мс; разбор {read:.0} мс, сборка {write:.0} мс, разделов {}",
                out / 1024,
                times[RUNS / 2],
                times[RUNS - 1],
                book.sections.len(),
            );
        }
    }

    let threads =
        std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1).max(1));
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    for (path, from) in books.iter().take(2) {
        let to = if *from == Format::Epub {
            Format::Fb2
        } else {
            Format::Epub
        };
        let name = path.file_name().unwrap().to_string_lossy();
        let t = Instant::now();
        pool.install(|| {
            (0..PARALLEL).into_par_iter().for_each(|_| {
                convert::convert(path, *from, to, &meta, None).unwrap();
            });
        });
        println!(
            "{PARALLEL} × {name} → {to:?} параллельно ({threads} потоков): {:.1} с",
            ms(t) / 1000.0
        );
    }
}

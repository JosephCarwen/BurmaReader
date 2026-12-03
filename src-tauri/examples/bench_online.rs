//! Поиск метаданных в интернете по-настоящему: когда ответил каждый источник, что нашлось,
//! и сколько скачивается обложка лучшего кандидата.
//!
//! cargo run --release --example bench_online -- "Название" "Автор" [ISBN] [адрес OPDS]

use std::sync::mpsc;
use std::time::Instant;

use burmareader_lib::online::{Event, OnlineSettings, Query, Service};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let query = Query {
        title: args.first().cloned().unwrap_or_default(),
        authors: args
            .get(1)
            .cloned()
            .into_iter()
            .filter(|a| !a.is_empty())
            .collect(),
        isbn: args.get(2).cloned().filter(|i| !i.is_empty()),
    };
    let settings = OnlineSettings {
        disabled: Vec::new(),
        opds_url: args.get(3).cloned().unwrap_or_default(),
    };
    println!("{query:?}");
    let service = Service::default();
    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    let id = service
        .start(&settings, query, move |event| {
            let _ = tx.send((start.elapsed(), event));
        })
        .id;
    let mut covers = Vec::new();
    for (at, event) in rx {
        let ms = at.as_secs_f64() * 1000.0;
        match event {
            Event::Found {
                source,
                name,
                candidates,
            } => {
                println!(
                    "\n{source:?} {} — {ms:.0} мс, найдено {}",
                    name.unwrap_or_default(),
                    candidates.len()
                );
                for c in candidates.iter().take(3) {
                    println!(
                        "  [{:.2}] {} — {} | {} | {} | ISBN {} | {} | серия {} | теги {} | обложка {} | описание {} зн.",
                        c.score,
                        c.title,
                        c.authors.join(", "),
                        c.published.as_deref().unwrap_or("-"),
                        c.publisher.as_deref().unwrap_or("-"),
                        c.isbn.as_deref().unwrap_or("-"),
                        c.language.as_deref().unwrap_or("-"),
                        c.series.as_deref().unwrap_or("-"),
                        c.tags.join(", "),
                        c.has_cover,
                        c.description.as_deref().map_or(0, |d| d.chars().count()),
                    );
                }
                if let Some(c) = candidates.iter().find(|c| c.has_cover) {
                    covers.push((source, c.key));
                }
            }
            Event::Failed { source, error } => println!(
                "\n{source:?} — {ms:.0} мс, ошибка: {error} ({})",
                error.code()
            ),
            Event::Done => {
                println!("\nвсе источники — {ms:.0} мс");
                break;
            }
        }
    }
    for (source, key) in covers {
        let t = Instant::now();
        match service.cover(id, key) {
            Ok(image) => println!(
                "обложка {source:?}: {} КБ {} за {:.0} мс",
                image.bytes.len() / 1024,
                image.mime,
                t.elapsed().as_secs_f64() * 1000.0
            ),
            Err(e) => println!(
                "обложка {source:?}: {e} за {:.0} мс",
                t.elapsed().as_secs_f64() * 1000.0
            ),
        }
    }
}

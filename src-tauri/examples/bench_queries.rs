//! Время запросов ядра на готовой библиотеке (без интерфейса):
//!
//!     cargo run --release --example bench_queries -- <папка библиотеки> [повторов]
//!
//! Печатает медиану и максимум для первой страницы с числом найденных книг (то, что делает
//! интерфейс при поиске и сортировке), для глубоких страниц, выделения всех книг и дерева фильтров.

use std::path::PathBuf;
use std::time::Instant;

use burmareader_lib::library::queries::{self, Sort, SortColumn};
use burmareader_lib::library::{Library, custom};

const COLUMNS: [SortColumn; 13] = [
    SortColumn::Title,
    SortColumn::Authors,
    SortColumn::Series,
    SortColumn::Rating,
    SortColumn::Tags,
    SortColumn::Formats,
    SortColumn::Size,
    SortColumn::Added,
    SortColumn::Publisher,
    SortColumn::Published,
    SortColumn::Language,
    SortColumn::Status,
    SortColumn::Shelves,
];

const QUERIES: &[&str] = &[
    "север",
    "с",
    "тихий сад",
    "\"тихий сад\"",
    "author:иван",
    "author:\"=Иван Борисов\"",
    "tag:драконы rating:>=4",
    "-tag:роман",
    "series:хроники",
    "format:fb2",
    "language:en the",
    "description:предательстве",
    "publisher:горн",
    "publisher:\"=Издательство «Горная гавань»\"",
    "tag:драконы or tag:роман",
    "not tag:роман",
    "(author:иван or series:хроники) rating:>=3",
    "format:epub",
    "rating:>=1",
    "language:zz",
    "isbn:999999",
    "status:читаю",
    "status:true",
    "shelf:отпуск",
    "author:\"=нет такого\"",
    "#полка:\"=шкаф 1, полка 1\"",
    "#статус:=прочитано",
    "#метки:цитаты",
    "#страниц:>1000",
    "#цена:<100",
    "#моя_оценка:5",
    "#куплена:2020",
    "#прочитано:да",
    "#заметки:подарок",
    "#страниц:false",
];

fn time<T>(runs: usize, mut f: impl FnMut() -> T) -> (f64, f64) {
    f(); // прогрев
    let mut samples: Vec<f64> = (0..runs)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(f());
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    samples.sort_by(f64::total_cmp);
    (samples[samples.len() / 2], samples[samples.len() - 1])
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(
        args.get(1)
            .ok_or("usage: bench_queries <library dir> [runs]")?,
    );
    let runs: usize = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(20);
    let cache = std::env::temp_dir().join("burmareader-bench-queries");
    let lib = Library::open(&dir, &cache)?;
    let total = lib.read(queries::count_books)?;
    println!("книг: {total}, повторов: {runs}; мс: медиана / максимум");

    println!("\nсортировка, первая страница + число книг:");
    let custom_columns = lib.read(custom::list)?;
    let columns: Vec<(SortColumn, String)> = COLUMNS
        .iter()
        .map(|c| (*c, format!("{c:?}")))
        .chain(
            custom_columns
                .iter()
                .map(|c| (SortColumn::Custom(c.id), format!("#{}", c.label))),
        )
        .collect();
    for (column, name) in &columns {
        let column = *column;
        for descending in [false, true] {
            let sort = Sort { column, descending };
            let (med, max) = time(runs, || {
                lib.read(|c| queries::list_books(c, sort, "", 0, 100, None, true))
            });
            let deep_offset = (total - 100).max(0) as u32;
            let (dmed, _) = time(runs, || {
                lib.read(|c| queries::list_books(c, sort, "", deep_offset, 100, None, false))
            });
            // Страница по курсору из глубины списка.
            let page = lib.read(|c| {
                queries::list_books(
                    c,
                    sort,
                    "",
                    deep_offset.saturating_sub(100),
                    100,
                    None,
                    false,
                )
            })?;
            let cursor = page.next;
            let (kmed, _) = time(runs, || {
                lib.read(|c| {
                    queries::list_books(c, sort, "", deep_offset, 100, cursor.as_ref(), false)
                })
            });
            println!(
                "  {:<10} {:<4}  {:>6.2} / {:>6.2}   последняя страница: OFFSET {:>6.2}, курсор {}",
                name,
                if descending { "desc" } else { "asc" },
                med,
                max,
                dmed,
                if cursor.is_some() {
                    format!("{kmed:>6.2}")
                } else {
                    "     —".to_string()
                }
            );
        }
    }

    println!("\nпоиск, первая страница + число найденных (сортировка по названию и по авторам):");
    for query in QUERIES {
        let found = lib.read(|c| queries::count_matching(c, query))?;
        let (med, max) = time(runs, || {
            lib.read(|c| queries::list_books(c, Sort::default(), query, 0, 100, None, true))
        });
        let by_author = Sort {
            column: SortColumn::Authors,
            descending: false,
        };
        let (amed, _) = time(runs, || {
            lib.read(|c| queries::list_books(c, by_author, query, 0, 100, None, true))
        });
        println!("  {query:<28} {found:>6}  {med:>6.2} / {max:>6.2}   по авторам {amed:>6.2}");
    }

    println!("\nпрочее:");
    let (med, max) = time(runs, || {
        lib.read(|c| queries::book_ids(c, Sort::default(), "", 0, total as u32))
    });
    println!("  id всех книг (выделить всё)   {med:>6.2} / {max:>6.2}");
    let (med, max) = time(runs, || lib.read(|c| queries::filter_tree(c, "")));
    println!("  дерево фильтров                {med:>6.2} / {max:>6.2}");
    // Виртуальная библиотека: дерево считается только по её книгам.
    for scope in ["tag:роман", "-format:fb2"] {
        let (med, max) = time(runs, || lib.read(|c| queries::filter_tree(c, scope)));
        println!("  дерево в {scope:<21} {med:>6.2} / {max:>6.2}");
    }
    let (med, max) = time(runs, || lib.read(|c| queries::book_details(c, 5000)));
    println!("  подробности книги              {med:>6.2} / {max:>6.2}");
    Ok(())
}

//! Фейковая библиотека для замеров (по умолчанию 10 000 книг).
//!
//!     cargo run --release --example gen_library -- <количество> <папка библиотеки> [<папка кэша>]
//!
//! Книги генерируются как маленькие EPUB (часть — ещё и в FB2) и проходят через настоящий импорт,
//! поэтому база, файлы и миниатюры такие же, как у пользователя. Миниатюры пишутся в папку кэша
//! (по умолчанию «<папка библиотеки>-cache»); программа найдёт их, если запустить её с
//! BURMA_LIBRARY_DIR и BURMA_CACHE_DIR. Данные детерминированы: одинаковые для одинакового количества.
//!
//! Распределения похожи на настоящие: около 2000 авторов на 10 000 книг (у немногих много книг),
//! треть книг в сериях с нумерацией, 1–4 тега, у 15% книг нет обложки, 15% книг ещё и в FB2,
//! 10% книг на английском. Девять своих столбцов всех типов заполнены у части книг.
//!
//! Добавить свои столбцы в готовую библиотеку (без импорта заново):
//!
//!     cargo run --release --example gen_library -- --custom-columns <папка библиотеки> [<папка кэша>]

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::custom::{self, ColumnDef, ColumnKind};
use burmareader_lib::library::queries::Sort;
use burmareader_lib::library::{Library, queries};
use image::codecs::jpeg::JpegEncoder;
use image::{Rgb, RgbImage};
use rayon::prelude::*;
use serde_json::json;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const MALE: &str = "Александр Алексей Андрей Антон Аркадий Борис Вадим Валентин Василий Виктор Владимир Всеволод \
    Геннадий Георгий Глеб Григорий Даниил Денис Дмитрий Евгений Егор Иван Игорь Илья Кирилл Константин Лев Леонид \
    Максим Михаил Никита Николай Олег Павел Пётр Роман Сергей Станислав Фёдор Юрий";
const FEMALE: &str = "Александра Алина Анастасия Анна Валентина Вера Виктория Галина Дарья Евгения Екатерина Елена \
    Ирина Ксения Лариса Людмила Марина Мария Надежда Наталья Нина Ольга Полина Светлана Софья Татьяна Юлия Яна \
    Зоя Лидия";
const SURNAMES: &str = "Абрамов Алексеев Андреев Антонов Баранов Белов Беляев Блинов Богданов Борисов Быков Васильев \
    Виноградов Волков Воробьёв Гаврилов Голубев Гончаров Горбунов Григорьев Гусев Давыдов Данилов Дмитриев Егоров \
    Ершов Жуков Зайцев Захаров Зуев Иванов Ильин Казаков Калинин Карпов Киселёв Ковалёв Козлов Колесников Комаров \
    Кондратьев Коновалов Королёв Котов Крылов Кудрявцев Кузнецов Кузьмин Лебедев Лазарев Макаров Максимов Медведев \
    Мельников Миронов Михайлов Морозов Назаров Никитин Никифоров Николаев Новиков Орлов Осипов Павлов Панов Петров \
    Платонов Поляков Пономарёв Попов Прохоров Романов Рябов Савельев Семёнов Сергеев Сидоров Смирнов Соболев Соколов \
    Соловьёв Сорокин Степанов Тарасов Тимофеев Титов Тихонов Третьяков Фёдоров Филиппов Фомин Фролов Харитонов \
    Чернов Шестаков Широков Щербаков Яковлев Белинский Вяземский Заболоцкий Островский Покровский Раевский \
    Каменский Луговской Огинский Барский";
const EN_FIRST: &str = "John Mary James Patricia Robert Jennifer Michael Linda William Elizabeth David Susan Richard \
    Jessica Joseph Sarah Thomas Karen Charles Nancy Daniel Lisa Matthew Emily Andrew";
const EN_LAST: &str = "Smith Johnson Williams Brown Jones Miller Davis Wilson Anderson Taylor Thomas Moore Martin \
    Jackson Thompson White Harris Clark Lewis Walker Hall Allen Young King Wright Scott Green Baker Adams Nelson Hill \
    Campbell Mitchell Roberts Carter Phillips Evans Turner Parker Collins";

/// Существительные по родам (именительный падеж).
const NOUNS_M: &str = "сад город ветер остров ключ свет голос путь дом лес берег маяк поезд порт мост замок \
    колодец перевал источник огонь";
const NOUNS_F: &str = "тайна песня тень дорога память легенда карта река ночь буря звезда луна станция улица \
    крепость гавань граница пустыня осень зима";
const NOUNS_N: &str = "время сказание пламя море озеро небо утро зеркало письмо слово наследство королевство \
    болото эхо";
/// Прилагательные в мужском роде.
const ADJECTIVES: &str = "тихий северный забытый последний серебряный красный ночной старый далёкий холодный \
    тёмный светлый пустой долгий горный морской утренний зимний летний первый чужой новый тайный хрустальный \
    золотой синий белый чёрный дикий странный";
const HEADS: &str = "Тайна Песня Хроники Тень Дорога Сад Голос Письма Остров Память Время Сказание Дневник \
    Пламя Город Карта Ключ Свет Легенда Возвращение Наследство Эхо Зеркало Последний\u{a0}день Осень Зима \
    Сны Огни Тропы Следы";
const GENITIVES: &str = "старого_маяка северного_ветра забытого_города последнего_лета тихой_реки далёких_звёзд \
    зимней_ночи потерянного_времени серебряного_леса красной_луны морской_глубины утреннего_тумана горного_перевала \
    пустого_дома долгой_дороги белых_ночей ушедшего_века шумного_порта ночного_поезда первого_снега чужой_земли \
    тёмного_леса золотой_осени старой_крепости синего_моря дикого_берега хрустального_замка тайного_сада \
    последней_станции далёкого_острова";
const SERIES_HEADS: &str =
    "Хроники Летопись Сага Тайны Записки Истории Приключения Легенды Песни Дороги";
const TAGS: &str = "роман повесть рассказы фантастика фэнтези детектив триллер приключения история драма \
    поэзия юмор классика современная_проза научпоп биография мемуары философия психология путешествия \
    мистика ужасы антиутопия постапокалипсис киберпанк космос магия драконы любовь семья детство дружба \
    война море горы север город деревня школа университет искусство музыка живопись театр кино \
    наука физика математика биология медицина экономика политика право религия мифология сказки \
    для_детей для_подростков young_adult эссе публицистика очерки дневники письма лирика сатира \
    пародия сага эпопея хроника расследование шпионы пираты рыцари вампиры ведьмы роботы \
    искусственный_интеллект время_путешествия альтернативная_история стимпанк нуар готика \
    кулинария сад_и_огород рукоделие спорт шахматы здоровье йога саморазвитие бизнес маркетинг \
    программирование история_россии античность средневековье возрождение XIX_век XX_век";
const TOPICS: &str = "дружбе любви предательстве надежде памяти войне детстве свободе выборе одиночестве \
    доме семье море времени смерти мечте страхе мужестве прощении";
const PLACES: &str = "старый_город северную_столицу далёкую_деревню морской_порт горный_монастырь \
    заброшенную_усадьбу чужую_страну пустынный_остров лесную_сторожку большой_город";
const GOALS: &str = "найти_пропавшего_брата раскрыть_старую_тайну вернуть_семейную_реликвию начать_жизнь_заново \
    спасти_друга разгадать_загадку_прошлого понять_себя исполнить_обещание";
const TIMES: &str = "конце_девятнадцатого_века наши_дни далёком_будущем годы_войны начале_прошлого_века \
    средние_века послевоенные_годы";
const EN_ADJ: &str = "Silent Northern Forgotten Last Silver Red Night Old Distant Cold Dark Bright Empty Long \
    Hidden Golden Blue White Black Wild Strange Broken Lost Secret Burning";
const EN_NOUNS: &str = "Garden City Wind Island Key Light Voice Road House Forest Shore Lighthouse Train Harbor \
    Bridge Castle Well River Night Storm Star Moon Station Street Kingdom Mirror Letter Word Legacy Echo";

fn words(s: &'static str) -> Vec<String> {
    s.split_whitespace()
        .map(|w| w.replace(['_', '\u{a0}'], " "))
        .collect()
}

/// Детерминированный генератор (xorshift64*).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
    /// Индекс с перекосом к началу списка (часто — первые элементы).
    fn skewed(&mut self, n: usize, power: f64) -> usize {
        ((self.unit().powf(power) * n as f64) as usize).min(n - 1)
    }
    fn pick<'a>(&mut self, list: &'a [String]) -> &'a str {
        &list[self.below(list.len())]
    }
}

fn feminine_surname(male: &str) -> String {
    if let Some(stem) = male.strip_suffix("ий") {
        format!("{stem}ая")
    } else if let Some(stem) = male.strip_suffix("ой") {
        format!("{stem}ая")
    } else if ["ов", "ев", "ёв", "ин", "ын"]
        .iter()
        .any(|s| male.ends_with(s))
    {
        format!("{male}а")
    } else {
        male.to_string()
    }
}

/// Прилагательное в нужном роде: 'm', 'f' или 'n'.
fn adjective(masc: &str, gender: char) -> String {
    let (stem, ending) = masc.split_at(masc.len() - "ий".len());
    if gender == 'm' {
        return masc.to_string();
    }
    let last = stem.chars().last().unwrap_or('х');
    let (f, n) = match ending {
        "ый" | "ой" => ("ая", "ое"),
        _ if "гкх".contains(last) => ("ая", "ое"),
        _ if "жшчщ".contains(last) => ("ая", "ее"),
        _ => ("яя", "ее"),
    };
    format!("{stem}{}", if gender == 'f' { f } else { n })
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

struct Pools {
    male: Vec<String>,
    female: Vec<String>,
    surnames: Vec<String>,
    en_first: Vec<String>,
    en_last: Vec<String>,
    nouns: Vec<(String, char)>,
    adjectives: Vec<String>,
    heads: Vec<String>,
    genitives: Vec<String>,
    series_heads: Vec<String>,
    tags: Vec<String>,
    topics: Vec<String>,
    places: Vec<String>,
    goals: Vec<String>,
    times: Vec<String>,
    en_adj: Vec<String>,
    en_nouns: Vec<String>,
}

impl Pools {
    fn new() -> Self {
        let mut nouns = Vec::new();
        for (list, g) in [(NOUNS_M, 'm'), (NOUNS_F, 'f'), (NOUNS_N, 'n')] {
            nouns.extend(words(list).into_iter().map(|w| (w, g)));
        }
        Self {
            male: words(MALE),
            female: words(FEMALE),
            surnames: words(SURNAMES),
            en_first: words(EN_FIRST),
            en_last: words(EN_LAST),
            nouns,
            adjectives: words(ADJECTIVES),
            heads: words(HEADS),
            genitives: words(GENITIVES),
            series_heads: words(SERIES_HEADS),
            tags: words(TAGS),
            topics: words(TOPICS),
            places: words(PLACES),
            goals: words(GOALS),
            times: words(TIMES),
            en_adj: words(EN_ADJ),
            en_nouns: words(EN_NOUNS),
        }
    }

    fn russian_title(&self, rng: &mut Rng) -> String {
        match rng.below(10) {
            0..=3 => format!("{} {}", rng.pick(&self.heads), rng.pick(&self.genitives)),
            4..=6 => {
                let (noun, g) = &self.nouns[rng.below(self.nouns.len())];
                capitalize(&format!(
                    "{} {noun}",
                    adjective(rng.pick(&self.adjectives), *g)
                ))
            }
            7..=8 => {
                let a = &self.nouns[rng.below(self.nouns.len())].0;
                let b = &self.nouns[rng.below(self.nouns.len())].0;
                capitalize(&format!("{a} и {b}"))
            }
            _ => capitalize(&self.nouns[rng.below(self.nouns.len())].0),
        }
    }

    fn english_title(&self, rng: &mut Rng) -> String {
        if rng.chance(0.5) {
            format!(
                "The {} {}",
                rng.pick(&self.en_adj),
                rng.pick(&self.en_nouns)
            )
        } else {
            format!(
                "{} of the {}",
                rng.pick(&self.en_nouns),
                rng.pick(&self.en_nouns)
            )
        }
    }

    fn description(&self, rng: &mut Rng, english: bool) -> Vec<String> {
        if english {
            return (0..2 + rng.below(3))
                .map(|_| {
                    format!(
                        "A story about the {} {}.",
                        rng.pick(&self.en_adj).to_lowercase(),
                        rng.pick(&self.en_nouns).to_lowercase()
                    )
                })
                .collect();
        }
        (0..2 + rng.below(4))
            .map(|_| match rng.below(4) {
                0 => format!(
                    "{} отправляется в {}, чтобы {}.",
                    rng.pick(&self.male),
                    rng.pick(&self.places),
                    rng.pick(&self.goals)
                ),
                1 => format!(
                    "Это история о {} и {}.",
                    rng.pick(&self.topics),
                    rng.pick(&self.topics)
                ),
                2 => format!("Действие происходит в {}.", rng.pick(&self.times)),
                _ => format!(
                    "{} — книга о {}.",
                    capitalize(rng.pick(&self.genitives)),
                    rng.pick(&self.topics)
                ),
            })
            .collect()
    }
}

struct Author {
    first: String,
    last: String,
    english: bool,
}

impl Author {
    fn name(&self) -> String {
        format!("{} {}", self.first, self.last)
    }
}

struct FakeBook {
    title: String,
    authors: Vec<usize>,
    series: Option<(String, u32)>,
    tags: Vec<String>,
    rating: u8,
    publisher: String,
    language: &'static str,
    published: String,
    description: Vec<String>,
    cover: bool,
    fb2: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--custom-columns") {
        let dir = PathBuf::from(
            args.get(2)
                .ok_or("usage: gen_library --custom-columns <library dir> [<cache dir>]")?,
        );
        let cache = args.get(3).map_or_else(
            || PathBuf::from(format!("{}-cache", dir.display())),
            PathBuf::from,
        );
        let lib = Library::open(&dir, &cache)?;
        let count = u64::try_from(lib.read(queries::count_books)?)?;
        return fill_custom_columns(&lib, &mut Rng::new(count));
    }
    let usage = "usage: gen_library <count> <library dir> [<cache dir>]";
    let count: usize = args.get(1).and_then(|a| a.parse().ok()).ok_or(usage)?;
    let library_dir = PathBuf::from(args.get(2).ok_or(usage)?);
    let cache_root = args.get(3).map_or_else(
        || PathBuf::from(format!("{}-cache", library_dir.display())),
        PathBuf::from,
    );
    if library_dir.exists() && fs::read_dir(&library_dir)?.next().is_some() {
        return Err(format!("папка {} не пуста", library_dir.display()).into());
    }

    let started = Instant::now();
    let pools = Pools::new();
    let mut rng = Rng::new(count as u64);

    // Авторы: примерно один на пять книг.
    let mut authors: Vec<Author> = Vec::new();
    let mut names = HashSet::new();
    let wanted_authors = (count / 5).max(1);
    let mut attempts = 0;
    while authors.len() < wanted_authors {
        attempts += 1;
        let english = rng.chance(0.1);
        let author = if english {
            Author {
                first: rng.pick(&pools.en_first).into(),
                last: rng.pick(&pools.en_last).into(),
                english,
            }
        } else if rng.chance(0.6) {
            Author {
                first: rng.pick(&pools.male).into(),
                last: rng.pick(&pools.surnames).into(),
                english,
            }
        } else {
            let last = feminine_surname(rng.pick(&pools.surnames));
            Author {
                first: rng.pick(&pools.female).into(),
                last,
                english,
            }
        };
        // Если сочетаний имён не хватает — повторы с номером (Иван Петров 2).
        let author = if names.contains(&author.name()) && attempts > wanted_authors * 20 {
            Author {
                last: format!("{} {}", author.last, authors.len()),
                ..author
            }
        } else {
            author
        };
        if names.insert(author.name()) {
            authors.push(author);
        }
    }
    let series_names: Vec<String> = {
        let mut set = HashSet::new();
        let mut out = Vec::new();
        while out.len() < (count / 25).max(1) {
            let mut name = if rng.chance(0.5) {
                format!(
                    "{} {}",
                    rng.pick(&pools.series_heads),
                    rng.pick(&pools.genitives)
                )
            } else {
                let (noun, g) = &pools.nouns[rng.below(pools.nouns.len())];
                capitalize(&format!(
                    "{} {noun}",
                    adjective(rng.pick(&pools.adjectives), *g)
                ))
            };
            // Если сочетаний не хватает — номер в конце, чтобы цикл всегда заканчивался.
            if set.contains(&name) {
                name = format!("{name} {}", out.len() + 1);
            }
            if set.insert(name.clone()) {
                out.push(name);
            }
        }
        out
    };
    let publishers: Vec<String> = (0..50)
        .map(|_| {
            let (noun, g) = &pools.nouns[rng.below(pools.nouns.len())];
            format!(
                "Издательство «{}»",
                capitalize(&format!(
                    "{} {noun}",
                    adjective(rng.pick(&pools.adjectives), *g)
                ))
            )
        })
        .collect();

    let mut series_next = vec![1u32; series_names.len()];
    let mut used = HashSet::new();
    let books: Vec<FakeBook> = (0..count)
        .map(|_| {
            let first = rng.skewed(authors.len(), 2.2);
            let mut book_authors = vec![first];
            if rng.chance(0.05) {
                let second = rng.below(authors.len());
                if second != first {
                    book_authors.push(second);
                }
            }
            let english = authors[first].english;
            let mut title = if english {
                pools.english_title(&mut rng)
            } else {
                pools.russian_title(&mut rng)
            };
            // Пара «название + автор» уникальна: иначе импорт посчитает книгу дубликатом.
            let mut n = 2;
            while !used.insert(format!("{}|{}", title.to_lowercase(), first)) {
                title = format!(
                    "{} {}",
                    title.trim_end_matches(char::is_numeric).trim_end(),
                    n
                );
                n += 1;
            }
            let series = rng.chance(0.35).then(|| {
                let s = rng.skewed(series_names.len(), 1.5);
                let index = series_next[s];
                series_next[s] += 1;
                (series_names[s].clone(), index)
            });
            let mut tags: Vec<String> = (0..1 + rng.below(4))
                .map(|_| pools.tags[rng.skewed(pools.tags.len(), 1.8)].clone())
                .collect();
            tags.sort();
            tags.dedup();
            FakeBook {
                title,
                authors: book_authors,
                series,
                tags,
                rating: if rng.chance(0.4) {
                    0
                } else {
                    1 + rng.below(5) as u8
                },
                publisher: publishers[rng.skewed(publishers.len(), 1.6)].clone(),
                language: if english { "en" } else { "ru" },
                published: if rng.chance(0.5) {
                    format!("{}", 1800 + rng.below(226))
                } else {
                    format!(
                        "{}-{:02}-{:02}",
                        1800 + rng.below(226),
                        1 + rng.below(12),
                        1 + rng.below(28)
                    )
                },
                description: pools.description(&mut rng, english),
                cover: rng.chance(0.85),
                fb2: rng.chance(0.15),
            }
        })
        .collect();

    // EPUB и FB2 в разных папках: EPUB импортируются первыми, и метаданные книги берутся из них
    // (FB2 потом добавляется к книге вторым форматом, как при обычном импорте).
    let sources = tempfile::tempdir()?;
    let epub_dir = sources.path().join("epub");
    let fb2_dir = sources.path().join("fb2");
    fs::create_dir_all(&epub_dir)?;
    fs::create_dir_all(&fb2_dir)?;
    books
        .par_iter()
        .enumerate()
        .try_for_each(|(i, book)| -> Result<(), String> {
            write_epub(
                &epub_dir.join(format!("book-{i:05}.epub")),
                book,
                &authors,
                i,
            )
            .map_err(|e| e.to_string())?;
            if book.fb2 {
                write_fb2(&fb2_dir.join(format!("book-{i:05}.fb2")), book, &authors)
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        })?;
    let generated = started.elapsed();
    println!(
        "сгенерировано {count} книг за {:.1} с",
        generated.as_secs_f64()
    );

    let lib = Library::open(&library_dir, &cache_root)?;
    let import_started = Instant::now();
    for dir in [epub_dir, fb2_dir] {
        let summary = import::run(
            &lib,
            &[dir],
            &AtomicBool::new(false),
            &mut Printer(Instant::now()),
        );
        let p = &summary.progress;
        println!(
            "импорт: {:.1} с, добавлено {}, новых форматов {}, дубликатов {}, ошибок {}",
            import_started.elapsed().as_secs_f64(),
            p.added,
            p.merged,
            p.duplicates,
            p.failed
        );
        for e in summary.errors.iter().take(5) {
            println!("  ошибка: {} — {}", e.path, e.detail);
        }
    }
    fill_custom_columns(&lib, &mut rng)?;
    let tree = lib.read(|c| queries::filter_tree(c, ""))?;
    let sizes: Vec<String> = tree
        .iter()
        .map(|c| format!("{} {}", c.key, c.items.len()))
        .collect();
    println!(
        "книг: {}, {}",
        lib.read(queries::count_books)?,
        sizes.join(", ")
    );
    println!(
        "библиотека: {}, кэш: {}",
        library_dir.display(),
        cache_root.display()
    );
    Ok(())
}

/// Свои столбцы всех типов, заполненные у части книг: на них замеряются сортировка и поиск.
fn fill_custom_columns(lib: &Library, rng: &mut Rng) -> Result<(), Box<dyn std::error::Error>> {
    let mut conn = lib.connect()?;
    if !custom::list(&conn)?.is_empty() {
        println!("свои столбцы уже есть");
        return Ok(());
    }
    let started = Instant::now();
    let def = |label: &str, name: &str, kind: ColumnKind, values: &[&str]| ColumnDef {
        label: label.into(),
        name: name.into(),
        kind,
        values: values.iter().map(|v| (*v).to_string()).collect(),
    };
    let defs = [
        def("полка", "Полка", ColumnKind::Text, &[]),
        def(
            "статус",
            "Статус",
            ColumnKind::Enum,
            &["Хочу прочитать", "Читаю", "Прочитано", "Брошено"],
        ),
        def("метки", "Метки", ColumnKind::Tags, &[]),
        def("страниц", "Страниц", ColumnKind::Int, &[]),
        def("цена", "Цена", ColumnKind::Float, &[]),
        def("моя_оценка", "Моя оценка", ColumnKind::Rating, &[]),
        def("куплена", "Куплена", ColumnKind::Date, &[]),
        def("прочитано", "Прочитано", ColumnKind::Bool, &[]),
        def("заметки", "Заметки", ColumnKind::Comments, &[]),
    ];
    let columns = defs
        .iter()
        .map(|d| custom::create(&mut conn, d))
        .collect::<Result<Vec<_>, _>>()?;
    let shelves: Vec<String> = (0..20)
        .map(|i| format!("Шкаф {}, полка {}", i / 5 + 1, i % 5 + 1))
        .collect();
    let marks: Vec<String> =
        "подарок электронная бумажная перечитать цитаты библиотека взять-в-отпуск \
        для-детей учёба работа на-полке в-коробке одолжил дача подписано первое-издание коллекция \
        аудио сборник переплёт"
            .split_whitespace()
            .map(str::to_string)
            .collect();
    let total = u32::try_from(lib.read(queries::count_books)?)?;
    let ids = lib.read(|c| queries::book_ids(c, Sort::default(), "", 0, total))?;
    for chunk in ids.chunks(500) {
        let tx = conn.transaction()?;
        for &id in chunk {
            let put = |n: usize, value: serde_json::Value| {
                custom::set_value(&tx, &columns[n], id, &value)
            };
            if rng.chance(0.6) {
                put(0, json!(shelves[rng.skewed(shelves.len(), 1.5)]))?;
            }
            if rng.chance(0.7) {
                put(1, json!(columns[1].values[rng.below(4)]))?;
            }
            if rng.chance(0.5) {
                let n = 1 + rng.below(3);
                let picked: Vec<&str> = (0..n).map(|_| rng.pick(&marks)).collect();
                put(2, json!(picked))?;
            }
            if rng.chance(0.8) {
                put(3, json!(80 + rng.below(1100)))?;
            }
            if rng.chance(0.4) {
                #[allow(clippy::cast_precision_loss)]
                put(4, json!(rng.below(200_000) as f64 / 100.0))?;
            }
            if rng.chance(0.3) {
                put(5, json!(1 + rng.below(5)))?;
            }
            if rng.chance(0.5) {
                let date = format!(
                    "{}-{:02}-{:02}",
                    2010 + rng.below(17),
                    1 + rng.below(12),
                    1 + rng.below(28)
                );
                put(6, json!(date))?;
            }
            if rng.chance(0.6) {
                put(7, json!(rng.chance(0.5)))?;
            }
            if rng.chance(0.1) {
                put(
                    8,
                    json!(format!("Заметка о книге {id}: {}", rng.pick(&marks))),
                )?;
            }
        }
        tx.commit()?;
    }
    println!(
        "свои столбцы: {}, {:.1} с",
        columns.len(),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

struct Printer(Instant);

impl Observer for Printer {
    fn progress(&mut self, p: &Progress) {
        if self.0.elapsed().as_secs() >= 2 {
            println!("  {} из {}", p.processed, p.total);
            self.0 = Instant::now();
        }
    }
    fn library_changed(&mut self) {}
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn write_epub(path: &Path, book: &FakeBook, authors: &[Author], i: usize) -> std::io::Result<()> {
    let mut opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:identifier id="uid">urn:uuid:00000000-0000-4000-8000-{i:012}</dc:identifier>
    <dc:title>{}</dc:title>
    <dc:language>{}</dc:language>
    <dc:date>{}</dc:date>
    <dc:publisher>{}</dc:publisher>
    <dc:description>{}</dc:description>
"#,
        xml(&book.title),
        book.language,
        book.published,
        xml(&book.publisher),
        xml(&book
            .description
            .iter()
            .map(|p| format!("<p>{p}</p>"))
            .collect::<String>()),
    );
    for &a in &book.authors {
        let author = &authors[a];
        opf.push_str(&format!(
            "    <dc:creator opf:role=\"aut\" opf:file-as=\"{}, {}\">{}</dc:creator>\n",
            xml(&author.last),
            xml(&author.first),
            xml(&author.name())
        ));
    }
    for tag in &book.tags {
        opf.push_str(&format!("    <dc:subject>{}</dc:subject>\n", xml(tag)));
    }
    if let Some((name, index)) = &book.series {
        opf.push_str(&format!(
            "    <meta name=\"calibre:series\" content=\"{}\"/>\n    <meta name=\"calibre:series_index\" content=\"{index}\"/>\n",
            xml(name)
        ));
    }
    if book.rating > 0 {
        opf.push_str(&format!(
            "    <meta name=\"calibre:rating\" content=\"{}\"/>\n",
            book.rating * 2
        ));
    }
    if book.cover {
        opf.push_str("    <meta name=\"cover\" content=\"cover\"/>\n");
    }
    opf.push_str("  </metadata>\n  <manifest>\n");
    if book.cover {
        opf.push_str("    <item id=\"cover\" href=\"cover.jpg\" media-type=\"image/jpeg\"/>\n");
    }
    opf.push_str(
        "    <item id=\"ch1\" href=\"ch1.xhtml\" media-type=\"application/xhtml+xml\"/>\n  </manifest>\n  <spine><itemref idref=\"ch1\"/></spine>\n</package>\n",
    );

    let mut zip = ZipWriter::new(BufWriter::new(File::create(path)?));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;
    zip.start_file("META-INF/container.xml", deflated)?;
    zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#)?;
    zip.start_file("content.opf", deflated)?;
    zip.write_all(opf.as_bytes())?;
    zip.start_file("ch1.xhtml", deflated)?;
    let body: String = book
        .description
        .iter()
        .map(|p| format!("<p>{}</p>", xml(p)))
        .collect();
    zip.write_all(
        format!(r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>1</title></head><body>{body}</body></html>"#)
            .as_bytes(),
    )?;
    if book.cover {
        zip.start_file("cover.jpg", stored)?;
        zip.write_all(&cover(i))?;
    }
    zip.finish()?;
    Ok(())
}

/// Тот же текст в FB2 (без обложки): при импорте он добавится к книге вторым форматом.
fn write_fb2(path: &Path, book: &FakeBook, authors: &[Author]) -> std::io::Result<()> {
    let authors_xml: String = book
        .authors
        .iter()
        .map(|&a| {
            format!(
                "<author><first-name>{}</first-name><last-name>{}</last-name></author>",
                xml(&authors[a].first),
                xml(&authors[a].last)
            )
        })
        .collect();
    let fb2 = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0"><description><title-info>{authors_xml}<book-title>{}</book-title><lang>{}</lang></title-info></description><body><section><p>{}</p></section></body></FictionBook>
"#,
        xml(&book.title),
        book.language,
        xml(&book.description.join(" "))
    );
    fs::write(path, fb2)
}

/// Обложка 240×360: градиент с шумом, JPEG около 15 КБ.
fn cover(i: usize) -> Vec<u8> {
    let mut rng = Rng::new(i as u64 * 7 + 3);
    let hue = rng.below(255) as u8;
    let img = RgbImage::from_fn(240, 360, |x, y| {
        let n = (rng.next() % 24) as u8;
        Rgb([
            hue.wrapping_add((y / 3) as u8).saturating_add(n),
            ((x / 2) as u8).saturating_add(n),
            110u8.saturating_add(n),
        ])
    });
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 80)
        .encode_image(&img)
        .expect("jpeg");
    out
}

//! Генератор фейковых EPUB для замеров импорта.
//!
//!     cargo run --release --example gen_books -- <количество> <папка>
//!
//! Книги детерминированы по номеру: обложка JPEG 1000×1500 с шумом (декодируется так же долго,
//! как настоящая), пять глав текста, серии, теги, описание. Пары «название + автор» не повторяются.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::{Rgb, RgbImage};
use rayon::prelude::*;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const AUTHORS: &[&str] = &[
    "Лев Толстой",
    "Фёдор Достоевский",
    "Антон Чехов",
    "Александр Пушкин",
    "Николай Гоголь",
    "Иван Тургенев",
    "Михаил Лермонтов",
    "Иван Гончаров",
    "Александр Куприн",
    "Иван Бунин",
    "Жюль Верн",
    "Артур Конан Дойл",
    "Чарльз Диккенс",
    "Марк Твен",
    "Джейн Остин",
    "Герберт Уэллс",
    "Александр Дюма",
    "Виктор Гюго",
    "Эдгар По",
    "Оскар Уайльд",
];
const HEADS: &[&str] = &[
    "Тайна",
    "Песня",
    "Хроники",
    "Тень",
    "Дорога",
    "Сад",
    "Голос",
    "Письма",
    "Остров",
    "Память",
    "Время",
    "Сказание",
    "Дневник",
    "Пламя",
    "Город",
    "Карта",
    "Ключ",
    "Свет",
    "Легенда",
    "Возвращение",
];
const TAILS: &[&str] = &[
    "старого маяка",
    "северного ветра",
    "забытого города",
    "последнего лета",
    "тихой реки",
    "далёких звёзд",
    "зимней ночи",
    "потерянного времени",
    "серебряного леса",
    "красной луны",
    "морской глубины",
    "утреннего тумана",
    "горного перевала",
    "пустого дома",
    "долгой дороги",
    "белых ночей",
    "ушедшего века",
    "шумного порта",
    "ночного поезда",
    "первого снега",
];
const SERIES: &[&str] = &[
    "Хроники маяка",
    "Северная сага",
    "Дом у реки",
    "Звёздный путь капитана Орлова",
    "Записки сыщика",
    "Тайны старого города",
    "Морские рассказы",
    "Летние истории",
];
const TAGS: &[&str] = &[
    "классика",
    "фантастика",
    "детектив",
    "приключения",
    "история",
    "поэзия",
    "роман",
    "повесть",
    "философия",
    "научпоп",
    "драма",
    "юмор",
];
const WORDS: &[&str] = &[
    "утро",
    "город",
    "река",
    "ветер",
    "дорога",
    "письмо",
    "окно",
    "свет",
    "голос",
    "время",
    "дом",
    "лес",
    "тихо",
    "долго",
    "снова",
    "вдруг",
    "медленно",
    "шёл",
    "смотрел",
    "думал",
    "говорил",
    "ждал",
    "помнил",
    "и",
    "в",
    "на",
    "но",
    "что",
    "как",
    "когда",
    "где",
    "под",
    "над",
    "за",
    "через",
];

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
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let count: usize = args
        .get(1)
        .and_then(|a| a.parse().ok())
        .ok_or("usage: gen_books <count> <dir>")?;
    let dir = PathBuf::from(args.get(2).ok_or("usage: gen_books <count> <dir>")?);
    fs::create_dir_all(&dir)?;
    let started = std::time::Instant::now();
    (0..count)
        .into_par_iter()
        .try_for_each(|i| write_book(&dir, i).map_err(|e| e.to_string()))?;
    println!(
        "{count} books written to {} in {:.1} s",
        dir.display(),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

fn write_book(dir: &Path, i: usize) -> Result<(), Box<dyn std::error::Error>> {
    let mut rng = Rng::new(i as u64 + 1);
    let author = AUTHORS[i % AUTHORS.len()];
    let t = i / AUTHORS.len();
    let mut title = format!(
        "{} {}",
        HEADS[t % HEADS.len()],
        TAILS[(t / HEADS.len()) % TAILS.len()]
    );
    let round = t / (HEADS.len() * TAILS.len());
    if round > 0 {
        title.push_str(&format!(". Том {}", round + 1));
    }
    let (first, last) = author.split_once(' ').unwrap_or(("", author));
    let series = (rng.below(10) < 3).then(|| (rng.pick(SERIES), 1 + rng.below(9)));
    let tags: Vec<&str> = (0..1 + rng.below(3)).map(|_| rng.pick(TAGS)).collect();
    let description: Vec<String> = (0..3 + rng.below(3))
        .map(|_| sentence(&mut rng, 12))
        .collect();
    let epub3_cover = i.is_multiple_of(2);

    let mut opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="{version}" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:identifier id="uid">urn:uuid:00000000-0000-4000-8000-{i:012}</dc:identifier>
    <dc:title>{title}</dc:title>
    <dc:creator opf:role="aut" opf:file-as="{last}, {first}">{author}</dc:creator>
    <dc:language>ru</dc:language>
    <dc:date>{year}-01-01</dc:date>
    <dc:publisher>Тестовое издательство</dc:publisher>
    <dc:description>{description}</dc:description>
"#,
        version = if epub3_cover { "3.0" } else { "2.0" },
        year = 1850 + rng.below(170),
        description = description
            .iter()
            .map(|p| format!("&lt;p&gt;{p}&lt;/p&gt;"))
            .collect::<String>(),
    );
    for tag in &tags {
        opf.push_str(&format!("    <dc:subject>{tag}</dc:subject>\n"));
    }
    if let Some((name, index)) = series {
        opf.push_str(&format!(
            "    <meta name=\"calibre:series\" content=\"{name}\"/>\n    <meta name=\"calibre:series_index\" content=\"{index}\"/>\n"
        ));
    }
    if !epub3_cover {
        opf.push_str("    <meta name=\"cover\" content=\"cover\"/>\n");
    }
    opf.push_str("  </metadata>\n  <manifest>\n");
    opf.push_str(&format!(
        "    <item id=\"cover\" href=\"images/cover.jpg\" media-type=\"image/jpeg\"{}/>\n",
        if epub3_cover {
            " properties=\"cover-image\""
        } else {
            ""
        }
    ));
    for ch in 1..=5 {
        opf.push_str(&format!("    <item id=\"ch{ch}\" href=\"text/ch{ch}.xhtml\" media-type=\"application/xhtml+xml\"/>\n"));
    }
    opf.push_str("  </manifest>\n  <spine>\n");
    for ch in 1..=5 {
        opf.push_str(&format!("    <itemref idref=\"ch{ch}\"/>\n"));
    }
    opf.push_str("  </spine>\n</package>\n");

    let file = File::create(dir.join(format!("book-{i:05}.epub")))?;
    let mut zip = ZipWriter::new(BufWriter::new(file));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;
    zip.start_file("META-INF/container.xml", deflated)?;
    zip.write_all(
        br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    )?;
    zip.start_file("OEBPS/content.opf", deflated)?;
    zip.write_all(opf.as_bytes())?;
    for ch in 1..=5 {
        let paragraphs: String = (0..40)
            .map(|_| format!("<p>{}</p>", sentence(&mut rng, 18)))
            .collect();
        zip.start_file(format!("OEBPS/text/ch{ch}.xhtml"), deflated)?;
        zip.write_all(
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>Глава {ch}</title></head><body><h1>Глава {ch}</h1>{paragraphs}</body></html>"#
            )
            .as_bytes(),
        )?;
    }
    zip.start_file("OEBPS/images/cover.jpg", stored)?;
    zip.write_all(&cover(&mut rng))?;
    zip.finish()?;
    Ok(())
}

fn sentence(rng: &mut Rng, words: usize) -> String {
    let mut s: String = (0..words)
        .map(|_| rng.pick(WORDS))
        .collect::<Vec<_>>()
        .join(" ");
    if let Some(first) = s.chars().next() {
        let upper: String = first.to_uppercase().collect();
        s.replace_range(..first.len_utf8(), &upper);
    }
    s.push('.');
    s
}

/// Градиент с шумом: JPEG ~200 КБ, как у настоящих обложек.
fn cover(rng: &mut Rng) -> Vec<u8> {
    let (w, h) = (1000u32, 1500u32);
    let hue = rng.below(255) as u8;
    let mut noise = Rng::new(rng.next());
    let img = RgbImage::from_fn(w, h, |x, y| {
        let n = (noise.next() % 48) as u8;
        Rgb([
            hue.wrapping_add((y / 8) as u8).saturating_add(n),
            ((x / 5) as u8).saturating_add(n),
            120u8.saturating_add(n),
        ])
    });
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&img)
        .expect("jpeg");
    out
}

//! Книги для замеров читалки (scripts/bench-reader.mjs) — разных форматов и размеров.
//!
//!     cargo run --release --example gen_reader_books -- <папка библиотеки> [<папка кэша>]
//!
//! Книги пишутся в «<папка библиотеки>-books» и проходят через настоящий импорт:
//! - «Роман в шестидесяти главах» — EPUB 3: 60 глав (~2 МБ текста), обложка, иллюстрации;
//! - «Короткий рассказ» — EPUB 2 на 60 КБ;
//! - «Книга одним файлом» — EPUB, весь текст (~1,2 МБ) в одном файле: худший случай для вёрстки;
//! - «Роман в FB2» — FB2 в windows-1251: 60 глав, обложка, картинки, 120 сносок;
//! - «Роман в архиве FB2» — то же в FB2.ZIP;
//! - «Скан книги» — PDF на 400 страниц с картинкой на каждой (~13 МБ, читается кусками);
//! - «Короткий PDF» — 20 страниц текста (грузится целиком);
//! - «Роман в MOBI» — MOBI 6 со сжатием PalmDOC: 40 глав (~2 МБ текста), разрыв страницы
//!   после каждой главы, оглавление, обложка и иллюстрации;
//! - «MOBI без разрывов» — MOBI 6 на ~0,9 МБ текста без разрывов страниц: худший случай
//!   (у mobi.js раздел книги — текст между разрывами);
//! - «Комикс CBZ» — 30 страниц-картинок 1000×1500.
//!
//! Тексты детерминированы: одинаковые при каждом запуске.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use burmareader_lib::import::{self, Observer, Progress};
use burmareader_lib::library::{Library, queries};
use image::codecs::jpeg::JpegEncoder;
use image::{Rgb, RgbImage};
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream, StringFormat, dictionary};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

#[path = "common/mobi_writer.rs"]
mod mobi_writer;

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
    "море",
    "небо",
    "поле",
    "сад",
    "мост",
    "берег",
    "огонь",
    "снег",
    "тихо",
    "долго",
    "снова",
    "вдруг",
    "медленно",
    "осторожно",
    "весело",
    "шёл",
    "смотрел",
    "думал",
    "говорил",
    "ждал",
    "помнил",
    "слушал",
    "писал",
    "читал",
    "старый",
    "новый",
    "тёмный",
    "светлый",
    "далёкий",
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
    "о",
    "к",
    "с",
];
const LATIN: &[&str] = &[
    "the",
    "river",
    "morning",
    "light",
    "voice",
    "road",
    "house",
    "garden",
    "slowly",
    "again",
    "suddenly",
    "and",
    "of",
    "in",
    "to",
    "with",
    "under",
    "over",
    "through",
    "remembered",
    "waited",
    "listened",
    "old",
    "new",
    "quiet",
    "distant",
    "bridge",
    "snow",
    "fire",
    "letter",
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

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

fn sentence(rng: &mut Rng, words: &[&str]) -> String {
    let n = 6 + rng.below(12);
    let body: Vec<&str> = (0..n).map(|_| rng.pick(words)).collect();
    let end = [".", ".", ".", "!", "?", "…"][rng.below(6)];
    format!("{}{end}", capitalize(&body.join(" ")))
}

/// Абзац примерно из `chars` символов.
fn paragraph(rng: &mut Rng, words: &[&str], chars: usize) -> String {
    let mut p = String::new();
    while p.chars().count() < chars {
        if !p.is_empty() {
            p.push(' ');
        }
        p.push_str(&sentence(rng, words));
    }
    p
}

/// Картинка с шумом: JPEG, который сжимается как фотография.
fn jpeg(rng: &mut Rng, w: u32, h: u32, quality: u8) -> Vec<u8> {
    let hue = rng.below(255) as u8;
    let mut noise = Rng::new(rng.next());
    let img = RgbImage::from_fn(w, h, |x, y| {
        let n = (noise.next() % 40) as u8;
        Rgb([
            hue.wrapping_add((y / 6) as u8).saturating_add(n),
            ((x / 4) as u8).saturating_add(n),
            110u8.saturating_add(n),
        ])
    });
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&img)
        .expect("jpeg");
    out
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

struct Chapter {
    title: String,
    paragraphs: Vec<String>,
}

fn chapters(seed: u64, count: usize, paragraphs: usize, chars: usize) -> Vec<Chapter> {
    let mut rng = Rng::new(seed);
    (0..count)
        .map(|i| Chapter {
            title: format!("Глава {}. {}", i + 1, capitalize(rng.pick(WORDS))),
            paragraphs: (0..paragraphs)
                .map(|_| paragraph(&mut rng, WORDS, chars))
                .collect(),
        })
        .collect()
}

fn zip_options(method: CompressionMethod) -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(method)
}

struct Epub<'a> {
    title: &'a str,
    author: (&'a str, &'a str),
    id: &'a str,
    version3: bool,
    chapters: &'a [Chapter],
    /// Все главы в одном файле XHTML.
    single_file: bool,
    images: usize,
    cover: bool,
}

fn write_epub(
    path: &Path,
    book: &Epub<'_>,
    rng: &mut Rng,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut zip = ZipWriter::new(BufWriter::new(File::create(path)?));
    let stored = zip_options(CompressionMethod::Stored);
    let deflated = zip_options(CompressionMethod::Deflated);
    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;
    zip.start_file("META-INF/container.xml", deflated)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#,
    )?;
    zip.start_file("OEBPS/style.css", deflated)?;
    zip.write_all(
        b"body { margin: 0 5%; font-family: serif; }\nh1 { text-align: center; margin: 2em 0 1em; font-size: 1.6em; }\n\
          p { text-indent: 1.5em; margin: 0; }\n.fig { text-align: center; margin: 1em 0; }\n.fig img { max-width: 100%; }\n",
    )?;

    let mut manifest = String::new();
    let mut spine = String::new();
    let mut nav = String::new();
    let mut ncx = String::new();
    if book.cover {
        zip.start_file("OEBPS/images/cover.jpg", stored)?;
        zip.write_all(&jpeg(rng, 600, 900, 85))?;
        zip.start_file("OEBPS/cover.xhtml", deflated)?;
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Cover</title></head>
<body><div class="fig"><img src="images/cover.jpg" alt=""/></div></body></html>"#,
        )?;
        manifest.push_str(r#"<item id="cover-image" href="images/cover.jpg" media-type="image/jpeg" properties="cover-image"/>"#);
        manifest.push_str(
            r#"<item id="cover" href="cover.xhtml" media-type="application/xhtml+xml"/>"#,
        );
        spine.push_str(r#"<itemref idref="cover"/>"#);
    }
    for i in 0..book.images {
        zip.start_file(format!("OEBPS/images/fig-{i}.jpg"), stored)?;
        zip.write_all(&jpeg(rng, 800, 500, 80))?;
        manifest.push_str(&format!(
            r#"<item id="fig-{i}" href="images/fig-{i}.jpg" media-type="image/jpeg"/>"#
        ));
    }
    // Файлы глав: по главе в файле или все главы в одном (тогда ссылки оглавления — с #якорем).
    let files: Vec<Vec<(usize, &Chapter)>> = if book.single_file {
        vec![book.chapters.iter().enumerate().collect()]
    } else {
        book.chapters.iter().enumerate().map(|c| vec![c]).collect()
    };
    for (f, chapters) in files.iter().enumerate() {
        let name = format!("chapter-{:03}.xhtml", f + 1);
        let mut html = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="ru"><head><title>{t}</title>
<link rel="stylesheet" type="text/css" href="style.css"/></head><body>
"#,
            t = xml(&chapters[0].1.title)
        );
        for &(i, ch) in chapters {
            html.push_str(&format!("<h1 id=\"c{i}\">{}</h1>\n", xml(&ch.title)));
            for (j, p) in ch.paragraphs.iter().enumerate() {
                html.push_str(&format!("<p>{}</p>\n", xml(p)));
                if book.images > 0 && j == 3 && i % 6 == 0 {
                    let fig = (i / 6) % book.images;
                    html.push_str(&format!(
                        r#"<div class="fig"><img src="images/fig-{fig}.jpg" alt=""/></div>"#
                    ));
                }
            }
            let href = if book.single_file {
                format!("{name}#c{i}")
            } else {
                name.clone()
            };
            nav.push_str(&format!(
                r#"<li><a href="{href}">{}</a></li>"#,
                xml(&ch.title)
            ));
            ncx.push_str(&format!(
                r#"<navPoint id="n{i}" playOrder="{}"><navLabel><text>{}</text></navLabel><content src="{href}"/></navPoint>"#,
                i + 1,
                xml(&ch.title)
            ));
        }
        html.push_str("</body></html>");
        zip.start_file(format!("OEBPS/{name}"), deflated)?;
        zip.write_all(html.as_bytes())?;
        manifest.push_str(&format!(
            r#"<item id="ch{f}" href="{name}" media-type="application/xhtml+xml"/>"#
        ));
        spine.push_str(&format!(r#"<itemref idref="ch{f}"/>"#));
    }
    zip.start_file("OEBPS/toc.ncx", deflated)?;
    zip.write_all(
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1"><head><meta name="dtb:uid" content="{id}"/></head>
<docTitle><text>{t}</text></docTitle><navMap>{ncx}</navMap></ncx>"#,
            id = book.id,
            t = xml(book.title)
        )
        .as_bytes(),
    )?;
    manifest.push_str(r#"<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>"#);
    manifest.push_str(r#"<item id="css" href="style.css" media-type="text/css"/>"#);
    if book.version3 {
        zip.start_file("OEBPS/nav.xhtml", deflated)?;
        zip.write_all(
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Оглавление</title></head>
<body><nav epub:type="toc"><h1>Оглавление</h1><ol>{nav}</ol></nav></body></html>"#
            )
            .as_bytes(),
        )?;
        manifest.push_str(r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#);
    }
    let (first, last) = book.author;
    zip.start_file("OEBPS/content.opf", deflated)?;
    zip.write_all(
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="{v}" unique-identifier="uid">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
<dc:identifier id="uid">{id}</dc:identifier><dc:title>{t}</dc:title>
<dc:creator opf:file-as="{last}, {first}">{first} {last}</dc:creator><dc:language>ru</dc:language>
{cover_meta}</metadata>
<manifest>{manifest}</manifest><spine toc="ncx">{spine}</spine></package>"#,
            v = if book.version3 { "3.0" } else { "2.0" },
            id = book.id,
            t = xml(book.title),
            cover_meta = if book.cover {
                r#"<meta name="cover" content="cover-image"/>"#
            } else {
                ""
            },
        )
        .as_bytes(),
    )?;
    zip.finish()?.flush()?;
    Ok(())
}

/// FB2 в windows-1251: главы, обложка, картинки и сноски во втором body.
fn fb2_bytes(title: &str, chapters: &[Chapter], rng: &mut Rng) -> Vec<u8> {
    let mut body = String::new();
    let mut notes = String::new();
    let mut note = 0;
    for (i, ch) in chapters.iter().enumerate() {
        body.push_str(&format!(
            "<section><title><p>{}</p></title>\n",
            xml(&ch.title)
        ));
        for (j, p) in ch.paragraphs.iter().enumerate() {
            if j % 20 == 5 {
                note += 1;
                body.push_str(&format!(
                    r##"<p>{} <a l:href="#n{note}" type="note">[{note}]</a></p>"##,
                    xml(p)
                ));
                notes.push_str(&format!(
                    r#"<section id="n{note}"><title><p>{note}</p></title><p>{}</p></section>"#,
                    xml(&sentence(rng, WORDS))
                ));
            } else {
                body.push_str(&format!("<p>{}</p>\n", xml(p)));
            }
            if j == 2 && i % 6 == 0 {
                body.push_str(&format!(r##"<image l:href="#fig{}.jpg"/>"##, (i / 6) % 10));
            }
        }
        body.push_str("</section>\n");
    }
    let mut binaries = String::new();
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    binaries.push_str(&format!(
        r#"<binary id="cover.jpg" content-type="image/jpeg">{}</binary>"#,
        b64.encode(jpeg(rng, 600, 900, 85))
    ));
    for i in 0..10 {
        binaries.push_str(&format!(
            r#"<binary id="fig{i}.jpg" content-type="image/jpeg">{}</binary>"#,
            b64.encode(jpeg(rng, 640, 400, 75))
        ));
    }
    let doc = format!(
        r##"<?xml version="1.0" encoding="windows-1251"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
<description><title-info><genre>prose</genre><author><first-name>Анна</first-name><last-name>Тестова</last-name></author>
<book-title>{t}</book-title><lang>ru</lang><coverpage><image l:href="#cover.jpg"/></coverpage></title-info>
<document-info><id>reader-bench-{t}</id></document-info></description>
<body>{body}</body>
<body name="notes"><title><p>Примечания</p></title>{notes}</body>
{binaries}
</FictionBook>"##,
        t = xml(title)
    );
    let (bytes, _, unmappable) = encoding_rs::WINDOWS_1251.encode(&doc);
    assert!(!unmappable, "текст FB2 должен помещаться в windows-1251");
    bytes.into_owned()
}

fn pdf_text(s: &str) -> Object {
    let mut bytes = vec![0xFE, 0xFF];
    for unit in s.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    Object::String(bytes, StringFormat::Hexadecimal)
}

/// PDF: страницы текста (Helvetica, латиница) и, если `image`, картинка на каждой; оглавление.
fn write_pdf(
    path: &Path,
    title: &str,
    pages: usize,
    image: bool,
    rng: &mut Rng,
) -> Result<(), Box<dyn std::error::Error>> {
    // Классическая таблица xref, как у большинства PDF (по умолчанию lopdf пишет поток xref).
    let mut doc = Document::with_version("1.4");
    doc.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(
        dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" },
    );
    let mut kids: Vec<Object> = Vec::new();
    let mut page_ids: Vec<ObjectId> = Vec::new();
    for n in 0..pages {
        let mut ops = vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 18.into()]),
            Operation::new("Td", vec![60.into(), 790.into()]),
            Operation::new(
                "Tj",
                vec![Object::string_literal(format!(
                    "Chapter {} - page {}",
                    n / 20 + 1,
                    n + 1
                ))],
            ),
            Operation::new("Tf", vec!["F1".into(), 11.into()]),
            Operation::new("TL", vec![15.into()]),
        ];
        let lines = if image { 22 } else { 46 };
        for _ in 0..lines {
            // Helvetica без встроенного шрифта: только ASCII.
            let line: String = sentence(rng, LATIN)
                .replace('…', "...")
                .chars()
                .take(90)
                .collect();
            ops.push(Operation::new("T*", vec![]));
            ops.push(Operation::new("Tj", vec![Object::string_literal(line)]));
        }
        ops.push(Operation::new("ET", vec![]));
        let mut resources = dictionary! { "Font" => dictionary! { "F1" => font_id } };
        if image {
            let jpg = jpeg(rng, 900, 520, 70);
            let image_id = doc.add_object(Stream::new(
                dictionary! {
                    "Type" => "XObject", "Subtype" => "Image", "Width" => 900, "Height" => 520,
                    "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8, "Filter" => "DCTDecode",
                },
                jpg,
            ));
            resources.set("XObject", dictionary! { "Im1" => image_id });
            ops.extend([
                Operation::new("q", vec![]),
                Operation::new(
                    "cm",
                    vec![
                        475.into(),
                        0.into(),
                        0.into(),
                        275.into(),
                        60.into(),
                        60.into(),
                    ],
                ),
                Operation::new("Do", vec!["Im1".into()]),
                Operation::new("Q", vec![]),
            ]);
        }
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode()?,
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content_id, "Resources" => resources,
        });
        kids.push(page_id.into());
        page_ids.push(page_id);
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => kids, "Count" => i64::try_from(pages)?,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        }),
    );
    // Оглавление: пункт на каждые 20 страниц.
    let outlines_id = doc.new_object_id();
    let items: Vec<ObjectId> = (0..pages.div_ceil(20))
        .map(|_| doc.new_object_id())
        .collect();
    for (i, &id) in items.iter().enumerate() {
        let mut item = dictionary! {
            "Title" => pdf_text(&format!("Глава {}", i + 1)),
            "Parent" => outlines_id,
            "Dest" => vec![page_ids[i * 20].into(), "XYZ".into(), Object::Null, Object::Null, Object::Null],
        };
        if i > 0 {
            item.set("Prev", items[i - 1]);
        }
        if let Some(&next) = items.get(i + 1) {
            item.set("Next", next);
        }
        doc.objects.insert(id, Object::Dictionary(item));
    }
    doc.objects.insert(
        outlines_id,
        Object::Dictionary(dictionary! {
            "Type" => "Outlines", "First" => items[0], "Last" => *items.last().unwrap_or(&items[0]),
            "Count" => i64::try_from(items.len())?,
        }),
    );
    let catalog_id = doc.add_object(
        dictionary! { "Type" => "Catalog", "Pages" => pages_id, "Outlines" => outlines_id },
    );
    doc.trailer.set("Root", catalog_id);
    let info_id = doc.add_object(
        dictionary! { "Title" => pdf_text(title), "Author" => pdf_text("Анна Тестова") },
    );
    doc.trailer.set("Info", info_id);
    doc.save(path)?;
    Ok(())
}

struct Printer;

impl Observer for Printer {
    fn progress(&mut self, _: &Progress) {}
    fn library_changed(&mut self) {}
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let usage = "usage: gen_reader_books <library dir> [<cache dir>]";
    let library_dir = PathBuf::from(args.get(1).ok_or(usage)?);
    let cache_root = args.get(2).map_or_else(
        || PathBuf::from(format!("{}-cache", library_dir.display())),
        PathBuf::from,
    );
    let books_dir = PathBuf::from(format!("{}-books", library_dir.display()));
    fs::create_dir_all(&books_dir)?;
    let started = Instant::now();
    let mut rng = Rng::new(42);

    let novel = chapters(1, 60, 60, 550);
    write_epub(
        &books_dir.join("novel.epub"),
        &Epub {
            title: "Роман в шестидесяти главах",
            author: ("Анна", "Тестова"),
            id: "reader-bench-novel",
            version3: true,
            chapters: &novel,
            single_file: false,
            images: 6,
            cover: true,
        },
        &mut rng,
    )?;
    let story = chapters(2, 3, 30, 600);
    write_epub(
        &books_dir.join("story.epub"),
        &Epub {
            title: "Короткий рассказ",
            author: ("Анна", "Тестова"),
            id: "reader-bench-story",
            version3: false,
            chapters: &story,
            single_file: false,
            images: 0,
            cover: false,
        },
        &mut rng,
    )?;
    let single = chapters(3, 40, 55, 550);
    write_epub(
        &books_dir.join("single.epub"),
        &Epub {
            title: "Книга одним файлом",
            author: ("Анна", "Тестова"),
            id: "reader-bench-single",
            version3: true,
            chapters: &single,
            single_file: true,
            images: 0,
            cover: false,
        },
        &mut rng,
    )?;
    let fb2_chapters = chapters(4, 60, 60, 550);
    fs::write(
        books_dir.join("novel.fb2"),
        fb2_bytes("Роман в FB2", &fb2_chapters, &mut rng),
    )?;
    let zipped = fb2_bytes("Роман в архиве FB2", &fb2_chapters, &mut rng);
    let mut zip = ZipWriter::new(BufWriter::new(File::create(
        books_dir.join("novel-zip.fb2.zip"),
    )?));
    zip.start_file("novel-zip.fb2", zip_options(CompressionMethod::Deflated))?;
    zip.write_all(&zipped)?;
    zip.finish()?.flush()?;
    write_pdf(
        &books_dir.join("scan.pdf"),
        "Скан книги",
        400,
        true,
        &mut rng,
    )?;
    write_pdf(
        &books_dir.join("short.pdf"),
        "Короткий PDF",
        20,
        false,
        &mut rng,
    )?;
    let mobi_chapters = chapters(5, 40, 50, 550);
    write_mobi(
        &books_dir.join("novel.mobi"),
        "Роман в MOBI",
        &mobi_chapters,
        true,
        &mut rng,
    )?;
    let flat_chapters = chapters(6, 25, 40, 520);
    write_mobi(
        &books_dir.join("flat.mobi"),
        "MOBI без разрывов",
        &flat_chapters,
        false,
        &mut rng,
    )?;
    write_cbz(&books_dir.join("comic.cbz"), "Комикс CBZ", 30, &mut rng)?;
    println!(
        "книги записаны в {} за {:.1} с",
        books_dir.display(),
        started.elapsed().as_secs_f64()
    );

    let lib = Library::open(&library_dir, &cache_root)?;
    let summary = import::run(&lib, &[books_dir], &AtomicBool::new(false), &mut Printer);
    let p = &summary.progress;
    println!(
        "импорт: добавлено {}, новых форматов {}, дубликатов {}, ошибок {}",
        p.added, p.merged, p.duplicates, p.failed
    );
    for e in &summary.errors {
        println!("  ошибка: {} — {}", e.path, e.detail);
    }
    println!("книг в библиотеке: {}", lib.read(queries::count_books)?);
    println!(
        "библиотека: {}, кэш: {}",
        library_dir.display(),
        cache_root.display()
    );
    Ok(())
}

/// MOBI 6: титул, оглавление со ссылками filepos, главы (с разрывами страниц или без), обложка
/// и картинки (img recindex).
fn write_mobi(
    path: &Path,
    title: &str,
    chapters: &[Chapter],
    pagebreaks: bool,
    rng: &mut Rng,
) -> Result<(), Box<dyn std::error::Error>> {
    const PLACEHOLDER: &str = "0000000000";
    let images = vec![
        jpeg(rng, 600, 900, 85),
        jpeg(rng, 800, 500, 80),
        jpeg(rng, 800, 500, 80),
    ];
    let brk = if pagebreaks { "<mbp:pagebreak/>" } else { "" };
    let mut html = format!(
        "<html><head><guide><reference type=\"toc\" title=\"Оглавление\" filepos={PLACEHOLDER} /></guide></head><body>\
         <h1 align=\"center\">{}</h1><p align=\"center\">Анна Тестова</p>{brk}",
        xml(title)
    );
    let mut targets = Vec::new();
    targets.push(html.len());
    html.push_str("<h2>Оглавление</h2>");
    for ch in chapters {
        html.push_str(&format!(
            "<p><a filepos={PLACEHOLDER}>{}</a></p>",
            xml(&ch.title)
        ));
    }
    html.push_str(brk);
    for (i, ch) in chapters.iter().enumerate() {
        targets.push(html.len());
        html.push_str(&format!("<h2>{}</h2>", xml(&ch.title)));
        for (j, p) in ch.paragraphs.iter().enumerate() {
            html.push_str(&format!("<p>{}</p>", xml(p)));
            if j == 3 && i % 8 == 0 {
                html.push_str(&format!(
                    "<p align=\"center\"><img recindex=\"{:05}\" /></p>",
                    2 + (i / 8) % 2
                ));
            }
        }
        html.push_str(brk);
    }
    html.push_str("</body></html>");
    // Ссылки filepos — байтовые смещения: заглушки той же длины заменяются по порядку.
    let mut out = String::with_capacity(html.len());
    let mut rest = html.as_str();
    for target in targets {
        let at = rest.find(PLACEHOLDER).expect("placeholder");
        out.push_str(&rest[..at]);
        out.push_str(&format!("{target:010}"));
        rest = &rest[at + PLACEHOLDER.len()..];
    }
    out.push_str(rest);
    mobi_writer::write(
        path,
        &mobi_writer::MobiBook {
            title,
            authors: &["Анна Тестова"],
            language: Some("ru"),
            locale: 25,
            html: out.as_bytes(),
            images: &images,
            cover: Some(0),
            ..mobi_writer::MobiBook::default()
        },
    )?;
    Ok(())
}

/// Комикс: страницы-картинки с номерами в именах и ComicInfo.xml.
fn write_cbz(
    path: &Path,
    title: &str,
    pages: usize,
    rng: &mut Rng,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut zip = ZipWriter::new(BufWriter::new(File::create(path)?));
    for page in 1..=pages {
        zip.start_file(
            format!("{page:03}.jpg"),
            zip_options(CompressionMethod::Stored),
        )?;
        zip.write_all(&jpeg(rng, 1000, 1500, 80))?;
    }
    zip.start_file("ComicInfo.xml", zip_options(CompressionMethod::Deflated))?;
    zip.write_all(
        format!(
            "<?xml version=\"1.0\"?><ComicInfo><Title>{}</Title><Writer>Анна Тестова</Writer><PageCount>{pages}</PageCount></ComicInfo>",
            xml(title)
        )
        .as_bytes(),
    )?;
    zip.finish()?.flush()?;
    Ok(())
}

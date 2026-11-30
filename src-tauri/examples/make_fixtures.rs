//! Создаёт маленькие тестовые книги в tests/fixtures.
//!
//!     cargo run --example make_fixtures
//!
//! Файлы лежат в репозитории; генератор нужен, чтобы их можно было пересоздать и понять, что внутри.

use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::Path;

use base64::Engine;
use image::{ImageFormat, Rgb, RgbImage};
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, StringFormat, dictionary};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures");
    fs::create_dir_all(&dir)?;

    write_epub(&dir.join("epub2.epub"), &epub2_files())?;
    write_epub(&dir.join("epub3.epub"), &epub3_files())?;
    write_epub(
        &dir.join("epub_guide_cover.epub"),
        &epub_guide_cover_files(),
    )?;
    fs::write(dir.join("fb2_utf8.fb2"), fb2_utf8())?;
    let source = fb2_cp1251();
    let (cp1251, _, _) = encoding_rs::WINDOWS_1251.encode(&source);
    fs::write(dir.join("fb2_cp1251.fb2"), cp1251)?;
    write_zip(
        &dir.join("fb2_zipped.fb2.zip"),
        "book.fb2",
        fb2_zipped().as_bytes(),
    )?;
    write_pdf(&dir.join("meta.pdf"))?;
    fs::write(dir.join("broken.epub"), b"this is not a zip archive")?;
    println!("fixtures written to {}", dir.display());
    Ok(())
}

fn image(format: ImageFormat, w: u32, h: u32) -> Vec<u8> {
    let img = RgbImage::from_fn(w, h, |x, y| Rgb([(x * 4) as u8, (y * 2) as u8, 140]));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, format).expect("encode image");
    out.into_inner()
}

const CONTAINER: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="{OPF}" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"##;

const CHAPTER: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Глава</title></head><body><p>Текст.</p></body></html>"##;

fn epub2_files() -> Vec<(String, Vec<u8>)> {
    let opf = r##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:title>Капитанская дочка</dc:title>
    <dc:creator opf:role="aut" opf:file-as="Пушкин, Александр Сергеевич">Александр Сергеевич Пушкин</dc:creator>
    <dc:creator opf:role="edt">Редактор Редакторов</dc:creator>
    <dc:subject>Классика</dc:subject>
    <dc:subject>Роман</dc:subject>
    <dc:description>&lt;p&gt;Береги честь смолоду.&lt;/p&gt;&lt;p&gt;Второй &amp;amp; абзац.&lt;/p&gt;</dc:description>
    <dc:publisher>Азбука</dc:publisher>
    <dc:language>ru</dc:language>
    <dc:date>1836-12-22</dc:date>
    <dc:identifier id="uid" opf:scheme="ISBN">978-5-389-01006-8</dc:identifier>
    <meta name="calibre:series" content="Повести Пушкина"/>
    <meta name="calibre:series_index" content="2"/>
    <meta name="calibre:rating" content="8"/>
    <meta name="cover" content="cover-img"/>
  </metadata>
  <manifest>
    <item id="cover-img" href="images/cover%201.png" media-type="image/png"/>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"##;
    vec![
        (
            "META-INF/container.xml".into(),
            CONTAINER.replace("{OPF}", "OEBPS/content.opf").into_bytes(),
        ),
        ("OEBPS/content.opf".into(), opf.as_bytes().to_vec()),
        ("OEBPS/text/ch1.xhtml".into(), CHAPTER.as_bytes().to_vec()),
        (
            "OEBPS/images/cover 1.png".into(),
            image(ImageFormat::Png, 60, 90),
        ),
    ]
}

fn epub3_files() -> Vec<(String, Vec<u8>)> {
    let opf = r##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">urn:isbn:9780141439518</dc:identifier>
    <dc:title id="t1">Pride and Prejudice</dc:title>
    <dc:creator id="c1">Jane Austen</dc:creator>
    <meta refines="#c1" property="role" scheme="marc:relators">aut</meta>
    <meta refines="#c1" property="file-as">Austen, Jane</meta>
    <dc:creator id="c2">Some Illustrator</dc:creator>
    <meta refines="#c2" property="role" scheme="marc:relators">ill</meta>
    <dc:language>en</dc:language>
    <meta property="belongs-to-collection" id="s1">Classics Collection</meta>
    <meta refines="#s1" property="collection-type">series</meta>
    <meta refines="#s1" property="group-position">3</meta>
    <meta property="dcterms:modified">2020-01-01T00:00:00Z</meta>
  </metadata>
  <manifest>
    <item id="img" href="img/c.jpg" media-type="image/jpeg" properties="cover-image"/>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
  </manifest>
  <spine><itemref idref="nav"/></spine>
</package>"##;
    vec![
        (
            "META-INF/container.xml".into(),
            CONTAINER.replace("{OPF}", "OPS/package.opf").into_bytes(),
        ),
        ("OPS/package.opf".into(), opf.as_bytes().to_vec()),
        ("OPS/nav.xhtml".into(), CHAPTER.as_bytes().to_vec()),
        ("OPS/img/c.jpg".into(), image(ImageFormat::Jpeg, 80, 120)),
    ]
}

/// Обложка указана только в <guide> через HTML-страницу с SVG <image>.
fn epub_guide_cover_files() -> Vec<(String, Vec<u8>)> {
    let opf = r##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Только guide</dc:title>
  </metadata>
  <manifest>
    <item id="titlepage" href="titlepage.xhtml" media-type="application/xhtml+xml"/>
    <item id="pic" href="pic.png" media-type="image/png"/>
  </manifest>
  <spine><itemref idref="titlepage"/></spine>
  <guide><reference type="cover" title="Обложка" href="titlepage.xhtml"/></guide>
</package>"##;
    let page = r##"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:xlink="http://www.w3.org/1999/xlink"><body>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 60"><image width="40" height="60" xlink:href="pic.png"/></svg>
</body></html>"##;
    vec![
        (
            "META-INF/container.xml".into(),
            CONTAINER.replace("{OPF}", "content.opf").into_bytes(),
        ),
        ("content.opf".into(), opf.as_bytes().to_vec()),
        ("titlepage.xhtml".into(), page.as_bytes().to_vec()),
        ("pic.png".into(), image(ImageFormat::Png, 40, 60)),
    ]
}

fn write_epub(path: &Path, files: &[(String, Vec<u8>)]) -> zip::result::ZipResult<()> {
    let mut zip = ZipWriter::new(File::create(path)?);
    zip.start_file(
        "mimetype",
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
    )?;
    zip.write_all(b"application/epub+zip")?;
    for (name, data) in files {
        zip.start_file(
            name.as_str(),
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )?;
        zip.write_all(data)?;
    }
    zip.finish()?;
    Ok(())
}

fn write_zip(path: &Path, name: &str, data: &[u8]) -> zip::result::ZipResult<()> {
    let mut zip = ZipWriter::new(File::create(path)?);
    zip.start_file(
        name,
        SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
    )?;
    zip.write_all(data)?;
    zip.finish()?;
    Ok(())
}

fn fb2_utf8() -> String {
    let cover = base64::engine::general_purpose::STANDARD.encode(image(ImageFormat::Png, 60, 90));
    // Переносы строк внутри base64, как в настоящих FB2.
    let wrapped: Vec<String> = cover
        .as_bytes()
        .chunks(76)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect();
    format!(
        r##"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
 <description>
  <title-info>
   <genre>sf_fantasy</genre>
   <genre>unknown_code</genre>
   <author><first-name>Аркадий</first-name><middle-name>Натанович</middle-name><last-name>Стругацкий</last-name></author>
   <author><first-name>Борис</first-name><last-name>Стругацкий</last-name></author>
   <book-title>Понедельник начинается в субботу</book-title>
   <annotation><p>Сказка для научных сотрудников</p><p>младшего возраста &amp; старше.</p></annotation>
   <date value="1965-01-01">1965</date>
   <coverpage><image l:href="#cover.png"/></coverpage>
   <lang>ru</lang>
   <sequence name="НИИЧАВО" number="1"/>
  </title-info>
  <document-info><author><nickname>fb2maker</nickname></author></document-info>
  <publish-info><publisher>Детская литература</publisher><year>1965</year><isbn>978-5-17-090831-7</isbn></publish-info>
 </description>
 <body><section><p>Текст книги.</p></section></body>
 <binary id="cover.png" content-type="image/png">
{}
 </binary>
</FictionBook>
"##,
        wrapped.join("\n")
    )
}

fn fb2_cp1251() -> String {
    r##"<?xml version="1.0" encoding="windows-1251"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0">
 <description>
  <title-info>
   <genre>sf_social</genre>
   <author><first-name>Аркадий</first-name><last-name>Стругацкий</last-name></author>
   <book-title>Трудно быть богом</book-title>
   <lang>ru</lang>
  </title-info>
 </description>
 <body><section><p>Ёлки-палки.</p></section></body>
</FictionBook>
"##
    .to_string()
}

fn fb2_zipped() -> String {
    r##"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0">
 <description>
  <title-info>
   <author><first-name>Борис</first-name><last-name>Стругацкий</last-name></author>
   <book-title>Пикник на обочине</book-title>
  </title-info>
 </description>
 <body><section><p>Текст.</p></section></body>
</FictionBook>
"##
    .to_string()
}

/// Строка PDF в UTF-16BE с BOM — так в PDF пишут не-латинский текст.
fn pdf_text(s: &str) -> Object {
    let mut bytes = vec![0xFE, 0xFF];
    for unit in s.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    Object::String(bytes, StringFormat::Hexadecimal)
}

fn write_pdf(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(
        dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" },
    );
    let resources_id = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 48.into()]),
            Operation::new("Td", vec![100.into(), 600.into()]),
            Operation::new("Tj", vec![Object::string_literal("Test PDF")]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode()?));
    let page_id = doc.add_object(
        dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => content_id },
    );
    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => vec![page_id.into()],
        "Count" => 1,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let info_id = doc.add_object(dictionary! {
        "Title" => pdf_text("Тестовый PDF"),
        "Author" => pdf_text("Иван Иванов; Пётр Петров"),
        "Keywords" => Object::string_literal("physics, math"),
        "Subject" => Object::string_literal("A test document"),
        "CreationDate" => Object::string_literal("D:20110503120000+03'00'"),
    });
    doc.trailer.set("Info", info_id);
    doc.save(path)?;
    Ok(())
}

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

#[path = "common/dict_writer.rs"]
mod dict_writer;
#[path = "common/mobi_writer.rs"]
mod mobi_writer;

use dict_writer::StarEntry;
use mobi_writer::MobiBook;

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
    write_mrpro(&dir.join("moonreader.mrpro"))?;
    write_mobi_fixtures(&dir)?;
    write_cbz(&dir.join("comic.cbz"))?;
    write_dictionaries(&dir.join("dict"))?;
    fs::write(dir.join("convert.fb2"), convert_fb2())?;
    write_epub(&dir.join("convert.epub"), &convert_epub_files())?;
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

/// Книга FB2 для проверки конвертации: заголовок книги и эпиграф, вложенные разделы, стихи,
/// цитата, таблица, картинка, ссылки и сноски.
fn convert_fb2() -> String {
    let b64 = |data: Vec<u8>| base64::engine::general_purpose::STANDARD.encode(data);
    let cover = b64(image(ImageFormat::Jpeg, 60, 90));
    let pic = b64(image(ImageFormat::Png, 20, 10));
    format!(
        r##"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
 <description>
  <title-info>
   <genre>sf</genre>
   <author><first-name>Иван</first-name><last-name>Тестовый</last-name></author>
   <book-title>Книга для конвертации</book-title>
   <annotation><p>Разделы, сноски, стихи и картинки.</p></annotation>
   <coverpage><image l:href="#cover.jpg"/></coverpage>
   <lang>ru</lang>
   <sequence name="Проверки" number="2"/>
  </title-info>
  <document-info><author><nickname>make_fixtures</nickname></author><date>2026</date><id>convert-fixture</id><version>1.0</version></document-info>
 </description>
 <body>
  <title>
   <p>Иван Тестовый</p>
   <p>Книга для конвертации</p>
  </title>
  <epigraph><p>Эпиграф книги.</p><text-author>Неизвестный</text-author></epigraph>
  <section id="part1">
   <title><p>Часть первая</p></title>
   <section id="ch1">
    <title>
     <p>Глава 1</p>
     <p>Начало</p>
    </title>
    <epigraph><p>Эпиграф главы.</p></epigraph>
    <p>Первый абзац с <emphasis>курсивом</emphasis>, <strong>жирным</strong> и сноской<a l:href="#n1" type="note">[1]</a>.</p>
    <p>Ссылка на <a l:href="#ch2">вторую главу</a> и <a l:href="https://example.com/">сайт</a>.</p>
    <empty-line/>
    <poem>
     <title><p>Стихи</p></title>
     <stanza><v>Строка один,</v><v>строка два.</v></stanza>
     <stanza><v>Вторая строфа.</v></stanza>
     <text-author>Поэт</text-author>
    </poem>
    <cite><p>Цитата.</p><text-author>Автор цитаты</text-author></cite>
    <image l:href="#pic.png"/>
    <subtitle>* * *</subtitle>
    <table><tr><th>Ключ</th><th>Значение</th></tr><tr><td>а</td><td align="right">1</td></tr></table>
   </section>
   <section id="ch2">
    <title><p>Глава 2</p></title>
    <p>Текст второй главы<a l:href="#n2" type="note">[2]</a>.</p>
   </section>
  </section>
  <section id="part2">
   <title><p>Часть вторая</p></title>
   <p>Текст второй части.</p>
  </section>
 </body>
 <body name="notes">
  <title><p>Примечания</p></title>
  <section id="n1"><title><p>1</p></title><p>Первая сноска.</p></section>
  <section id="n2"><title><p>2</p></title><p>Вторая сноска.</p><p>Её второй абзац.</p></section>
 </body>
 <binary id="cover.jpg" content-type="image/jpeg">{cover}</binary>
 <binary id="pic.png" content-type="image/png">{pic}</binary>
</FictionBook>
"##
    )
}

/// Книга EPUB 3 для проверки конвертации: страница обложки, стили, оглавление nav с вложенным
/// пунктом, сноска в отдельном файле вне порядка чтения, таблица, список, ссылки между файлами.
fn convert_epub_files() -> Vec<(String, Vec<u8>)> {
    let opf = r##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="bookid">urn:uuid:0b6e8a3c-1d2e-4f50-9a7b-c8d9e0f1a2b3</dc:identifier>
    <dc:title>Книга EPUB для конвертации</dc:title>
    <dc:creator id="a1">Мария Проверкина</dc:creator>
    <meta refines="#a1" property="file-as">Проверкина, Мария</meta>
    <dc:language>ru</dc:language>
    <meta property="dcterms:modified">2026-01-01T00:00:00Z</meta>
    <meta name="cover" content="cover-image"/>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="css" href="css/style.css" media-type="text/css"/>
    <item id="cover-image" href="images/cover.jpg" media-type="image/jpeg" properties="cover-image"/>
    <item id="cover" href="text/cover.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="notes" href="text/notes.xhtml" media-type="application/xhtml+xml"/>
    <item id="pic" href="images/pic.png" media-type="image/png"/>
  </manifest>
  <spine>
    <itemref idref="cover"/>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
    <itemref idref="notes" linear="no"/>
  </spine>
</package>"##;
    let page = |title: &str, body: &str| {
        format!(
            r##"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="ru" xml:lang="ru">
<head><title>{title}</title><link rel="stylesheet" type="text/css" href="../css/style.css"/></head>
<body>
{body}
</body>
</html>"##
        )
        .into_bytes()
    };
    let nav = r##"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Оглавление</title></head>
<body><nav epub:type="toc" id="toc"><h1>Оглавление</h1><ol>
<li><a href="text/ch1.xhtml">Глава 1</a><ol><li><a href="text/ch1.xhtml#s1">Раздел 1.1</a></li></ol></li>
<li><a href="text/ch2.xhtml">Глава 2</a></li>
</ol></nav></body>
</html>"##;
    vec![
        (
            "META-INF/container.xml".into(),
            CONTAINER.replace("{OPF}", "OEBPS/content.opf").into_bytes(),
        ),
        ("OEBPS/content.opf".into(), opf.as_bytes().to_vec()),
        ("OEBPS/nav.xhtml".into(), nav.as_bytes().to_vec()),
        (
            "OEBPS/css/style.css".into(),
            b".it { font-style: italic }
span.b { font-weight: bold }
.chapter-title { text-align: center }
"
            .to_vec(),
        ),
        (
            "OEBPS/text/cover.xhtml".into(),
            page(
                "Обложка",
                r#"<div style="text-align: center"><img src="../images/cover.jpg" alt="Обложка"/></div>"#,
            ),
        ),
        (
            "OEBPS/text/ch1.xhtml".into(),
            page(
                "Глава 1",
                r##"<h1 class="chapter-title">Глава 1</h1>
<p>Текст <span class="it">курсивом</span>, <span class="b">жирным</span> и сноска<a epub:type="noteref" href="notes.xhtml#fn1" id="ref1"><sup>1</sup></a>.</p>
<p>Строка один<br/>строка два</p>
<p><img src="../images/pic.png" alt="Рисунок"/></p>
<blockquote><p>Цитата.</p></blockquote>
<h2 id="s1">Раздел 1.1</h2>
<p>Текст раздела &amp; продолжение&#160;— с неразрывным пробелом.</p>
<ul><li>Первый пункт</li><li>Второй пункт</li></ul>"##,
            ),
        ),
        (
            "OEBPS/text/ch2.xhtml".into(),
            page(
                "Глава 2",
                r##"<section epub:type="chapter" id="chapter2">
<h1>Глава 2</h1>
<p>Ссылка на <a href="ch1.xhtml#s1">раздел 1.1</a> и <a href="https://example.com/">сайт</a>.</p>
<table><tr><th>Ключ</th><th>Значение</th></tr><tr><td>а</td><td>1</td></tr></table>
<pre>код  с  пробелами</pre>
</section>"##,
            ),
        ),
        (
            "OEBPS/text/notes.xhtml".into(),
            page(
                "Примечания",
                r##"<h1>Примечания</h1>
<aside epub:type="footnote" id="fn1"><p><a href="ch1.xhtml#ref1">1</a> Текст сноски.</p></aside>"##,
            ),
        ),
        (
            "OEBPS/images/cover.jpg".into(),
            image(ImageFormat::Jpeg, 60, 90),
        ),
        (
            "OEBPS/images/pic.png".into(),
            image(ImageFormat::Png, 20, 10),
        ),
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

/// MOBI 6 с EXTH и обложкой; «KF8» (заголовок версии 8, windows-1252, только миниатюра);
/// книга с DRM; простой текст Palm (TEXtREAd).
fn write_mobi_fixtures(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let html = "<html><head><guide></guide></head><body><h1>Глава 1</h1><p>Мороз и солнце; день чудесный!</p>\
                <mbp:pagebreak/><h1>Глава 2</h1><p>Ещё ты дремлешь, друг прелестный.</p><img recindex=\"00002\"/></body></html>";
    mobi_writer::write(
        &dir.join("mobi6.mobi"),
        &MobiBook {
            title: "Зимнее утро",
            authors: &["Пушкин, Александр", "Иван Петров & Пётр Иванов"],
            language: Some("ru"),
            locale: 25,
            publisher: Some("Азбука"),
            description: Some("<p>Стихи &amp; проза.</p><p>Второй абзац.</p>"),
            isbn: Some("978-5-389-01006-8"),
            subjects: &["Поэзия", "Классика; Русская"],
            published: Some("1829-11-03T00:00:00+00:00"),
            html: html.as_bytes(),
            images: &[
                image(ImageFormat::Png, 60, 90),
                image(ImageFormat::Jpeg, 40, 30),
            ],
            cover: Some(0),
            ..MobiBook::default()
        },
    )?;
    mobi_writer::write(
        &dir.join("kf8.azw3"),
        &MobiBook {
            title: "Café Society",
            authors: &["Zoë Smith"],
            locale: 9,
            html: b"<html><body><p>Caf\xe9.</p></body></html>",
            images: &[image(ImageFormat::Jpeg, 50, 80)],
            thumbnail: Some(0),
            version: 8,
            encoding: 1252,
            compress: false,
            ..MobiBook::default()
        },
    )?;
    mobi_writer::write(
        &dir.join("drm.mobi"),
        &MobiBook {
            title: "Locked",
            authors: &["Someone"],
            encryption: 2,
            ..MobiBook::default()
        },
    )?;
    mobi_writer::write(
        &dir.join("palmdoc.prc"),
        &MobiBook {
            title: "Plain text",
            kind: b"TEXtREAd",
            html: b"Plain text, no markup.",
            ..MobiBook::default()
        },
    )?;
    Ok(())
}

/// Комикс: страницы с числами в именах (порядок «как у людей»), мусор macOS, ComicInfo.xml
/// с обложкой на второй странице.
fn write_cbz(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut zip = ZipWriter::new(File::create(path)?);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in [
        ("pages/10.jpg", image(ImageFormat::Jpeg, 30, 45)),
        ("pages/2.png", image(ImageFormat::Png, 32, 48)),
        ("pages/1.jpg", image(ImageFormat::Jpeg, 34, 51)),
        ("__MACOSX/pages/._1.jpg", b"junk".to_vec()),
    ] {
        zip.start_file(name, stored)?;
        zip.write_all(&data)?;
    }
    zip.start_file("ComicInfo.xml", deflated)?;
    zip.write_all(
        r#"<?xml version="1.0" encoding="utf-8"?>
<ComicInfo>
  <Title>Ёжик в тумане</Title>
  <Series>Сказки</Series>
  <Number>2</Number>
  <Summary>Ёжик идёт к медвежонку.</Summary>
  <Year>1975</Year>
  <Writer>Сергей Козлов</Writer>
  <Penciller>Франческа Ярбусова</Penciller>
  <Genre>Сказка, Детям</Genre>
  <LanguageISO>ru</LanguageISO>
  <Pages><Page Image="0"/><Page Image="1" Type="FrontCover"/><Page Image="2"/></Pages>
</ComicInfo>"#
            .as_bytes(),
    )?;
    zip.finish()?;
    Ok(())
}

/// Резервная копия Moon+ Reader Pro (.mrpro) с вымышленными книгами, устроенная как настоящая:
/// zip, файлы внутри названы `com.flyersoft.moonreaderp/<N>.tag`, а `_names.list` — их настоящие
/// пути по строкам (строка N — файл N.tag). База mrbooks.db — SQLite со схемой Moon+ Reader.
fn write_mrpro(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    const PREFIX: &str = "com.flyersoft.moonreaderp/";
    // Книги — тестовые файлы библиотеки: FB2 в zip и PDF находятся по имени файла, EPUB — по
    // названию и автору (файл на телефоне назван иначе). «Тихого сада» в библиотеке нет, DJVU
    // BurmaReader не открывает, «Не читали» только открывали (позиция в начале) — их не переносят.
    const FBZ: &str = "/sdcard/Books/fb2_zipped.fb2.zip";
    const EPUB: &str = "/sdcard/Download/Austen - Pride.epub";
    const PDF: &str = "/sdcard/Download/meta.pdf";
    const MISSING: &str = "/sdcard/Книги/Иванов_Тихий_сад.fb2";
    const DJVU: &str = "/sdcard/Книги/Справочник.djvu";
    const IDLE: &str = "/sdcard/Книги/Не читали.epub";

    let names = [
        "shared_prefs/positions10.xml",
        "shared_prefs/theme_Night Theme.xml",
        "databases/mrbooks.db",
    ];

    // Позиции: книга — «глава@часть#смещение:процент%»; PDF и DJVU — «масштаб#x:y@false*страница»
    // под ключом с повтором расширения («.pdfpdf»), у DJVU есть и «страница:процент%»; ключи в нижнем
    // регистре.
    let entries = [
        (FBZ.to_lowercase(), "3@0#1520:42.5%"),
        (EPUB.to_lowercase(), "0@0#0:100%"),
        (
            format!("{}pdf", PDF.to_lowercase()),
            "1.2736912#38.821663:842.161@false*0",
        ),
        (MISSING.to_lowercase(), "1@0#200:10%"),
        (DJVU.to_lowercase(), "5:12%"),
        (format!("{}pdf", DJVU.to_lowercase()), "1.0#0.0:0.0@false*5"),
        (IDLE.to_lowercase(), "0@0#0:0%"),
    ];
    let mut positions =
        String::from("<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n<map>\n");
    for (key, value) in &entries {
        positions.push_str(&format!("    <string name=\"{key}\">{value}</string>\n"));
    }
    positions.push_str("</map>\n");
    let theme = "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n<map>\n    \
                 <int name=\"fontColor\" value=\"-5592406\" />\n    \
                 <int name=\"backgroundColor\" value=\"-16777216\" />\n</map>\n";

    let db_path = std::env::temp_dir().join(format!("burma-mrbooks-{}.db", std::process::id()));
    let _ = fs::remove_file(&db_path);
    {
        let db = rusqlite::Connection::open(&db_path)?;
        db.execute_batch(
            "CREATE TABLE android_metadata (locale TEXT);
             INSERT INTO android_metadata VALUES ('ru_RU');
             CREATE TABLE books (_id integer primary key autoincrement, book text, filename text, lowerFilename text, author text, description text, category text, thumbFile text, coverFile text, addTime text, favorite text, downloadUrl text, rate text, bak1 text, bak2 text);
             CREATE TABLE notes (_id integer primary key autoincrement, book text, filename text, lowerFilename text, lastChapter NUMERIC, lastSplitIndex NUMERIC, lastPosition NUMERIC, highlightLength NUMERIC, highlightColor NUMERIC, time NUMERIC, bookmark text, note text, original text, underline NUMERIC, strikethrough NUMERIC, bak text);
             CREATE TABLE statistics (_id integer primary key autoincrement, filename text, usedTime NUMERIC, readWords NUMERIC, dates text);
             CREATE TABLE tmpbooks (_id integer primary key autoincrement, book text, filename text, lowerFilename text, author text, description text, category text, thumbFile text, coverFile text, addTime text, favorite text, downloadUrl text, rate text, bak1 text, bak2 text);
             CREATE TABLE covers2 (_id integer primary key autoincrement, filename text, cover text);",
        )?;
        // addTime — мс Unix строкой; favorite и rate — строки ('' или '0', если не заданы).
        let books: [(&str, &str, &str, &str); 6] = [
            (
                "Пикник на обочине",
                FBZ,
                "Борис Стругацкий",
                "1764000000000",
            ),
            ("Pride and Prejudice", EPUB, "Austen Jane", "1764100000000"),
            ("meta", PDF, "", "1764200000000"),
            ("Тихий сад", MISSING, "Иван Иванов", "1764300000000"),
            ("Справочник", DJVU, "", "1764400000000"),
            ("Не читали", IDLE, "", "1764450000000"),
        ];
        for (title, file, author, added) in books {
            db.execute(
                "INSERT INTO books (book, filename, lowerFilename, author, description, category, thumbFile,
                                    coverFile, addTime, favorite, downloadUrl, rate, bak1, bak2)
                 VALUES (?1, ?2, ?3, ?4, '', '', '', '', ?5, '', '', '0', '', '')",
                rusqlite::params![title, file, file.to_lowercase(), author, added],
            )?;
        }
        // Выделения: глава, часть, смещение и длина в тексте главы; цвет — ARGB как знаковое int;
        // time — мс Unix; original — выделенный текст, у закладки пустой (в bookmark — начало
        // страницы); underline и strikethrough — вид выделения. У PDF глава — номер страницы.
        struct Note<'a> {
            book: &'a str,
            file: &'a str,
            chapter: i64,
            position: i64,
            length: i64,
            color: i64,
            bookmark: &'a str,
            note: &'a str,
            original: &'a str,
            underline: i64,
        }
        let notes = [
            Note {
                book: "Пикник на обочине",
                file: FBZ,
                chapter: 1,
                position: 120,
                length: 5,
                color: 1_996_532_479,
                bookmark: "",
                note: "",
                original: "Текст",
                underline: 0,
            },
            Note {
                book: "Пикник на обочине",
                file: FBZ,
                chapter: 3,
                position: 468,
                length: 19,
                color: -3_368_512,
                bookmark: "",
                note: "Запомнить",
                original: "Ветер шумел в липах",
                underline: 0,
            },
            Note {
                book: "Пикник на обочине",
                file: FBZ,
                chapter: 2,
                position: 0,
                length: 0,
                color: 0,
                bookmark: "Начало второй главы",
                note: "",
                original: "",
                underline: 0,
            },
            Note {
                book: "Pride and Prejudice",
                file: EPUB,
                chapter: 0,
                position: 170,
                length: 19,
                color: -16_711_936,
                bookmark: "",
                note: "",
                original: "The north wind blew",
                underline: 1,
            },
            Note {
                book: "meta",
                file: PDF,
                chapter: 0,
                position: 23,
                length: 8,
                color: -256,
                bookmark: "",
                note: "Формула",
                original: "Test PDF",
                underline: 0,
            },
            Note {
                book: "Тихий сад",
                file: MISSING,
                chapter: 1,
                position: 120,
                length: 24,
                color: 1_996_532_479,
                bookmark: "",
                note: "",
                original: "В саду было тихо и светло",
                underline: 0,
            },
        ];
        for (n, note) in notes.iter().enumerate() {
            db.execute(
                "INSERT INTO notes (book, filename, lowerFilename, lastChapter, lastSplitIndex, lastPosition,
                                    highlightLength, highlightColor, time, bookmark, note, original,
                                    underline, strikethrough, bak)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0, '0')",
                rusqlite::params![
                    note.book,
                    note.file,
                    note.file.to_lowercase(),
                    note.chapter,
                    note.position,
                    note.length,
                    note.color,
                    1_764_500_000_000_i64 + i64::try_from(n)? * 60_000,
                    note.bookmark,
                    note.note,
                    note.original,
                    note.underline
                ],
            )?;
        }
        // Статистика: usedTime — мс, readWords — слова; dates — строки «день|мс@слов #процент%»,
        // день — номер дня от 1970-01-01.
        let stats: [(&str, i64, i64, &str); 5] = [
            (
                FBZ,
                5_400_000,
                9_000,
                "20420|1800000@3000 #12.0%\n20421|2400000@4000 #30.5%\n20423|1200000@2000 #42.5%\n",
            ),
            (EPUB, 600_000, 1_200, "20425|600000@1200 #100.0%\n"),
            (PDF, 900_000, 3_000, "20426|900000@3000 #100.0%\n"),
            (MISSING, 600_000, 1_000, "20410|600000@1000 #10.0%\n"),
            (DJVU, 300_000, 500, "20411|300000@500 #12.0%\n"),
        ];
        for (file, used, words, dates) in stats {
            db.execute(
                "INSERT INTO statistics (filename, usedTime, readWords, dates) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![file, used, words, dates],
            )?;
        }
    }
    let db_bytes = fs::read(&db_path)?;
    let _ = fs::remove_file(&db_path);

    let contents: [&[u8]; 3] = [positions.as_bytes(), theme.as_bytes(), &db_bytes];
    let mut zip = ZipWriter::new(File::create(path)?);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (n, data) in contents.iter().enumerate() {
        zip.start_file(format!("{PREFIX}{}.tag", n + 1), options)?;
        zip.write_all(data)?;
    }
    zip.start_file(format!("{PREFIX}_names.list"), options)?;
    for name in names {
        writeln!(zip, "{PREFIX}{name}")?;
    }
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

/// Словари: StarDict (HTML в dictzip с кусками по 64 байта, синонимы), StarDict с XDXF,
/// DSL в UTF-16LE, DSL в UTF-8 в обычном gzip во вложенной папке, сокращения (_abrv — не словарь)
/// и испорченный StarDict без .idx.
fn write_dictionaries(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    fs::create_dir_all(dir)?;
    let study = "<b>study</b> <i>n.</i> 1) изучение, исследование; 2) научные занятия; \
                 3) кабинет; <i>v.</i> изучать, исследовать, учиться, заниматься";
    dict_writer::write_stardict(
        dir,
        "en-ru",
        "Test English-Russian",
        "h",
        vec![
            StarEntry::new("book", "<b>книга</b>; <i>v.</i> заказывать"),
            StarEntry::new("color", "цвет").with_synonyms(&["colour"]),
            StarEntry::new("go", "идти, ходить"),
            StarEntry::new("look after", "присматривать, заботиться"),
            StarEntry::new("study", study),
            StarEntry::new("child", "ребёнок"),
            StarEntry::new("London", "Лондон"),
            StarEntry::new("test", "StarDict: тест"),
        ],
        Some(64),
    )?;
    dict_writer::write_stardict(
        &dir.join("xdxf"),
        "cats",
        "Test XDXF",
        "x",
        vec![
            StarEntry::new(
                "cat",
                "<k>cat</k> <tr>kæt</tr> <dtrn>кошка</dtrn>, см. <kref>dog</kref>",
            ),
            StarEntry::new("dog", "<k>dog</k> <dtrn>собака</dtrn>"),
        ],
        None,
    )?;
    let ru_en = "#NAME\t\"Тестовый русско-английский\"
#INDEX_LANGUAGE\t\"Russian\"
#CONTENTS_LANGUAGE\t\"English\"
{{Комментарий в начале файла}}

книга
\t[m1][trn]book[/trn][/m]
\t[m2][ex][lang id=1049]~ рекордов[/lang] — record book[/ex][/m]
\t[m1]см. [ref]том[/ref][/m]

читать
\t[m1][trn]read[/trn][/m]
\t@ читать вслух
\t[m1][trn]read aloud[/trn][/m]
\t@

учиться
\t[m1][trn]study, learn[/trn][/m]

день
\t[m1][trn]day[/trn][/m]

красный
\t[m1][c red]red[/c][/m]

время
\t[m1][trn]time[/trn] {{устар.}}[/m]

ёлка
\t[m1][trn]fir tree[/trn][/m]

абзац(ы)
\t[m1][trn]paragraph[/trn][/m]

том
томик{ (уменьш.)}
\t[m1][trn]volume[/trn] [p]м.[/p][/m]
";
    fs::write(
        dir.join("ru-en.dsl"),
        dict_writer::utf16le(&ru_en.replace('\n', "\r\n")),
    )?;
    fs::write(
        dir.join("ru-en_abrv.dsl"),
        dict_writer::utf16le("#NAME\t\"Сокращения\"\r\n\r\nм.\r\n\tмужской род\r\n"),
    )?;
    let de_ru = "#NAME \"Testwörterbuch\"
#INDEX_LANGUAGE \"German\"
#CONTENTS_LANGUAGE \"Russian\"

Haus
\t[m1][trn]дом[/trn][/m]

gehen{ (ging, gegangen)}
\t[m1][trn]идти[/trn][/m]

Auto(s)
\t[m1][trn]машина[/trn][/m]

test
\t[m1]DSL: тест[/m]
";
    fs::create_dir_all(dir.join("sub"))?;
    fs::write(
        dir.join("sub").join("de-ru.dsl.dz"),
        dict_writer::gzip(de_ru.as_bytes())?,
    )?;
    fs::create_dir_all(dir.join("broken"))?;
    fs::write(
        dir.join("broken").join("broken.ifo"),
        "StarDict's dict ifo file\nversion=2.4.2\nbookname=Broken\nwordcount=1\n",
    )?;
    Ok(())
}

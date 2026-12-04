//! Выход EPUB 3 (с toc.ncx для читалок EPUB 2): разделы, оглавление, картинки, обложка.
//! Метаданные OPF пишет formats::embed — тот же код, что у копий для устройств.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use super::tree;
use super::{Book, Kind, TocItem};
use crate::error::Result;
use crate::formats::embed::{self, CoverImage, Metadata};

/// Папка книги в архиве (от неё — пути в OPF).
const DIR: &str = "OEBPS/";

/// Пункт оглавления с адресом файла.
struct Entry {
    label: String,
    href: String,
    children: Vec<Entry>,
}

pub fn write(book: &Book, meta: &Metadata, cover: Option<&CoverImage>) -> Result<Vec<u8>> {
    let title = match meta.title.trim() {
        "" => book.title.clone().unwrap_or_default(),
        title => title.to_string(),
    };
    let language = meta.language.as_deref().or(book.language.as_deref());

    // Файлы разделов; страница обложки книги не нужна — обложка своя.
    let mut count = 0;
    let files: Vec<Option<String>> = book
        .sections
        .iter()
        .map(|s| {
            (s.kind != Kind::Cover).then(|| {
                count += 1;
                format!("part{count:04}.xhtml")
            })
        })
        .collect();
    // id → номер раздела; цели ссылок на сноски.
    let mut place: HashMap<&str, usize> = HashMap::new();
    let mut noterefs: HashSet<&str> = HashSet::new();
    for (i, s) in book.sections.iter().enumerate() {
        if files[i].is_none() {
            continue;
        }
        s.body.walk(&mut |el| {
            if let Some(id) = el.attr("id") {
                place.entry(id).or_insert(i);
            }
            if el.name == "a"
                && el.has_word("epub:type", "noteref")
                && let Some(target) = el.attr("href").and_then(|h| h.strip_prefix('#'))
            {
                noterefs.insert(target);
            }
        });
    }

    let mut parts: Vec<(String, String)> = Vec::new();
    let mut used_images: HashSet<String> = HashSet::new();
    for (i, s) in book.sections.iter().enumerate() {
        let Some(file) = &files[i] else {
            continue;
        };
        let mut body = s.body.clone();
        body.name = "body".into();
        let notes = s.kind == Kind::Notes;
        tree::retain(&mut body, &mut |el| {
            if el.name == "a"
                && let Some(target) = el
                    .attr("href")
                    .and_then(|h| h.strip_prefix('#'))
                    .map(str::to_string)
            {
                match place.get(target.as_str()) {
                    Some(&j) if j == i => {}
                    Some(&j) => {
                        let href = format!("{}#{target}", files[j].as_deref().unwrap_or_default());
                        el.set_attr("href", &href);
                    }
                    None => {
                        el.remove_attr("href");
                    }
                }
            }
            if el.name == "img"
                && let Some(src) = el.attr("src").map(str::to_string)
            {
                el.set_attr("src", &format!("../images/{src}"));
                used_images.insert(src);
            }
            // Сноска для читалок, которые показывают её во всплывающем окне.
            let footnote = notes
                && el.attr("epub:type").is_none()
                && el.attr("id").is_some_and(|id| noterefs.contains(id));
            if footnote {
                el.set_attr("epub:type", "footnote");
            }
            true
        });
        let mut xhtml = String::with_capacity(4096);
        head(&mut xhtml, &title, language, Some("../style.css"));
        tree::write_xhtml(&mut xhtml, &body);
        xhtml.push_str("</html>\n");
        parts.push((file.clone(), xhtml));
    }

    // Обложка: картинка и страница с ней.
    let cover = cover.map(|c| {
        let taken: HashSet<String> = book.images.iter().map(|i| i.name.to_lowercase()).collect();
        let name = (1..)
            .map(|n| match n {
                1 => format!("cover.{}", c.extension),
                n => format!("cover-{n}.{}", c.extension),
            })
            .find(|n| !taken.contains(n))
            .expect("свободное имя найдётся");
        let page = cover_page(&title, language, &name, &c.bytes);
        (c, name, page)
    });

    // Оглавление.
    let mut toc = entries(&book.toc, &files, &place);
    if toc.is_empty() {
        toc = fallback_toc(book, &files, &title);
    }
    let uid = format!("urn:uuid:{}", uuid::Uuid::new_v4());
    let ncx = ncx(&toc, &uid, &title, language);
    let nav = nav(&toc, &title, language);

    // OPF: заготовка, метаданные библиотеки — через embed.
    let images: Vec<(usize, &super::Image)> = book
        .images
        .iter()
        .filter(|i| used_images.contains(&i.name))
        .enumerate()
        .collect();
    let mut manifest = String::new();
    let mut spine = String::new();
    let mut guide = String::new();
    let item = |out: &mut String, id: &str, href: &str, media: &str, properties: &str| {
        out.push_str("    <item id=\"");
        out.push_str(id);
        out.push_str("\" href=\"");
        tree::escape_attr(out, href);
        out.push_str("\" media-type=\"");
        out.push_str(media);
        out.push('"');
        if !properties.is_empty() {
            out.push_str(" properties=\"");
            out.push_str(properties);
            out.push('"');
        }
        out.push_str("/>\n");
    };
    item(
        &mut manifest,
        "ncx",
        "toc.ncx",
        "application/x-dtbncx+xml",
        "",
    );
    item(
        &mut manifest,
        "nav",
        "nav.xhtml",
        "application/xhtml+xml",
        "nav",
    );
    item(&mut manifest, "css", "style.css", "text/css", "");
    if let Some((c, name, _)) = &cover {
        item(
            &mut manifest,
            "cover-image",
            &format!("images/{name}"),
            c.mime,
            "cover-image",
        );
        item(
            &mut manifest,
            "cover",
            "text/cover.xhtml",
            "application/xhtml+xml",
            "svg",
        );
        spine.push_str("    <itemref idref=\"cover\"/>\n");
        guide.push_str(
            "    <reference type=\"cover\" title=\"Cover\" href=\"text/cover.xhtml\"/>\n",
        );
    }
    let mut first_text = true;
    for (i, file) in files.iter().enumerate() {
        let Some(file) = file else {
            continue;
        };
        let id = file.trim_end_matches(".xhtml");
        item(
            &mut manifest,
            id,
            &format!("text/{file}"),
            "application/xhtml+xml",
            "",
        );
        let linear = book.sections[i].linear;
        spine.push_str(&format!(
            "    <itemref idref=\"{id}\"{}/>\n",
            if linear { "" } else { " linear=\"no\"" }
        ));
        if linear && std::mem::take(&mut first_text) {
            guide.push_str(&format!(
                "    <reference type=\"text\" title=\"Text\" href=\"text/{file}\"/>\n"
            ));
        }
    }
    for (n, image) in &images {
        item(
            &mut manifest,
            &format!("img{:04}", n + 1),
            &format!("images/{}", image.name),
            image.media_type,
            "",
        );
    }
    let mut opf = String::new();
    opf.push_str(concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
        "<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"uid\">\n",
        "  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n",
        "    <dc:identifier id=\"uid\">",
    ));
    opf.push_str(&uid);
    opf.push_str("</dc:identifier>\n    <dc:title>");
    tree::escape_text(&mut opf, &title);
    opf.push_str("</dc:title>\n    <dc:language>");
    tree::escape_text(&mut opf, language.unwrap_or("und"));
    opf.push_str("</dc:language>\n    <meta property=\"dcterms:modified\">");
    opf.push_str(&modified());
    opf.push_str("</meta>\n");
    if cover.is_some() {
        opf.push_str("    <meta name=\"cover\" content=\"cover-image\"/>\n");
    }
    opf.push_str("  </metadata>\n  <manifest>\n");
    opf.push_str(&manifest);
    opf.push_str("  </manifest>\n  <spine toc=\"ncx\">\n");
    opf.push_str(&spine);
    opf.push_str("  </spine>\n");
    if !guide.is_empty() {
        opf.push_str("  <guide>\n");
        opf.push_str(&guide);
        opf.push_str("  </guide>\n");
    }
    opf.push_str("</package>\n");
    let opf = embed::opf_metadata(&opf, meta, DIR)?;

    // Архив: mimetype — первым и без сжатия; картинки уже сжаты.
    let size = parts.iter().map(|(_, x)| x.len()).sum::<usize>()
        + images.iter().map(|(_, i)| i.data.len()).sum::<usize>();
    let mut zip = ZipWriter::new(Cursor::new(Vec::with_capacity(size / 2 + 4096)));
    let stored = options(CompressionMethod::Stored);
    let deflated = options(CompressionMethod::Deflated);
    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;
    zip.start_file("META-INF/container.xml", deflated)?;
    zip.write_all(CONTAINER.as_bytes())?;
    zip.start_file(format!("{DIR}content.opf"), deflated)?;
    zip.write_all(opf.as_bytes())?;
    zip.start_file(format!("{DIR}toc.ncx"), deflated)?;
    zip.write_all(ncx.as_bytes())?;
    zip.start_file(format!("{DIR}nav.xhtml"), deflated)?;
    zip.write_all(nav.as_bytes())?;
    zip.start_file(format!("{DIR}style.css"), deflated)?;
    zip.write_all(book.css.as_bytes())?;
    if let Some((c, name, page)) = &cover {
        zip.start_file(format!("{DIR}text/cover.xhtml"), deflated)?;
        zip.write_all(page.as_bytes())?;
        zip.start_file(format!("{DIR}images/{name}"), stored)?;
        zip.write_all(&c.bytes)?;
    }
    for (file, xhtml) in &parts {
        zip.start_file(format!("{DIR}text/{file}"), deflated)?;
        zip.write_all(xhtml.as_bytes())?;
    }
    for (_, image) in &images {
        let compressed = matches!(
            image.media_type,
            "image/jpeg" | "image/png" | "image/gif" | "image/webp"
        );
        zip.start_file(
            format!("{DIR}images/{}", image.name),
            if compressed { stored } else { deflated },
        )?;
        zip.write_all(&image.data)?;
    }
    Ok(zip.finish()?.into_inner())
}

const CONTAINER: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

fn options(method: CompressionMethod) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(method)
        .last_modified_time(DateTime::default())
}

/// Время правки для OPF: «ГГГГ-ММ-ДДTчч:мм:ссZ».
fn modified() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    crate::time::iso_date(now).replace("+00:00", "Z")
}

/// Начало документа XHTML до `<body>`.
fn head(out: &mut String, title: &str, language: Option<&str>, css: Option<&str>) {
    out.push_str(concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n",
        "<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\"",
    ));
    if let Some(language) = language {
        out.push_str(" lang=\"");
        tree::escape_attr(out, language);
        out.push_str("\" xml:lang=\"");
        tree::escape_attr(out, language);
        out.push('"');
    }
    out.push_str("><head><meta charset=\"utf-8\"/><title>");
    tree::escape_text(out, title);
    out.push_str("</title>");
    if let Some(css) = css {
        out.push_str("<link rel=\"stylesheet\" type=\"text/css\" href=\"");
        out.push_str(css);
        out.push_str("\"/>");
    }
    out.push_str("</head>");
}

/// Страница обложки: картинка во весь экран с сохранением пропорций (SVG, как у Calibre).
fn cover_page(title: &str, language: Option<&str>, name: &str, bytes: &[u8]) -> String {
    let (width, height) = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .unwrap_or((600, 800));
    let mut out = String::new();
    head(&mut out, title, language, None);
    out.push_str(&format!(
        concat!(
            "<body epub:type=\"cover\" style=\"margin: 0; padding: 0; text-align: center\">",
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" ",
            "version=\"1.1\" width=\"100%\" height=\"100%\" viewBox=\"0 0 {w} {h}\" ",
            "preserveAspectRatio=\"xMidYMid meet\"><image width=\"{w}\" height=\"{h}\" ",
            "xlink:href=\"../images/{name}\"/></svg></body></html>\n"
        ),
        w = width,
        h = height,
        name = name
    ));
    out
}

/// Оглавление книги → пункты с файлами; пункты страницы обложки пропускаются (их подпункты
/// поднимаются на уровень выше).
fn entries(
    items: &[TocItem],
    files: &[Option<String>],
    place: &HashMap<&str, usize>,
) -> Vec<Entry> {
    let mut out = Vec::new();
    for item in items {
        let children = entries(&item.children, files, place);
        let Some(file) = files.get(item.section).and_then(Option::as_ref) else {
            out.extend(children);
            continue;
        };
        let href = match item.id.as_deref() {
            Some(id) if place.get(id) == Some(&item.section) => format!("text/{file}#{id}"),
            _ => format!("text/{file}"),
        };
        let label = crate::text::clean(&item.label);
        out.push(Entry {
            label: if label.is_empty() {
                "—".into()
            } else {
                label
            },
            href,
            children,
        });
    }
    out
}

/// Книга без оглавления: пункт на раздел с заголовком (без них — один пункт на начало).
fn fallback_toc(book: &Book, files: &[Option<String>], title: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    for (i, s) in book.sections.iter().enumerate() {
        let Some(file) = &files[i] else {
            continue;
        };
        let mut heading = None;
        s.body.walk(&mut |el| {
            if heading.is_none()
                && (matches!(el.name.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
                    || (el.name == "header" && el.has_class("title")))
            {
                heading = crate::text::non_empty(&el.text());
            }
        });
        if let Some(label) = heading {
            let label: String = label.chars().take(100).collect();
            out.push(Entry {
                label,
                href: format!("text/{file}"),
                children: Vec::new(),
            });
        }
    }
    if out.is_empty()
        && let Some(file) = files.iter().flatten().next()
    {
        out.push(Entry {
            label: if title.is_empty() {
                "—".into()
            } else {
                title.to_string()
            },
            href: format!("text/{file}"),
            children: Vec::new(),
        });
    }
    out
}

fn nav(toc: &[Entry], title: &str, language: Option<&str>) -> String {
    fn items(out: &mut String, entries: &[Entry]) {
        for e in entries {
            out.push_str("<li><a href=\"");
            tree::escape_attr(out, &e.href);
            out.push_str("\">");
            tree::escape_text(out, &e.label);
            out.push_str("</a>");
            if !e.children.is_empty() {
                out.push_str("<ol>");
                items(out, &e.children);
                out.push_str("</ol>");
            }
            out.push_str("</li>\n");
        }
    }
    let mut out = String::new();
    head(&mut out, title, language, None);
    out.push_str("<body><nav epub:type=\"toc\" id=\"toc\"><ol>\n");
    items(&mut out, toc);
    out.push_str("</ol></nav></body></html>\n");
    out
}

fn ncx(toc: &[Entry], uid: &str, title: &str, language: Option<&str>) -> String {
    fn depth(entries: &[Entry]) -> usize {
        entries
            .iter()
            .map(|e| 1 + depth(&e.children))
            .max()
            .unwrap_or(0)
    }
    fn points(
        out: &mut String,
        entries: &[Entry],
        n: &mut usize,
        order: &mut HashMap<String, usize>,
    ) {
        for e in entries {
            *n += 1;
            let next = order.len() + 1;
            let play = *order.entry(e.href.clone()).or_insert(next);
            out.push_str(&format!(
                "<navPoint id=\"np{n}\" playOrder=\"{play}\"><navLabel><text>"
            ));
            tree::escape_text(out, &e.label);
            out.push_str("</text></navLabel><content src=\"");
            tree::escape_attr(out, &e.href);
            out.push_str("\"/>");
            points(out, &e.children, n, order);
            out.push_str("</navPoint>\n");
        }
    }
    let mut out = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
        "<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\""
    ));
    if let Some(language) = language {
        out.push_str(" xml:lang=\"");
        tree::escape_attr(&mut out, language);
        out.push('"');
    }
    out.push_str("><head><meta name=\"dtb:uid\" content=\"");
    tree::escape_attr(&mut out, uid);
    out.push_str(&format!(
        "\"/><meta name=\"dtb:depth\" content=\"{}\"/><meta name=\"dtb:totalPageCount\" content=\"0\"/>",
        depth(toc).max(1)
    ));
    out.push_str("<meta name=\"dtb:maxPageNumber\" content=\"0\"/></head><docTitle><text>");
    tree::escape_text(&mut out, title);
    out.push_str("</text></docTitle><navMap>\n");
    points(&mut out, toc, &mut 0, &mut HashMap::new());
    out.push_str("</navMap></ncx>\n");
    out
}

//! Запись простых файлов MOBI 6 (Mobipocket) для тестов и замеров: текст HTML со сжатием PalmDOC,
//! метаданные в EXTH, картинки — отдельными записями после текста.
//!
//! Подключается в примеры через #[path]; полноценный KF8 не пишет: version 8 даёт только
//! заголовок KF8 (для проверки разбора метаданных).

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

const RECORD_SIZE: usize = 4096;
const NONE: u32 = 0xffff_ffff;

pub struct MobiBook<'a> {
    pub title: &'a str,
    pub authors: &'a [&'a str],
    pub language: Option<&'a str>,
    /// Язык в поле locale заголовка MOBI (25 — русский, 9 — английский).
    pub locale: u8,
    pub publisher: Option<&'a str>,
    pub description: Option<&'a str>,
    pub isbn: Option<&'a str>,
    pub subjects: &'a [&'a str],
    pub published: Option<&'a str>,
    pub html: &'a [u8],
    pub images: &'a [Vec<u8>],
    /// EXTH 201 (обложка) — номер картинки.
    pub cover: Option<u32>,
    /// EXTH 202 (миниатюра) — номер картинки.
    pub thumbnail: Option<u32>,
    /// Тип и создатель базы Palm: BOOKMOBI или TEXtREAd.
    pub kind: &'a [u8; 8],
    /// 0 — без DRM, 2 — Mobipocket DRM.
    pub encryption: u16,
    /// 6 — MOBI 6, 8 — заголовок KF8.
    pub version: u32,
    /// 65001 — UTF-8, 1252 — windows-1252.
    pub encoding: u32,
    pub compress: bool,
}

impl Default for MobiBook<'_> {
    fn default() -> Self {
        Self {
            title: "",
            authors: &[],
            language: None,
            locale: 0,
            publisher: None,
            description: None,
            isbn: None,
            subjects: &[],
            published: None,
            html: b"<html><body><p>Text.</p></body></html>",
            images: &[],
            cover: None,
            thumbnail: None,
            kind: b"BOOKMOBI",
            encryption: 0,
            version: 6,
            encoding: 65001,
            compress: true,
        }
    }
}

fn be16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn be32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn len32(n: usize) -> u32 {
    u32::try_from(n).expect("size fits u32")
}

/// Строка в кодировке книги.
fn encode(text: &str, encoding: u32) -> Vec<u8> {
    if encoding == 65001 {
        text.as_bytes().to_vec()
    } else {
        encoding_rs::WINDOWS_1252.encode(text).0.into_owned()
    }
}

pub fn write(path: &Path, book: &MobiBook<'_>) -> io::Result<()> {
    let chunks: Vec<&[u8]> = book.html.chunks(RECORD_SIZE).collect();
    let text_records: Vec<Vec<u8>> = chunks
        .iter()
        .map(|c| {
            if book.compress {
                compress(c)
            } else {
                c.to_vec()
            }
        })
        .collect();
    let first_image = 1 + text_records.len();
    let mut records = vec![record0(book, text_records.len(), first_image)];
    records.extend(text_records);
    records.extend(book.images.iter().cloned());
    fs::write(path, pdb(book, &records))
}

fn pdb(book: &MobiBook<'_>, records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut name: Vec<u8> = book
        .title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c as u8
            } else {
                b'_'
            }
        })
        .take(31)
        .collect();
    name.resize(32, 0);
    out.extend_from_slice(&name);
    be16(&mut out, 0); // атрибуты
    be16(&mut out, 0); // версия
    be32(&mut out, 0x5A00_0000); // создан
    be32(&mut out, 0x5A00_0000); // изменён
    be32(&mut out, 0);
    be32(&mut out, 0);
    be32(&mut out, 0);
    be32(&mut out, 0);
    out.extend_from_slice(book.kind);
    be32(&mut out, len32(records.len() * 2 - 1));
    be32(&mut out, 0);
    be16(&mut out, u16::try_from(records.len()).expect("records"));
    let mut offset = 78 + records.len() * 8 + 2;
    for (i, record) in records.iter().enumerate() {
        be32(&mut out, len32(offset));
        let id = len32(i * 2);
        out.push(0);
        out.extend_from_slice(&id.to_be_bytes()[1..]);
        offset += record.len();
    }
    out.extend_from_slice(&[0, 0]);
    for record in records {
        out.extend_from_slice(record);
    }
    out
}

fn record0(book: &MobiBook<'_>, text_records: usize, first_image: usize) -> Vec<u8> {
    let mut r = Vec::new();
    // PalmDOC
    be16(&mut r, if book.compress { 2 } else { 1 });
    be16(&mut r, 0);
    be32(&mut r, len32(book.html.len()));
    be16(&mut r, u16::try_from(text_records).expect("records"));
    be16(&mut r, u16::try_from(RECORD_SIZE).expect("size"));
    be16(&mut r, book.encryption);
    be16(&mut r, 0);
    if book.kind != b"BOOKMOBI" {
        return r;
    }
    // MOBI: заголовок 232 байта (до смещения 248 в записи).
    let header_start = r.len();
    r.extend_from_slice(b"MOBI");
    be32(&mut r, 232);
    be32(&mut r, 2); // книга
    be32(&mut r, book.encoding);
    be32(&mut r, 0x1234_5678); // uid
    be32(&mut r, book.version);
    for _ in 0..10 {
        be32(&mut r, NONE); // индексы словаря
    }
    be32(&mut r, len32(first_image)); // первая запись не текста (@80)
    let name_fields = r.len();
    be32(&mut r, 0); // смещение полного названия (@84), заполняется ниже
    be32(&mut r, 0); // длина (@88)
    be32(&mut r, u32::from(book.locale)); // locale (@92)
    be32(&mut r, 0);
    be32(&mut r, 0);
    be32(&mut r, book.version); // min version (@104)
    be32(
        &mut r,
        if book.images.is_empty() {
            NONE
        } else {
            len32(first_image)
        },
    ); // @108
    be32(&mut r, 0); // huffman (@112)
    be32(&mut r, 0);
    be32(&mut r, 0);
    be32(&mut r, 0);
    be32(&mut r, 0x50); // EXTH есть (@128)
    r.extend_from_slice(&[0; 32]);
    be32(&mut r, NONE); // @164
    be32(&mut r, NONE); // DRM offset
    be32(&mut r, 0);
    be32(&mut r, 0);
    be32(&mut r, 0);
    r.extend_from_slice(&[0; 8]);
    be16(&mut r, 1); // первая запись текста (@192)
    be16(&mut r, u16::try_from(text_records).expect("records"));
    be32(&mut r, 1);
    be32(&mut r, NONE); // FCIS
    be32(&mut r, 1);
    be32(&mut r, NONE); // FLIS
    be32(&mut r, 1);
    r.extend_from_slice(&[0; 8]);
    be32(&mut r, NONE);
    be32(&mut r, 0);
    be32(&mut r, NONE);
    be32(&mut r, 0);
    be32(&mut r, 0); // дополнительные байты записей текста (@240)
    be32(&mut r, NONE); // INDX (@244)
    debug_assert_eq!(r.len() - header_start, 232);

    r.extend(exth(book));
    let name_offset = r.len();
    let name = encode(book.title, book.encoding);
    r[name_fields..name_fields + 4].copy_from_slice(&len32(name_offset).to_be_bytes());
    r[name_fields + 4..name_fields + 8].copy_from_slice(&len32(name.len()).to_be_bytes());
    r.extend_from_slice(&name);
    r.extend_from_slice(&[0, 0]);
    while r.len() % 4 != 0 {
        r.push(0);
    }
    r
}

fn exth(book: &MobiBook<'_>) -> Vec<u8> {
    let mut items: Vec<(u32, Vec<u8>)> = Vec::new();
    let text = |s: &str| encode(s, book.encoding);
    for author in book.authors {
        items.push((100, text(author)));
    }
    if let Some(v) = book.publisher {
        items.push((101, text(v)));
    }
    if let Some(v) = book.description {
        items.push((103, text(v)));
    }
    if let Some(v) = book.isbn {
        items.push((104, text(v)));
    }
    for subject in book.subjects {
        items.push((105, text(subject)));
    }
    if let Some(v) = book.published {
        items.push((106, text(v)));
    }
    if let Some(i) = book.cover {
        items.push((201, i.to_be_bytes().to_vec()));
    }
    if let Some(i) = book.thumbnail {
        items.push((202, i.to_be_bytes().to_vec()));
    }
    items.push((503, text(book.title)));
    if let Some(v) = book.language {
        items.push((524, text(v)));
    }
    let mut body = Vec::new();
    for (kind, data) in &items {
        be32(&mut body, *kind);
        be32(&mut body, len32(data.len() + 8));
        body.extend_from_slice(data);
    }
    let padding = (4 - (12 + body.len()) % 4) % 4;
    let mut out = b"EXTH".to_vec();
    be32(&mut out, len32(12 + body.len() + padding));
    be32(&mut out, len32(items.len()));
    out.extend(body);
    out.extend(std::iter::repeat_n(0, padding));
    out
}

/// Сжатие PalmDOC (LZ77 с окном 2047 байтов и совпадениями 3–10 байтов, пары «пробел + знак»).
pub fn compress(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut last: HashMap<[u8; 3], Vec<usize>> = HashMap::new();
    let mut i = 0;
    while i < data.len() {
        let mut best = (0usize, 0usize);
        if i + 3 <= data.len() {
            let key = [data[i], data[i + 1], data[i + 2]];
            if let Some(starts) = last.get(&key) {
                for &start in starts.iter().rev() {
                    let distance = i - start;
                    if distance > 2047 {
                        break;
                    }
                    let mut len = 0;
                    while len < 10 && i + len < data.len() && data[start + len] == data[i + len] {
                        len += 1;
                    }
                    if len > best.1 {
                        best = (distance, len);
                        if len == 10 {
                            break;
                        }
                    }
                }
            }
        }
        let step = if best.1 >= 3 {
            let pair = 0x8000
                | (u16::try_from(best.0).expect("distance") << 3)
                | u16::try_from(best.1 - 3).expect("len");
            out.extend_from_slice(&pair.to_be_bytes());
            best.1
        } else if data[i] == b' ' && i + 1 < data.len() && (0x40..0x80).contains(&data[i + 1]) {
            out.push(data[i + 1] ^ 0x80);
            2
        } else if data[i] == 0 || (0x09..0x80).contains(&data[i]) {
            out.push(data[i]);
            1
        } else {
            let mut run = Vec::new();
            let mut j = i;
            while j < data.len() && run.len() < 8 && (data[j] >= 0x80 || (1..=8).contains(&data[j]))
            {
                run.push(data[j]);
                j += 1;
            }
            out.push(u8::try_from(run.len()).expect("run"));
            out.extend(run);
            j - i
        };
        for k in i..i + step {
            if k + 3 <= data.len() {
                last.entry([data[k], data[k + 1], data[k + 2]])
                    .or_default()
                    .push(k);
            }
        }
        i += step;
    }
    out
}

/// Распаковка PalmDOC — для проверки compress.
#[allow(dead_code)]
pub fn decompress(data: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        i += 1;
        match b {
            0 | 0x09..=0x7f => out.push(b),
            1..=8 => {
                out.extend_from_slice(&data[i..i + usize::from(b)]);
                i += usize::from(b);
            }
            0x80..=0xbf => {
                let pair = (u16::from(b) << 8) | u16::from(data[i]);
                i += 1;
                let distance = usize::from((pair & 0x3fff) >> 3);
                let len = usize::from(pair & 7) + 3;
                for _ in 0..len {
                    out.push(out[out.len() - distance]);
                }
            }
            _ => {
                out.push(b' ');
                out.push(b ^ 0x80);
            }
        }
    }
    out
}

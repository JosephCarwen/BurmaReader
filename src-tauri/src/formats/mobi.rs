//! MOBI, AZW3, AZW и PRC (Mobipocket и Kindle без DRM): метаданные из заголовков MOBI и EXTH,
//! обложка — запись-картинка, на которую указывает EXTH 201 (иначе миниатюра, EXTH 202).
//!
//! Файл — база Palm (PDB): заголовок, таблица смещений записей и записи. В записи 0 — заголовки
//! PalmDOC и MOBI, за ними EXTH. Читаются только заголовки и запись обложки, текст книги — нет
//! (его в читалке разбирает foliate-js, vendor/foliate-js/mobi.js).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::{Author, BookMeta, MAX_COVER_BYTES, ParsedBook, parse_date, parse_isbn};
use crate::error::{Error, Result};
use crate::library::sort::author_sort;
use crate::text;

const PDB_HEADER_LEN: usize = 78;
/// Запись с заголовками больше этого не бывает (EXTH обычно — несколько КБ).
const MAX_HEADER_RECORD: u64 = 1 << 20;
/// «Нет записи» в полях заголовка MOBI и EXTH.
const NONE: u32 = 0xffff_ffff;

/// Записи EXTH, которые нужны библиотеке.
mod exth {
    pub const AUTHOR: u32 = 100;
    pub const PUBLISHER: u32 = 101;
    pub const DESCRIPTION: u32 = 103;
    pub const ISBN: u32 = 104;
    pub const SUBJECT: u32 = 105;
    pub const PUBLISHED: u32 = 106;
    pub const COVER: u32 = 201;
    pub const THUMBNAIL: u32 = 202;
    pub const TITLE: u32 = 503;
    pub const LANGUAGE: u32 = 524;
}

pub fn parse(path: &Path) -> Result<ParsedBook> {
    let mut file = File::open(path)?;
    let pdb = Pdb::open(&mut file)?;
    match &pdb.kind {
        b"BOOKMOBI" => {}
        // Простой текст Palm (TEXtREAd) читалка не открывает.
        b"TEXtREAd" => return Err(Error::UnsupportedFormat),
        _ => return Err(Error::InvalidBook("not a MOBI file".into())),
    }
    let record0 = pdb.record(&mut file, 0, MAX_HEADER_RECORD)?;
    let header = Header::parse(&record0)?;
    if header.encryption != 0 {
        return Err(Error::Drm);
    }
    let meta = header.meta(&pdb.name);
    let cover = header
        .cover_record()
        .and_then(|index| pdb.record(&mut file, index, MAX_COVER_BYTES).ok())
        .filter(|bytes| is_image(bytes));
    Ok(ParsedBook { meta, cover })
}

/// Заголовок базы Palm: имя, тип и создатель, смещения записей.
struct Pdb {
    name: Vec<u8>,
    kind: [u8; 8],
    offsets: Vec<u64>,
    len: u64,
}

impl Pdb {
    fn open(file: &mut File) -> Result<Self> {
        let len = file.metadata()?.len();
        let mut head = [0u8; PDB_HEADER_LEN];
        file.read_exact(&mut head)
            .map_err(|_| Error::InvalidBook("file is too short".into()))?;
        let name_end = head[..32].iter().position(|&b| b == 0).unwrap_or(32);
        let mut kind = [0u8; 8];
        kind.copy_from_slice(&head[60..68]);
        let count = usize::from(u16::from_be_bytes([head[76], head[77]]));
        let mut table = vec![0u8; count * 8];
        file.read_exact(&mut table)
            .map_err(|_| Error::InvalidBook("truncated record table".into()))?;
        let offsets = table
            .chunks_exact(8)
            .map(|c| u64::from(u32::from_be_bytes([c[0], c[1], c[2], c[3]])))
            .collect();
        Ok(Self {
            name: head[..name_end].to_vec(),
            kind,
            offsets,
            len,
        })
    }

    /// Запись целиком (не больше limit байтов).
    fn record(&self, file: &mut File, index: usize, limit: u64) -> Result<Vec<u8>> {
        let start = *self
            .offsets
            .get(index)
            .ok_or_else(|| Error::InvalidBook(format!("no record {index}")))?;
        let end = self.offsets.get(index + 1).copied().unwrap_or(self.len);
        if end < start || end > self.len {
            return Err(Error::InvalidBook(format!("bad record {index}")));
        }
        if end - start > limit {
            return Err(Error::InvalidBook(format!("record {index} is too large")));
        }
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = vec![0u8; usize::try_from(end - start).unwrap_or(0)];
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}

/// Заголовки PalmDOC и MOBI и записи EXTH из записи 0.
#[derive(Debug, Default)]
struct Header {
    encryption: u16,
    /// Кодировка текста: 65001 — UTF-8, 1252 — windows-1252.
    encoding: u32,
    full_name: Vec<u8>,
    locale_language: u8,
    /// Номер первой записи с картинкой: от неё считаются EXTH 201 и 202.
    first_image: u32,
    exth: Vec<(u32, Vec<u8>)>,
}

fn u16_at(buf: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(buf.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(buf: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(buf.get(at..at + 4)?.try_into().ok()?))
}

impl Header {
    fn parse(record: &[u8]) -> Result<Self> {
        let bad = || Error::InvalidBook("bad MOBI header".into());
        if record.get(16..20) != Some(b"MOBI".as_slice()) {
            return Err(Error::InvalidBook("no MOBI header".into()));
        }
        let header_len = u32_at(record, 20).ok_or_else(bad)? as usize;
        let mut header = Self {
            encryption: u16_at(record, 12).ok_or_else(bad)?,
            encoding: u32_at(record, 28).unwrap_or(1252),
            ..Self::default()
        };
        // Поля дальше есть не во всех версиях заголовка: смотрим, докуда он доходит.
        let has = |offset: usize| 16 + header_len >= offset + 4 && record.len() >= offset + 4;
        if has(88) {
            let start = u32_at(record, 84).unwrap_or(0) as usize;
            let len = u32_at(record, 88).unwrap_or(0) as usize;
            if let Some(name) = record.get(start..start.saturating_add(len)) {
                header.full_name = name.to_vec();
            }
        }
        if has(92) {
            header.locale_language = record[95];
        }
        header.first_image = if has(108) {
            u32_at(record, 108).unwrap_or(NONE)
        } else {
            NONE
        };
        let exth_flags = if has(128) {
            u32_at(record, 128).unwrap_or(0)
        } else {
            0
        };
        if exth_flags & 0x40 != 0 {
            header.exth = parse_exth(record.get(16 + header_len..).unwrap_or_default());
        }
        Ok(header)
    }

    fn decode(&self, bytes: &[u8]) -> String {
        let encoding = if self.encoding == 65001 {
            encoding_rs::UTF_8
        } else {
            encoding_rs::WINDOWS_1252
        };
        let text = encoding.decode_without_bom_handling(bytes).0;
        text.trim_end_matches('\0').to_string()
    }

    fn strings(&self, kind: u32) -> impl Iterator<Item = String> + '_ {
        self.exth
            .iter()
            .filter(move |(k, _)| *k == kind)
            .map(|(_, v)| text::decode_entities(&self.decode(v)).into_owned())
    }

    fn string(&self, kind: u32) -> Option<String> {
        self.strings(kind).find_map(|s| text::non_empty(&s))
    }

    fn number(&self, kind: u32) -> Option<u32> {
        self.exth
            .iter()
            .find(|(k, _)| *k == kind)
            .and_then(|(_, v)| u32_at(v, 0))
            .filter(|&n| n != NONE)
    }

    /// Номер записи обложки: EXTH 201, иначе миниатюра (EXTH 202).
    fn cover_record(&self) -> Option<usize> {
        if self.first_image == NONE {
            return None;
        }
        let offset = self
            .number(exth::COVER)
            .or_else(|| self.number(exth::THUMBNAIL))?;
        usize::try_from(self.first_image.checked_add(offset)?).ok()
    }

    fn meta(&self, pdb_name: &[u8]) -> BookMeta {
        let title = self
            .string(exth::TITLE)
            .or_else(|| text::non_empty(&self.decode(&self.full_name)))
            .or_else(|| text::non_empty(&self.decode(pdb_name).replace('_', " ")));
        let authors = self
            .strings(exth::AUTHOR)
            .flat_map(|value| {
                value
                    .split(['&', ';'])
                    .filter_map(text::non_empty)
                    .collect::<Vec<_>>()
            })
            .map(author)
            .collect();
        let tags = self
            .strings(exth::SUBJECT)
            .flat_map(|value| {
                value
                    .split(';')
                    .filter_map(text::non_empty)
                    .collect::<Vec<_>>()
            })
            .collect();
        let language = self
            .string(exth::LANGUAGE)
            .or_else(|| language_code(self.locale_language).map(str::to_string));
        BookMeta {
            title,
            authors,
            tags,
            description: self
                .string(exth::DESCRIPTION)
                .map(|d| text::html_to_text(&d))
                .filter(|d| !d.is_empty()),
            publisher: self.string(exth::PUBLISHER),
            language,
            published: self.string(exth::PUBLISHED).and_then(|d| parse_date(&d)),
            isbn: self.strings(exth::ISBN).find_map(|v| parse_isbn(&v, true)),
            ..BookMeta::default()
        }
    }
}

/// Записи EXTH: тип и данные.
fn parse_exth(buf: &[u8]) -> Vec<(u32, Vec<u8>)> {
    let mut records = Vec::new();
    if buf.get(..4) != Some(b"EXTH".as_slice()) {
        return records;
    }
    let count = u32_at(buf, 8).unwrap_or(0);
    let mut at = 12usize;
    for _ in 0..count {
        let (Some(kind), Some(len)) = (u32_at(buf, at), u32_at(buf, at + 4)) else {
            break;
        };
        let len = len as usize;
        let Some(data) = buf.get(at + 8..at.saturating_add(len)) else {
            break;
        };
        if len < 8 {
            break;
        }
        records.push((kind, data.to_vec()));
        at += len;
    }
    records
}

/// «Фамилия, Имя» (так пишут некоторые программы) → «Имя Фамилия» с ключом сортировки.
fn author(name: String) -> Author {
    if let Some((last, given)) = name.split_once(',') {
        let (last, given) = (last.trim(), given.trim());
        if !last.is_empty() && !given.is_empty() && !given.contains(',') {
            return Author {
                name: format!("{given} {last}"),
                sort: Some(format!("{last}, {given}")),
            };
        }
    }
    let sort = author_sort(&name);
    Author {
        name,
        sort: Some(sort),
    }
}

/// Язык книги из поля locale заголовка MOBI (коды Windows LANGID, только основные языки).
fn language_code(id: u8) -> Option<&'static str> {
    Some(match id {
        1 => "ar",
        2 => "bg",
        3 => "ca",
        4 => "zh",
        5 => "cs",
        6 => "da",
        7 => "de",
        8 => "el",
        9 => "en",
        10 => "es",
        11 => "fi",
        12 => "fr",
        13 => "he",
        14 => "hu",
        15 => "is",
        16 => "it",
        17 => "ja",
        18 => "ko",
        19 => "nl",
        20 => "no",
        21 => "pl",
        22 => "pt",
        24 => "ro",
        25 => "ru",
        26 => "hr",
        27 => "sk",
        28 => "sq",
        29 => "sv",
        30 => "th",
        31 => "tr",
        33 => "id",
        34 => "uk",
        35 => "be",
        36 => "sl",
        37 => "et",
        38 => "lv",
        39 => "lt",
        41 => "fa",
        42 => "vi",
        43 => "hy",
        44 => "az",
        55 => "ka",
        57 => "hi",
        63 => "kk",
        67 => "uz",
        68 => "tt",
        _ => return None,
    })
}

/// Картинка ли это (JPEG, PNG, GIF, BMP): записи шрифтов и служебные — нет.
fn is_image(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0xd8, 0xff])
        || bytes.starts_with(b"\x89PNG")
        || bytes.starts_with(b"GIF8")
        || bytes.starts_with(b"BM")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverses_last_first_authors() {
        let a = author("Austen, Jane".into());
        assert_eq!(a.name, "Jane Austen");
        assert_eq!(a.sort.as_deref(), Some("Austen, Jane"));
        let b = author("Лев Толстой".into());
        assert_eq!(b.name, "Лев Толстой");
    }

    #[test]
    fn reads_exth_records() {
        let mut buf = b"EXTH".to_vec();
        buf.extend(28u32.to_be_bytes());
        buf.extend(2u32.to_be_bytes());
        buf.extend(100u32.to_be_bytes());
        buf.extend(11u32.to_be_bytes());
        buf.extend(b"Ann");
        buf.extend(201u32.to_be_bytes());
        buf.extend(12u32.to_be_bytes());
        buf.extend(3u32.to_be_bytes());
        let records = parse_exth(&buf);
        assert_eq!(
            records,
            vec![(100, b"Ann".to_vec()), (201, vec![0, 0, 0, 3])]
        );
        // Обрезанная запись не читается за пределами буфера.
        assert_eq!(parse_exth(&buf[..20]), vec![]);
    }
}

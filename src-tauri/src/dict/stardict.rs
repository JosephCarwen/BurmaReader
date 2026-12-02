//! StarDict: .ifo (описание), .idx или .idx.gz (слово → место статьи), .syn (синонимы),
//! .dict или .dict.dz (статьи). Статья — поля по типам из sametypesequence или с типом перед каждым
//! полем: строчные типы — текст до нуля, заглавные — 4 байта длины и данные.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::{Error, Result};

use super::dictzip;
use super::html;
use super::{AddWord, IndexProgress, Indexed};

const IFO_MAGIC: &str = "StarDict's dict ifo file";
/// Слово в .idx длиннее — файл испорчен.
const MAX_WORD: usize = 256;

#[derive(Debug, Clone, Default)]
pub struct Ifo {
    pub bookname: String,
    pub wordcount: u64,
    pub synwordcount: u64,
    pub offset_bits: u32,
    pub sametypesequence: String,
    pub description: String,
}

pub fn read_ifo(path: &Path) -> Result<Ifo> {
    let text = fs::read(path)?;
    let text = String::from_utf8_lossy(&text);
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some(IFO_MAGIC) {
        return Err(Error::InvalidInput("not a StarDict .ifo".into()));
    }
    let mut ifo = Ifo {
        offset_bits: 32,
        ..Ifo::default()
    };
    for line in lines {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "bookname" => ifo.bookname = value.to_string(),
            "wordcount" => ifo.wordcount = value.parse().unwrap_or(0),
            "synwordcount" => ifo.synwordcount = value.parse().unwrap_or(0),
            "idxoffsetbits" => ifo.offset_bits = if value == "64" { 64 } else { 32 },
            "sametypesequence" => ifo.sametypesequence = value.to_string(),
            "description" => ifo.description = value.to_string(),
            _ => {}
        }
    }
    Ok(ifo)
}

/// Файл рядом с .ifo с тем же именем и другим расширением (без учёта регистра расширения).
fn sibling(ifo: &Path, exts: &[&str]) -> Option<PathBuf> {
    let stem = ifo.file_name()?.to_string_lossy();
    let stem = &stem[..stem.len().checked_sub(4)?];
    let dir = ifo.parent()?;
    for ext in exts {
        let path = dir.join(format!("{stem}{ext}"));
        if path.is_file() {
            return Some(path);
        }
        let upper = dir.join(format!("{stem}{}", ext.to_uppercase()));
        if upper.is_file() {
            return Some(upper);
        }
    }
    None
}

pub fn index_file(ifo: &Path) -> Option<PathBuf> {
    sibling(ifo, &[".idx", ".idx.gz", ".idx.dz"])
}

pub fn data_file(ifo: &Path) -> Option<PathBuf> {
    sibling(ifo, &[".dict.dz", ".dict"])
}

fn syn_file(ifo: &Path) -> Option<PathBuf> {
    sibling(ifo, &[".syn", ".syn.dz", ".syn.gz"])
}

/// Все файлы словаря (по ним видно, что словарь изменился).
pub fn files(ifo: &Path) -> Vec<PathBuf> {
    std::iter::once(Some(ifo.to_path_buf()))
        .chain([index_file(ifo), data_file(ifo), syn_file(ifo)])
        .flatten()
        .collect()
}

/// Читает .idx и .syn, отдаёт слова в `add`.
pub fn index(
    ifo_path: &Path,
    add: &mut AddWord,
    progress: &mut IndexProgress,
    cancel: &AtomicBool,
) -> Result<Indexed> {
    let ifo = read_ifo(ifo_path)?;
    let idx_path =
        index_file(ifo_path).ok_or_else(|| Error::InvalidInput("no .idx file".into()))?;
    let total = fs::metadata(&idx_path)?.len().max(1);
    let mut idx = Vec::new();
    dictzip::stream(&idx_path)?.read_to_end(&mut idx)?;
    let offset_len = if ifo.offset_bits == 64 { 8 } else { 4 };
    let syn_path = syn_file(ifo_path);
    // Начала записей .idx по номеру слова: на номера ссылается .syn.
    let mut starts: Vec<usize> = Vec::new();
    let mut at = 0;
    let mut next_report = 0;
    while at < idx.len() {
        if at >= next_report {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            progress(at as u64, idx.len() as u64);
            next_report = at + 256 * 1024;
        }
        let (word, offset, size, next) = idx_entry(&idx, at, offset_len)?;
        if word.len() <= MAX_WORD {
            add(&String::from_utf8_lossy(word), None, offset, size)?;
        }
        if syn_path.is_some() {
            starts.push(at);
        }
        at = next;
    }
    if let Some(syn_path) = syn_path {
        let mut syn = Vec::new();
        dictzip::stream(&syn_path)?.read_to_end(&mut syn)?;
        let mut at = 0;
        while at < syn.len() {
            let Some(end) = syn[at..].iter().position(|&b| b == 0).map(|p| at + p) else {
                break;
            };
            let Some(number) = syn.get(end + 1..end + 5) else {
                break;
            };
            let number = u32::from_be_bytes(number.try_into().expect("4 байта")) as usize;
            if let Some(&start) = starts.get(number)
                && end - at <= MAX_WORD
            {
                let (main, offset, size, _) = idx_entry(&idx, start, offset_len)?;
                let word = String::from_utf8_lossy(&syn[at..end]);
                add(&word, Some(&String::from_utf8_lossy(main)), offset, size)?;
            }
            at = end + 5;
        }
    }
    progress(total, total);
    Ok(Indexed {
        name: if ifo.bookname.is_empty() {
            stem_name(ifo_path)
        } else {
            ifo.bookname
        },
        lang_from: None,
        lang_to: None,
        entries: ifo.wordcount,
        format: ifo.sametypesequence,
    })
}

/// Запись .idx с места `at`: слово, начало и длина статьи, начало следующей записи.
fn idx_entry(idx: &[u8], at: usize, offset_len: usize) -> Result<(&[u8], u64, u64, usize)> {
    let truncated = || Error::InvalidInput("truncated .idx".into());
    let end = idx[at..]
        .iter()
        .position(|&b| b == 0)
        .map(|p| at + p)
        .ok_or_else(truncated)?;
    let fields = idx
        .get(end + 1..end + 1 + offset_len + 4)
        .ok_or_else(truncated)?;
    let offset = if offset_len == 8 {
        u64::from_be_bytes(fields[..8].try_into().expect("8 байт"))
    } else {
        u32::from_be_bytes(fields[..4].try_into().expect("4 байта")) as u64
    };
    let size = u32::from_be_bytes(fields[offset_len..].try_into().expect("4 байта")) as u64;
    Ok((&idx[at..end], offset, size, end + 1 + offset_len + 4))
}

fn stem_name(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Статья → HTML. `types` — sametypesequence (пусто — тип записан перед каждым полем).
pub fn article_html(data: &[u8], types: &str) -> String {
    let mut out = String::new();
    let mut at = 0;
    let types: Vec<u8> = types.bytes().collect();
    let mut field = 0;
    while at < data.len() {
        // Тип поля: из sametypesequence или первый байт поля.
        let kind = if types.is_empty() {
            let kind = data[at];
            at += 1;
            kind
        } else if field < types.len() {
            types[field]
        } else {
            break;
        };
        let last = !types.is_empty() && field + 1 == types.len();
        field += 1;
        let body: &[u8] = if kind.is_ascii_uppercase() {
            if last {
                let body = &data[at..];
                at = data.len();
                body
            } else {
                let Some(len) = data.get(at..at + 4) else {
                    break;
                };
                let len = u32::from_be_bytes(len.try_into().expect("4 байта")) as usize;
                let body = data
                    .get(at + 4..at + 4 + len)
                    .unwrap_or(&data[(at + 4).min(data.len())..]);
                at = (at + 4 + len).min(data.len());
                body
            }
        } else {
            let end = if last {
                data.len()
            } else {
                data[at..]
                    .iter()
                    .position(|&b| b == 0)
                    .map_or(data.len(), |p| at + p)
            };
            let body = &data[at..end];
            at = (end + 1).min(data.len());
            body
        };
        let text = String::from_utf8_lossy(body);
        let text = text.trim_end_matches('\0');
        match kind {
            b'h' | b'g' => {
                out.push_str("<div>");
                // HTML и Pango очищает читалка; здесь только переводы строк Pango.
                if kind == b'g' {
                    out.push_str(&text.replace('\n', "<br>"));
                } else {
                    out.push_str(text);
                }
                out.push_str("</div>");
            }
            b'x' => {
                out.push_str("<div>");
                html::xdxf(text, &mut out);
                out.push_str("</div>");
            }
            b't' => {
                out.push_str("<div class=\"t\">[");
                html::escape_into(text, &mut out);
                out.push_str("]</div>");
            }
            b'm' | b'l' | b'y' | b'k' => {
                out.push_str("<div>");
                html::text_with_breaks(text, &mut out);
                out.push_str("</div>");
            }
            // Звук, картинки, ссылки на файлы и данные WordNet в первой версии не показываются.
            _ => {}
        }
    }
    out
}

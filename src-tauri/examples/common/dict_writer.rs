//! Пишет словари StarDict и Lingvo DSL: тестовые (make_fixtures) и большие для замеров (bench_dict).

#![allow(dead_code)]

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use flate2::write::GzEncoder;
use flate2::{Compress, Compression, Crc, FlushCompress, Status};

/// Статья StarDict: заголовок, синонимы (.syn) и данные статьи.
pub struct StarEntry {
    pub word: String,
    pub synonyms: Vec<String>,
    pub data: Vec<u8>,
}

impl StarEntry {
    pub fn new(word: &str, data: &str) -> Self {
        Self {
            word: word.to_string(),
            synonyms: Vec::new(),
            data: data.as_bytes().to_vec(),
        }
    }

    pub fn with_synonyms(mut self, synonyms: &[&str]) -> Self {
        self.synonyms = synonyms.iter().map(|s| s.to_string()).collect();
        self
    }
}

/// Порядок слов StarDict: без учёта регистра ASCII, при равенстве — по байтам.
fn stardict_order(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_ascii_lowercase()
        .cmp(&b.to_ascii_lowercase())
        .then_with(|| a.cmp(b))
}

/// Словарь StarDict в `dir`: `stem`.ifo, .idx, .syn (если есть синонимы) и .dict или .dict.dz
/// (dictzip с кусками по `chunk` байт).
pub fn write_stardict(
    dir: &Path,
    stem: &str,
    bookname: &str,
    types: &str,
    mut entries: Vec<StarEntry>,
    chunk: Option<usize>,
) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    entries.sort_by(|a, b| stardict_order(&a.word, &b.word));
    let mut data = Vec::new();
    let mut idx = Vec::new();
    let mut syn: Vec<(String, u32)> = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        let offset = data.len() as u32;
        data.extend_from_slice(&entry.data);
        idx.extend_from_slice(entry.word.as_bytes());
        idx.push(0);
        idx.extend_from_slice(&offset.to_be_bytes());
        idx.extend_from_slice(&(entry.data.len() as u32).to_be_bytes());
        for synonym in &entry.synonyms {
            syn.push((synonym.clone(), i as u32));
        }
    }
    syn.sort_by(|a, b| stardict_order(&a.0, &b.0));
    let mut ifo = format!(
        "StarDict's dict ifo file\nversion=2.4.2\nbookname={bookname}\nwordcount={}\nidxfilesize={}\n",
        entries.len(),
        idx.len()
    );
    if !syn.is_empty() {
        ifo.push_str(&format!("synwordcount={}\n", syn.len()));
    }
    if !types.is_empty() {
        ifo.push_str(&format!("sametypesequence={types}\n"));
    }
    fs::write(dir.join(format!("{stem}.ifo")), ifo)?;
    fs::write(dir.join(format!("{stem}.idx")), idx)?;
    if !syn.is_empty() {
        let mut bytes = Vec::new();
        for (word, index) in &syn {
            bytes.extend_from_slice(word.as_bytes());
            bytes.push(0);
            bytes.extend_from_slice(&index.to_be_bytes());
        }
        fs::write(dir.join(format!("{stem}.syn")), bytes)?;
    }
    match chunk {
        Some(chunk) => fs::write(
            dir.join(format!("{stem}.dict.dz")),
            dictzip(&data, chunk, &format!("{stem}.dict"))?,
        ),
        None => fs::write(dir.join(format!("{stem}.dict")), data),
    }
}

/// dictzip: gzip, сжатый кусками по `chunk` байт (каждый распаковывается отдельно),
/// с таблицей размеров кусков в поле RA заголовка.
pub fn dictzip(data: &[u8], chunk: usize, name: &str) -> io::Result<Vec<u8>> {
    assert!(chunk > 0 && chunk <= 0xFFFF, "длина куска — u16");
    let mut compress = Compress::new(Compression::best(), false);
    let mut body: Vec<u8> = Vec::new();
    let mut sizes: Vec<u16> = Vec::new();
    let pieces: Vec<&[u8]> = if data.is_empty() {
        vec![&[][..]]
    } else {
        data.chunks(chunk).collect()
    };
    for (i, piece) in pieces.iter().enumerate() {
        let last = i + 1 == pieces.len();
        let flush = if last {
            FlushCompress::Finish
        } else {
            FlushCompress::Full
        };
        let before = body.len();
        let mut input: &[u8] = piece;
        loop {
            body.reserve(input.len() + 4096);
            let read_before = compress.total_in();
            let status = compress
                .compress_vec(input, &mut body, flush)
                .map_err(io::Error::other)?;
            input = &input[(compress.total_in() - read_before) as usize..];
            let done = if last {
                status == Status::StreamEnd
            } else {
                input.is_empty() && body.len() < body.capacity()
            };
            if done {
                break;
            }
        }
        let size = body.len() - before;
        sizes.push(u16::try_from(size).map_err(io::Error::other)?);
    }
    let mut out = vec![0x1f, 0x8b, 8, 4 | 8, 0, 0, 0, 0, 2, 255];
    let ra_len = 6 + 2 * sizes.len();
    out.extend_from_slice(
        &u16::try_from(4 + ra_len)
            .map_err(io::Error::other)?
            .to_le_bytes(),
    );
    out.extend_from_slice(b"RA");
    out.extend_from_slice(&(ra_len as u16).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(chunk as u16).to_le_bytes());
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    for size in &sizes {
        out.extend_from_slice(&size.to_le_bytes());
    }
    out.extend_from_slice(name.as_bytes());
    out.push(0);
    out.extend_from_slice(&body);
    let mut crc = Crc::new();
    crc.update(data);
    out.extend_from_slice(&crc.sum().to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    Ok(out)
}

/// Обычный gzip (без таблицы кусков).
pub fn gzip(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data)?;
    encoder.finish()
}

/// Текст DSL в UTF-16LE с BOM, как пишет Lingvo.
pub fn utf16le(text: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

//! Сжатые файлы словарей. dictzip (.dz) — gzip, сжатый кусками, с таблицей кусков в заголовке:
//! каждый кусок распаковывается отдельно, поэтому статья читается без распаковки всего файла.
//! Обычный gzip без таблицы при индексации распаковывается в кэш (`unpack`).

use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use flate2::read::MultiGzDecoder;
use flate2::{Decompress, FlushDecompress};

use crate::error::{Error, Result};

const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];
const FHCRC: u8 = 2;
const FEXTRA: u8 = 4;
const FNAME: u8 = 8;
const FCOMMENT: u8 = 16;
/// Статья длиннее — ошибка в индексе, а не статья.
const MAX_ARTICLE: u64 = 8 * 1024 * 1024;

/// Таблица кусков dictzip: длина куска без сжатия и начала кусков в файле (последний — конец данных).
#[derive(Debug, Clone)]
pub struct Chunks {
    pub chunk_len: u64,
    pub offsets: Vec<u64>,
}

/// Файл с данными словаря: обычный или dictzip.
pub enum DataFile {
    Plain(File),
    Chunked(Dictzip),
}

impl DataFile {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let mut magic = [0u8; 2];
        let n = read_full(&mut file, &mut magic)?;
        if n == 2 && magic == GZIP_MAGIC {
            file.seek(SeekFrom::Start(0))?;
            let chunks = read_header(&mut BufReader::new(&mut file))?
                .ok_or_else(|| Error::InvalidInput("gzip without dictzip chunks".into()))?;
            return Ok(Self::Chunked(Dictzip {
                file,
                chunks,
                cache: None,
            }));
        }
        Ok(Self::Plain(file))
    }

    /// Байты данных с места `pos` (в несжатых данных), не больше `len`.
    pub fn read_at(&mut self, pos: u64, len: u64) -> Result<Vec<u8>> {
        let len = usize::try_from(len.min(MAX_ARTICLE)).unwrap_or(0);
        match self {
            Self::Plain(file) => {
                file.seek(SeekFrom::Start(pos))?;
                let mut buf = vec![0; len];
                let n = read_full(file, &mut buf)?;
                buf.truncate(n);
                Ok(buf)
            }
            Self::Chunked(dz) => dz.read_at(pos, len),
        }
    }
}

pub struct Dictzip {
    file: File,
    chunks: Chunks,
    /// Последний распакованный кусок: соседние статьи часто в одном куске.
    cache: Option<(usize, Vec<u8>)>,
}

impl Dictzip {
    fn read_at(&mut self, pos: u64, len: usize) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(len);
        let mut at = pos;
        let chunk_len = self.chunks.chunk_len;
        while out.len() < len {
            let index = usize::try_from(at / chunk_len).unwrap_or(usize::MAX);
            if index + 1 >= self.chunks.offsets.len() {
                break;
            }
            let chunk = self.chunk(index)?;
            let start = (at - index as u64 * chunk_len) as usize;
            if start >= chunk.len() {
                break;
            }
            let take = (chunk.len() - start).min(len - out.len());
            out.extend_from_slice(&chunk[start..start + take]);
            at += take as u64;
        }
        Ok(out)
    }

    fn chunk(&mut self, index: usize) -> Result<&[u8]> {
        if self.cache.as_ref().is_none_or(|(i, _)| *i != index) {
            let (from, to) = (self.chunks.offsets[index], self.chunks.offsets[index + 1]);
            let mut packed = vec![0; usize::try_from(to.saturating_sub(from)).unwrap_or(0)];
            self.file.seek(SeekFrom::Start(from))?;
            self.file.read_exact(&mut packed)?;
            let mut out = vec![0; self.chunks.chunk_len as usize];
            let mut inflate = Decompress::new(false);
            inflate
                .decompress(&packed, &mut out, FlushDecompress::Sync)
                .map_err(|e| Error::InvalidInput(format!("dictzip: {e}")))?;
            out.truncate(inflate.total_out() as usize);
            self.cache = Some((index, out));
        }
        Ok(&self.cache.as_ref().expect("кусок только что распакован").1)
    }
}

fn read_full(r: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

fn invalid(what: &str) -> Error {
    Error::InvalidInput(format!("gzip: {what}"))
}

fn read_u16(r: &mut impl Read) -> Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_le_bytes(b))
}

/// Заголовок gzip; таблица кусков dictzip, если она есть (иначе None).
pub fn read_header(r: &mut impl Read) -> Result<Option<Chunks>> {
    let mut fixed = [0u8; 10];
    r.read_exact(&mut fixed)?;
    if fixed[..2] != GZIP_MAGIC || fixed[2] != 8 {
        return Err(invalid("not a gzip file"));
    }
    let flags = fixed[3];
    let mut pos = 10u64;
    let mut table: Option<(u64, Vec<u16>)> = None;
    if flags & FEXTRA != 0 {
        let xlen = read_u16(r)? as usize;
        let mut extra = vec![0; xlen];
        r.read_exact(&mut extra)?;
        pos += 2 + xlen as u64;
        let mut i = 0;
        while i + 4 <= extra.len() {
            let len = u16::from_le_bytes([extra[i + 2], extra[i + 3]]) as usize;
            let data = extra
                .get(i + 4..i + 4 + len)
                .ok_or_else(|| invalid("extra field"))?;
            if extra[i] == b'R' && extra[i + 1] == b'A' && data.len() >= 6 {
                let version = u16::from_le_bytes([data[0], data[1]]);
                let chunk_len = u16::from_le_bytes([data[2], data[3]]) as u64;
                let count = u16::from_le_bytes([data[4], data[5]]) as usize;
                if version == 1 && chunk_len > 0 && data.len() >= 6 + 2 * count {
                    let sizes = data[6..6 + 2 * count]
                        .chunks_exact(2)
                        .map(|b| u16::from_le_bytes([b[0], b[1]]))
                        .collect();
                    table = Some((chunk_len, sizes));
                }
            }
            i += 4 + len;
        }
    }
    for flag in [FNAME, FCOMMENT] {
        if flags & flag != 0 {
            let mut b = [0u8; 1];
            loop {
                r.read_exact(&mut b)?;
                pos += 1;
                if b[0] == 0 {
                    break;
                }
            }
        }
    }
    if flags & FHCRC != 0 {
        read_u16(r)?;
        pos += 2;
    }
    Ok(table.map(|(chunk_len, sizes)| {
        let mut offsets = Vec::with_capacity(sizes.len() + 1);
        let mut at = pos;
        offsets.push(at);
        for size in sizes {
            at += size as u64;
            offsets.push(at);
        }
        Chunks { chunk_len, offsets }
    }))
}

/// Файл сжат gzip (в том числе dictzip).
pub fn is_gzip(path: &Path) -> Result<bool> {
    let mut magic = [0u8; 2];
    let n = read_full(&mut File::open(path)?, &mut magic)?;
    Ok(n == 2 && magic == GZIP_MAGIC)
}

/// У gzip есть таблица кусков dictzip.
pub fn has_chunks(path: &Path) -> Result<bool> {
    Ok(read_header(&mut BufReader::new(File::open(path)?))?.is_some())
}

/// Распаковывает gzip целиком в `target` (для сжатых словарей без таблицы кусков).
pub fn unpack(path: &Path, target: &Path) -> Result<()> {
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = target.with_extension("tmp");
    let mut decoder = MultiGzDecoder::new(BufReader::new(File::open(path)?));
    let mut out = io::BufWriter::new(File::create(&tmp)?);
    io::copy(&mut decoder, &mut out)?;
    drop(out);
    fs::rename(&tmp, target)?;
    Ok(())
}

/// Открывает файл для чтения подряд: сжатый — через распаковку.
pub fn stream(path: &Path) -> Result<Box<dyn Read>> {
    let file = BufReader::new(File::open(path)?);
    Ok(if is_gzip(path)? {
        Box::new(MultiGzDecoder::new(file))
    } else {
        Box::new(file)
    })
}

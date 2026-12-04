//! Файлы книги: добавить или убрать формат, обложка из файла книги, обрезка полей обложки.

use std::fs;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, Rgb};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::edit::{self, BOOK_AUTHORS};
use super::queries::{self, FormatInfo};
use super::write::unique_name;
use super::{Library, derived, paths};
use crate::error::{Error, Result};
use crate::formats::{self, Format};

/// В каком порядке файлы книги проверяются на обложку.
const COVER_SOURCES: [Format; 9] = [
    Format::Epub,
    Format::Fbz,
    Format::Fb2,
    Format::Azw3,
    Format::Mobi,
    Format::Azw,
    Format::Prc,
    Format::Cbz,
    Format::Pdf,
];
/// Насколько цвет поля может отличаться от цвета угла (по каждому каналу).
const TRIM_TOLERANCE: u8 = 24;
const TRIM_JPEG_QUALITY: u8 = 92;

/// Добавляет файл книге (формат такой же есть — заменяет). Книга без обложки получает обложку
/// из нового файла. `cover_version` — версия обложки, если она появится.
pub fn add_format(
    conn: &mut Connection,
    lib: &Library,
    id: i64,
    source: &Path,
    now: i64,
    cover_version: i64,
) -> Result<FormatInfo> {
    let format = Format::detect(source).ok_or(Error::UnsupportedFormat)?;
    // Разбор проверяет, что это книга, и даёт обложку.
    let parsed = formats::parse(source, format)?;
    let file = NewFile {
        format,
        size: fs::metadata(source)?.len(),
        source_key: super::moon::source_key(source),
        cover: parsed.cover,
    };
    store(conn, lib, id, file, now, cover_version, |temp| {
        fs::copy(source, temp).map(drop)
    })
}

/// Добавляет книге файл формата `format` с содержимым `data` (преобразование). Обложку не трогает.
pub fn add_format_bytes(
    conn: &mut Connection,
    lib: &Library,
    id: i64,
    format: Format,
    data: &[u8],
    now: i64,
) -> Result<FormatInfo> {
    let file = NewFile {
        format,
        size: data.len() as u64,
        source_key: None,
        cover: None,
    };
    store(conn, lib, id, file, now, 0, |temp| fs::write(temp, data))
}

/// Новый файл книги.
struct NewFile {
    format: Format,
    size: u64,
    /// Ключ имени исходного файла (по нему узнаёт книгу MoonReader); None — имя файла в библиотеке.
    source_key: Option<String>,
    /// Обложка из файла: книга без обложки её получает.
    cover: Option<Vec<u8>>,
}

/// Кладёт файл в папку книги (`write` пишет его во временный файл) и записывает формат в базу;
/// формат такой же есть — заменяет.
fn store(
    conn: &mut Connection,
    lib: &Library,
    id: i64,
    file: NewFile,
    now: i64,
    cover_version: i64,
    write: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<FormatInfo> {
    let NewFile {
        format,
        size,
        source_key,
        cover,
    } = file;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (title, path): (String, String) = tx
        .query_row("SELECT title, path FROM books WHERE id = ?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?
        .ok_or(Error::NotFound)?;
    let author = edit::book_strings(&tx, BOOK_AUTHORS, id)?.join(" & ");
    let dir = lib.book_dir(&path);
    fs::create_dir_all(&dir)?;
    let old: Option<String> = tx
        .query_row(
            "SELECT file_name FROM formats WHERE book_id = ?1 AND format = ?2",
            params![id, format.code()],
            |r| r.get(0),
        )
        .optional()?;
    // Копия — под временным именем: прежний файл убирается, только когда она готова.
    let name = paths::book_file_name(&title, &author, format.extension());
    let temp = dir.join(format!("{name}.part"));
    if let Err(e) = write(&temp) {
        let _ = fs::remove_file(&temp);
        return Err(e.into());
    }
    if let Some(old) = &old {
        let _ = fs::remove_file(dir.join(old));
    }
    let file_name = unique_name(&dir, &name);
    if let Err(e) = fs::rename(&temp, dir.join(&file_name)) {
        let _ = fs::remove_file(&temp);
        return Err(e.into());
    }
    tx.execute(
        "INSERT INTO formats (book_id, format, file_name, size, source_key) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(book_id, format) DO UPDATE SET file_name = excluded.file_name, size = excluded.size,
             source_key = excluded.source_key",
        params![
            id,
            format.code(),
            file_name,
            i64::try_from(size).unwrap_or(i64::MAX),
            source_key.or_else(|| super::moon::source_key(Path::new(&file_name)))
        ],
    )?;
    if queries::cover_file(&tx, id)?.is_none()
        && let Some(cover) = cover
    {
        edit::set_cover(&tx, lib, id, cover, cover_version)?;
    }
    tx.execute(
        "UPDATE books SET modified_at = ?1 WHERE id = ?2",
        params![now, id],
    )?;
    derived::refresh(&tx, id)?;
    tx.commit()?;
    Ok(FormatInfo {
        format: format.code().to_string(),
        size: i64::try_from(size).unwrap_or(i64::MAX),
        file_name,
    })
}

/// Убирает формат книги; возвращает путь его файла (в корзину его уносят после записи в базу).
pub fn remove_format(
    conn: &mut Connection,
    lib: &Library,
    id: i64,
    format: &str,
    now: i64,
) -> Result<PathBuf> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (path, file_name): (String, String) = tx
        .query_row(
            "SELECT b.path, f.file_name FROM formats f JOIN books b ON b.id = f.book_id
              WHERE f.book_id = ?1 AND f.format = ?2",
            params![id, format],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(Error::NotFound)?;
    tx.execute(
        "DELETE FROM formats WHERE book_id = ?1 AND format = ?2",
        params![id, format],
    )?;
    tx.execute(
        "UPDATE books SET modified_at = ?1 WHERE id = ?2",
        params![now, id],
    )?;
    derived::refresh(&tx, id)?;
    tx.commit()?;
    Ok(lib.book_dir(&path).join(file_name))
}

/// Обложка из файлов книги (EPUB, FB2, PDF — первая, где она есть). Возвращает её версию.
pub fn cover_from_book(conn: &Connection, lib: &Library, id: i64, version: i64) -> Result<i64> {
    let path: String = conn
        .query_row("SELECT path FROM books WHERE id = ?1", [id], |r| r.get(0))
        .optional()?
        .ok_or(Error::NotFound)?;
    let files: Vec<(String, String)> = conn
        .prepare_cached("SELECT format, file_name FROM formats WHERE book_id = ?1")?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let dir = lib.book_dir(&path);
    for format in COVER_SOURCES {
        let Some((_, name)) = files.iter().find(|(code, _)| code == format.code()) else {
            continue;
        };
        if let Ok(formats::ParsedBook {
            cover: Some(cover), ..
        }) = formats::parse(&dir.join(name), format)
        {
            return edit::set_cover(conn, lib, id, cover, version);
        }
    }
    Err(Error::NoCover)
}

/// Обрезает однотонные поля обложки (их цвет — как у левого верхнего угла). Возвращает новую
/// версию обложки; None — полей нет.
pub fn trim_cover(conn: &Connection, lib: &Library, id: i64, version: i64) -> Result<Option<i64>> {
    let (path, file_name) = queries::cover_file(conn, id)?.ok_or(Error::NoCover)?;
    let image = image::load_from_memory(&fs::read(lib.book_dir(&path).join(file_name))?)?;
    let Some((x, y, width, height)) = borders(&image) else {
        return Ok(None);
    };
    let cropped = image.crop_imm(x, y, width, height).to_rgb8();
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, TRIM_JPEG_QUALITY).write_image(
        cropped.as_raw(),
        width,
        height,
        ExtendedColorType::Rgb8,
    )?;
    edit::set_cover(conn, lib, id, jpeg, version).map(Some)
}

/// Область без однотонных полей: (x, y, ширина, высота). None — полей нет или обрезалось бы
/// почти всё (это уже не поля).
fn borders(image: &DynamicImage) -> Option<(u32, u32, u32, u32)> {
    let rgb = image.to_rgb8();
    let (w, h) = rgb.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let corner = *rgb.get_pixel(0, 0);
    let close = |p: &Rgb<u8>| {
        p.0.iter()
            .zip(corner.0)
            .all(|(a, b)| a.abs_diff(b) <= TRIM_TOLERANCE)
    };
    let row_blank = |y: u32| (0..w).all(|x| close(rgb.get_pixel(x, y)));
    let column_blank =
        |x: u32, top: u32, bottom: u32| (top..bottom).all(|y| close(rgb.get_pixel(x, y)));
    let mut top = 0;
    while top < h && row_blank(top) {
        top += 1;
    }
    let mut bottom = h;
    while bottom > top && row_blank(bottom - 1) {
        bottom -= 1;
    }
    let mut left = 0;
    while left < w && column_blank(left, top, bottom) {
        left += 1;
    }
    let mut right = w;
    while right > left && column_blank(right - 1, top, bottom) {
        right -= 1;
    }
    let (width, height) = (right - left, bottom - top);
    if (width, height) == (w, h) || width < w / 4 || height < h / 4 {
        return None;
    }
    Some((left, top, width, height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbImage;

    #[test]
    fn finds_uniform_borders() {
        // Белые поля 10 и 20 px вокруг тёмной картинки с шумом у края.
        let mut img = RgbImage::from_pixel(200, 300, Rgb([250, 250, 250]));
        for y in 20..280 {
            for x in 10..190 {
                img.put_pixel(x, y, Rgb([40, 60, 90]));
            }
        }
        img.put_pixel(0, 150, Rgb([240, 245, 250])); // в пределах допуска
        assert_eq!(
            borders(&DynamicImage::ImageRgb8(img.clone())),
            Some((10, 20, 180, 260))
        );
        // Без полей — нечего обрезать.
        let plain = RgbImage::from_pixel(100, 100, Rgb([10, 10, 10]));
        assert_eq!(borders(&DynamicImage::ImageRgb8(plain)), None);
        // «Поле» на всё, кроме полоски, — это не поле.
        let mut thin = RgbImage::from_pixel(100, 100, Rgb([255, 255, 255]));
        thin.put_pixel(50, 50, Rgb([0, 0, 0]));
        assert_eq!(borders(&DynamicImage::ImageRgb8(thin)), None);
    }
}

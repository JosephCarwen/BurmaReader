//! Обложки: миниатюры WebP для интерфейса и протокол `cover://`.

use std::io::Cursor;

use fast_image_resize::images::Image;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, ImageFormat, ImageReader, Limits};

use crate::error::{Error, Result};

/// Высота миниатюры в пикселях.
pub const THUMB_HEIGHT: u32 = 300;
/// Качество WebP (0–100).
const THUMB_QUALITY: f32 = 80.0;
/// Предел памяти на декодирование одной обложки.
const MAX_DECODE_BYTES: u64 = 256 << 20;

/// Обложка, готовая к записи: оригинал для папки книги и миниатюра для кэша.
pub struct PreparedCover {
    pub original: Vec<u8>,
    /// Расширение оригинала по его содержимому.
    pub extension: &'static str,
    pub width: u32,
    pub height: u32,
    pub thumbnail: Vec<u8>,
}

pub fn prepare(original: Vec<u8>) -> Result<PreparedCover> {
    let mut reader = ImageReader::new(Cursor::new(&original)).with_guessed_format()?;
    let format = reader.format().ok_or(Error::UnsupportedFormat)?;
    let extension = match format {
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Png => "png",
        ImageFormat::Gif => "gif",
        ImageFormat::WebP => "webp",
        ImageFormat::Bmp => "bmp",
        _ => return Err(Error::UnsupportedFormat),
    };
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let image = reader.decode()?;
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 {
        return Err(Error::UnsupportedFormat);
    }
    let thumbnail = thumbnail(&image)?;
    Ok(PreparedCover {
        original,
        extension,
        width,
        height,
        thumbnail,
    })
}

/// Миниатюра WebP высотой THUMB_HEIGHT (меньшие картинки не увеличиваются).
pub fn thumbnail(image: &DynamicImage) -> Result<Vec<u8>> {
    let rgb = if image.color().has_alpha() {
        flatten_on_white(image)
    } else {
        image.to_rgb8()
    };
    let (w, h) = rgb.dimensions();
    let th = THUMB_HEIGHT.min(h);
    let tw = ((u64::from(w) * u64::from(th) + u64::from(h) / 2) / u64::from(h)).max(1);
    let tw = u32::try_from(tw).unwrap_or(u32::MAX);
    let pixels = if (tw, th) == (w, h) {
        rgb.into_raw()
    } else {
        let src = Image::from_vec_u8(w, h, rgb.into_raw(), PixelType::U8x3)
            .map_err(|e| Error::Other(e.to_string()))?;
        let mut dst = Image::new(tw, th, PixelType::U8x3);
        let options =
            ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom));
        Resizer::new()
            .resize(&src, &mut dst, &options)
            .map_err(|e| Error::Other(e.to_string()))?;
        dst.into_vec()
    };
    let encoded = webp::Encoder::from_rgb(&pixels, tw, th).encode(THUMB_QUALITY);
    Ok(encoded.to_vec())
}

fn flatten_on_white(image: &DynamicImage) -> image::RgbImage {
    let rgba = image.to_rgba8();
    let mut out = image::RgbImage::new(rgba.width(), rgba.height());
    for (dst, src) in out.pixels_mut().zip(rgba.pixels()) {
        let a = u16::from(src[3]);
        for c in 0..3 {
            let v = (u16::from(src[c]) * a + 255 * (255 - a) + 127) / 255;
            dst[c] = u8::try_from(v).unwrap_or(255);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, 90, 200])
        });
        let mut out = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img)
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn makes_thumbnail_of_expected_size() {
        let cover = prepare(png(600, 900)).unwrap();
        assert_eq!(
            (cover.width, cover.height, cover.extension),
            (600, 900, "png")
        );
        let thumb =
            image::load_from_memory_with_format(&cover.thumbnail, ImageFormat::WebP).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (200, 300));
    }

    #[test]
    fn does_not_upscale_small_covers() {
        let cover = prepare(png(50, 80)).unwrap();
        let thumb =
            image::load_from_memory_with_format(&cover.thumbnail, ImageFormat::WebP).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (50, 80));
    }

    #[test]
    fn rejects_garbage() {
        assert!(prepare(b"not an image".to_vec()).is_err());
    }
}

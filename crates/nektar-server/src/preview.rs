//! Smaller copies of stored pictures, for the page and the model: a reply shows a picture a few
//! hundred pixels wide, a model's vision reads it at about a thousand, and ComfyUI's are
//! megabytes, more than a browser keeps in its cache and than is worth sending a model each turn.

use std::io::{BufRead, Cursor, Read, Seek};

use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat};

/// The longest side of a preview, in pixels: as the page makes a picture it uploads
/// (attachments.svelte.ts), so the model sees a made picture as it sees the user's.
pub const PREVIEW_SIDE: u32 = 1280;

/// A picture this small is its own preview, whatever its size in pixels.
const SMALL_ENOUGH: usize = 400 * 1024;
/// A picture within the preview's side is its own up to this, as an upload is: not made again.
const FITS_ENOUGH: usize = 1536 * 1024;

const JPEG_QUALITY: u8 = 85;

/// The preview of a picture of type `mime`, and its type: none when the picture serves as its
/// own (small already, or a type Nektar doesn't resize: GIF can move, AVIF isn't decoded here).
pub fn make(mime: &str, bytes: &[u8]) -> Result<Option<(&'static str, Vec<u8>)>, String> {
    let format = match mime {
        "image/jpeg" => ImageFormat::Jpeg,
        "image/png" => ImageFormat::Png,
        "image/webp" => ImageFormat::WebP,
        _ => return Ok(None),
    };
    if bytes.len() <= SMALL_ENOUGH {
        return Ok(None);
    }
    let fits = image::ImageReader::with_format(Cursor::new(bytes), format)
        .into_dimensions()
        .is_ok_and(|(width, height)| width.max(height) <= PREVIEW_SIDE);
    if fits && bytes.len() <= FITS_ENOUGH {
        return Ok(None);
    }
    let picture = image::load_from_memory_with_format(bytes, format)
        .map_err(|error| format!("Could not read the picture: {error}"))?;
    smaller(picture).map(Some)
}

/// A picture within [`PREVIEW_SIDE`], and its type: JPEG, or PNG for one with transparency.
pub fn smaller(picture: DynamicImage) -> Result<(&'static str, Vec<u8>), String> {
    let smaller = if picture.width().max(picture.height()) > PREVIEW_SIDE {
        picture.resize(PREVIEW_SIDE, PREVIEW_SIDE, FilterType::Triangle)
    } else {
        picture
    };
    // JPEG for a picture without transparency, which is nearly every one; PNG keeps it
    let (mime, format, smaller) = if smaller.color().has_alpha() {
        ("image/png", ImageFormat::Png, smaller)
    } else {
        (
            "image/jpeg",
            ImageFormat::Jpeg,
            DynamicImage::ImageRgb8(smaller.into_rgb8()),
        )
    };
    let mut out = Cursor::new(Vec::new());
    let written = match format {
        ImageFormat::Jpeg => smaller.write_with_encoder(
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY),
        ),
        _ => smaller.write_to(&mut out, format),
    };
    written.map_err(|error| format!("Could not write the preview: {error}"))?;
    Ok((mime, out.into_inner()))
}

/// A picture's width and height in pixels, from its header alone: none for a type Nektar doesn't
/// read (JPEG, PNG, WebP and AVIF it does).
pub fn size(mut picture: impl BufRead + Seek) -> Option<(u32, u32)> {
    let read = image::ImageReader::new(&mut picture)
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_dimensions().ok());
    read.or_else(|| {
        picture.rewind().ok()?;
        avif_size(picture)
    })
}

/// How far into an AVIF its size is looked for: its header, where the properties are.
const AVIF_HEADER: u64 = 64 * 1024;

/// An AVIF's width and height. The image crate reads AVIF only with a decoder Nektar isn't built
/// with, but the size is written plainly in the header, in "ispe" (image spatial extents) boxes:
/// one for the picture, and one for each tile when it is made of tiles, so the largest.
fn avif_size(picture: impl Read) -> Option<(u32, u32)> {
    let mut head = Vec::new();
    picture.take(AVIF_HEADER).read_to_end(&mut head).ok()?;
    if !matches!(head.get(4..12)?, b"ftypavif" | b"ftypavis") {
        return None;
    }
    // each box: its length, "ispe", a version and flags, then the width and height
    let number = |at: usize| {
        let bytes = head.get(at..at + 4)?;
        Some(u32::from_be_bytes(bytes.try_into().ok()?))
    };
    head.windows(4)
        .enumerate()
        .filter(|(_, kind)| *kind == b"ispe")
        .filter_map(|(at, _)| Some((number(at + 8)?, number(at + 12)?)))
        .filter(|&(width, height)| width > 0 && height > 0)
        .max_by_key(|&(width, height)| u64::from(width) * u64::from(height))
}

/// A preview's type, from its first bytes: what [`make`] writes.
pub fn mime_of(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "image/png"
    } else {
        "image/jpeg"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage, Rgba, RgbaImage};

    #[test]
    fn a_picture_s_size_is_read_from_its_header_whatever_its_type() {
        let picture = DynamicImage::ImageRgb8(noisy(48, 30));
        for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP] {
            let mut bytes = Cursor::new(Vec::new());
            picture.write_to(&mut bytes, format).unwrap();
            let bytes = bytes.into_inner();
            assert_eq!(size(Cursor::new(&bytes)), Some((48, 30)), "{format:?}");
            // the header alone is enough
            assert_eq!(
                size(Cursor::new(&bytes[..bytes.len() / 2])),
                Some((48, 30)),
                "{format:?}"
            );
        }
        assert_eq!(size(Cursor::new(b"not a picture")), None);
    }

    /// An AVIF's header as far as its size: its type, then its properties' "ispe" boxes.
    fn avif_header(brand: &[u8; 4], sizes: &[(u32, u32)]) -> Vec<u8> {
        let mut avif = Vec::new();
        avif.extend(24u32.to_be_bytes());
        avif.extend(b"ftyp");
        avif.extend(brand);
        avif.extend(b"\0\0\0\0mif1miaf");
        avif.extend(b"\0\0\0\x0cmeta\0\0\0\0");
        for (width, height) in sizes {
            avif.extend(20u32.to_be_bytes());
            avif.extend(b"ispe\0\0\0\0");
            avif.extend(width.to_be_bytes());
            avif.extend(height.to_be_bytes());
        }
        avif
    }

    #[test]
    fn an_avif_s_size_is_its_largest_ispe() {
        // a picture of tiles: one for each tile, and the whole
        let tiled = avif_header(b"avif", &[(512, 512), (1920, 1080), (512, 512)]);
        assert_eq!(size(Cursor::new(&tiled)), Some((1920, 1080)));
        assert_eq!(
            size(Cursor::new(avif_header(b"avis", &[(640, 480)]))),
            Some((640, 480))
        );
        // a HEIC is written the same way, but isn't sent as a picture
        assert_eq!(size(Cursor::new(avif_header(b"heic", &[(640, 480)]))), None);
        assert_eq!(size(Cursor::new(avif_header(b"avif", &[]))), None);
    }

    /// A noisy picture, which doesn't compress: as large as a real photograph of its size.
    fn noisy(width: u32, height: u32) -> RgbImage {
        let mut seed = 7u32;
        RgbImage::from_fn(width, height, |_, _| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let [a, b, c, _] = seed.to_le_bytes();
            Rgb([a, b, c])
        })
    }

    fn encoded(picture: DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        picture.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_large_picture_gets_a_jpeg_no_wider_than_the_preview_side() {
        let png = encoded(DynamicImage::ImageRgb8(noisy(2000, 1000)), ImageFormat::Png);
        assert!(png.len() > SMALL_ENOUGH);
        let (mime, preview) = make("image/png", &png).unwrap().unwrap();
        assert_eq!(mime, "image/jpeg");
        assert_eq!(mime_of(&preview), "image/jpeg");
        let read = image::load_from_memory(&preview).unwrap();
        assert_eq!((read.width(), read.height()), (1280, 640));
        assert!(
            preview.len() < png.len() / 2,
            "{} of {}",
            preview.len(),
            png.len()
        );
    }

    #[test]
    fn a_transparent_picture_keeps_its_transparency_in_a_png() {
        let mut seed = 3u32;
        let picture = RgbaImage::from_fn(1600, 1600, |_, _| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let [a, b, c, d] = seed.to_le_bytes();
            Rgba([a, b, c, d])
        });
        let webp = encoded(DynamicImage::ImageRgba8(picture), ImageFormat::WebP);
        let (mime, preview) = make("image/webp", &webp).unwrap().unwrap();
        assert_eq!((mime, mime_of(&preview)), ("image/png", "image/png"));
        assert!(
            image::load_from_memory(&preview)
                .unwrap()
                .color()
                .has_alpha()
        );
    }

    #[test]
    fn a_small_picture_and_a_moving_one_are_their_own_previews() {
        let small = encoded(DynamicImage::ImageRgb8(noisy(300, 200)), ImageFormat::Png);
        assert_eq!(make("image/png", &small).unwrap(), None);
        // an upload as the page makes it: 1280 wide, and larger than 400 KB
        let upload = encoded(DynamicImage::ImageRgb8(noisy(1280, 720)), ImageFormat::Jpeg);
        assert!(
            upload.len() > SMALL_ENOUGH && upload.len() <= FITS_ENOUGH,
            "{}",
            upload.len()
        );
        assert_eq!(make("image/jpeg", &upload).unwrap(), None);
        assert_eq!(make("image/gif", &vec![0; SMALL_ENOUGH * 2]).unwrap(), None);
        assert_eq!(
            make("image/avif", &vec![0; SMALL_ENOUGH * 2]).unwrap(),
            None
        );
    }

    #[test]
    fn a_picture_that_isnt_one_is_an_error() {
        let error = make("image/jpeg", &vec![0; SMALL_ENOUGH * 2]).unwrap_err();
        assert!(error.starts_with("Could not read the picture"), "{error}");
    }
}

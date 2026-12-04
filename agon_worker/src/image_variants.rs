//! Re-encodes an uploaded image into the resized, metadata-free variants that
//! are actually served.
//!
//! The client uploads the original bytes straight to the private
//! `originals/` prefix (see `agon_service/src/assets.rs`), which CloudFront
//! refuses to serve: an original carries whatever the camera put in it (EXIF
//! GPS position, device, timestamps, ICC/XMP) at full resolution. The asset
//! consumer runs [`render_variants`] on it and writes each result to
//! `{purpose}/{id}/{size}.webp`, and only those are ever handed out.
//!
//! Metadata is dropped by construction rather than by stripping: the image is
//! decoded to raw pixels and encoded again from them, so nothing but pixels
//! can reach the output. The one piece of metadata that changes the pixels,
//! the EXIF orientation, is applied first, so a portrait phone photo doesn't
//! come out on its side once its EXIF is gone.
//!
//! Every variant is produced for every upload, even when the original is
//! smaller than the variant's box (it is then not upscaled, so several
//! variants hold the same pixels). That keeps the URL scheme a fixed
//! contract: a client holding any variant URL can swap the size segment for
//! any of [`VARIANT_SIZES`] without knowing the source's dimensions.
//! `agon_ui/src/lib/images.ts` is that client side; keep the two lists equal.

use std::io::Cursor;

use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};

/// The box (longest edge, in pixels) of each served variant, smallest first.
/// The largest is the canonical URL stored on the asset.
pub const VARIANT_SIZES: [u32; 5] = [128, 256, 512, 1024, 2048];

/// The largest variant: what the asset's stored URL points at.
pub const FULL_SIZE: u32 = VARIANT_SIZES[VARIANT_SIZES.len() - 1];

/// Content type of every variant.
pub const VARIANT_CONTENT_TYPE: &str = "image/webp";

/// Lossy WebP quality (0–100). 80 is libwebp's own default and visually
/// indistinguishable from the source for photos at these sizes.
const WEBP_QUALITY: f32 = 80.0;

/// Decode guards. Uploads are capped at 10 MB, but a small compressed file can
/// still declare huge dimensions (a decompression bomb), and the worker
/// decodes several at once. 12k on a side covers any phone or DSLR photo;
/// 400 MB is enough to decode one that size.
const MAX_DIMENSION: u32 = 12_000;
const MAX_DECODE_BYTES: u64 = 400 * 1024 * 1024;

/// One rendered variant.
pub struct Variant {
    /// Its entry in [`VARIANT_SIZES`].
    pub size: u32,
    /// Encoded WebP bytes, carrying no metadata.
    pub bytes: Vec<u8>,
}

/// The object key a variant is stored at, under the asset's served prefix
/// (`{purpose}/{id}`).
pub fn variant_key(served_prefix: &str, size: u32) -> String {
    format!("{served_prefix}/{size}.webp")
}

/// Decode `original`, apply its EXIF orientation, and render every entry of
/// [`VARIANT_SIZES`] as a metadata-free WebP. `Err` means the bytes aren't an
/// image we can decode (corrupt, unsupported format, or over the limits) —
/// permanent, retrying won't help.
///
/// CPU-heavy: call it from a blocking thread.
pub fn render_variants(original: &[u8]) -> Result<Vec<Variant>, String> {
    let image = decode_oriented(original)?;

    // Largest first, each resized from the previous one: far cheaper than
    // resizing a 12-megapixel original five times, and a Lanczos step that at
    // most halves the size loses nothing visible.
    let mut variants = Vec::with_capacity(VARIANT_SIZES.len());
    let mut source = image;
    for &size in VARIANT_SIZES.iter().rev() {
        if source.width().max(source.height()) > size {
            // `resize` keeps the aspect ratio, fitting within size × size.
            source = source.resize(size, size, FilterType::Lanczos3);
        }
        variants.push(Variant {
            size,
            bytes: encode_webp(&source)?,
        });
    }
    variants.reverse();
    Ok(variants)
}

/// Decode with limits, then rotate/flip per the EXIF orientation tag.
fn decode_oriented(original: &[u8]) -> Result<DynamicImage, String> {
    let mut reader = ImageReader::new(Cursor::new(original))
        .with_guessed_format()
        .map_err(|e| format!("read image: {e}"))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);

    let mut decoder = reader
        .into_decoder()
        .map_err(|e| format!("unsupported image: {e}"))?;
    // A missing or unreadable orientation is not worth rejecting the upload
    // over: fall back to the pixels as stored.
    let orientation = decoder.orientation().ok();
    let mut image =
        DynamicImage::from_decoder(decoder).map_err(|e| format!("decode image: {e}"))?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    Ok(image)
}

/// Lossy WebP from raw pixels only; libwebp's simple encoder writes no EXIF,
/// XMP or ICC chunks. Alpha is kept when the source has it (team logos).
fn encode_webp(image: &DynamicImage) -> Result<Vec<u8>, String> {
    let (width, height) = (image.width(), image.height());
    let encoded = if image.color().has_alpha() {
        let rgba = image.to_rgba8();
        webp::Encoder::from_rgba(rgba.as_raw(), width, height)
            .encode_simple(false, WEBP_QUALITY)
            .map_err(|e| format!("encode webp: {e:?}"))?
    } else {
        let rgb = image.to_rgb8();
        webp::Encoder::from_rgb(rgb.as_raw(), width, height)
            .encode_simple(false, WEBP_QUALITY)
            .map_err(|e| format!("encode webp: {e:?}"))?
    };
    Ok(encoded.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};

    fn png_bytes(image: DynamicImage) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn decode(bytes: &[u8]) -> DynamicImage {
        image::load_from_memory_with_format(bytes, ImageFormat::WebP).unwrap()
    }

    /// Whether a RIFF/WebP container holds a chunk with this fourcc.
    fn has_chunk(webp: &[u8], fourcc: &[u8; 4]) -> bool {
        let mut at = 12; // "RIFF" + size + "WEBP"
        while at + 8 <= webp.len() {
            if &webp[at..at + 4] == fourcc {
                return true;
            }
            let len = u32::from_le_bytes(webp[at + 4..at + 8].try_into().unwrap()) as usize;
            at += 8 + len + (len & 1);
        }
        false
    }

    #[test]
    fn renders_every_size_fitted_to_its_box() {
        let original = png_bytes(DynamicImage::ImageRgb8(RgbImage::from_pixel(
            3000,
            2000,
            Rgb([200, 30, 30]),
        )));
        let variants = render_variants(&original).unwrap();

        let sizes: Vec<u32> = variants.iter().map(|v| v.size).collect();
        assert_eq!(sizes, VARIANT_SIZES);
        for v in &variants {
            assert_eq!(&v.bytes[0..4], b"RIFF");
            assert_eq!(&v.bytes[8..12], b"WEBP");
            let img = decode(&v.bytes);
            assert_eq!(img.width(), v.size, "longest edge fills the box");
            // Each step resizes the previous one, so allow a pixel of rounding.
            let expected = (v.size as f64 * 2.0 / 3.0).round() as i64;
            assert!(
                (img.height() as i64 - expected).abs() <= 1,
                "aspect ratio kept: {}x{}",
                img.width(),
                img.height()
            );
        }
    }

    #[test]
    fn never_upscales_a_small_original() {
        let original = png_bytes(DynamicImage::ImageRgb8(RgbImage::from_pixel(
            100,
            50,
            Rgb([0, 0, 0]),
        )));
        let variants = render_variants(&original).unwrap();
        assert_eq!(variants.len(), VARIANT_SIZES.len());
        for v in &variants {
            let img = decode(&v.bytes);
            assert_eq!((img.width(), img.height()), (100, 50));
        }
    }

    #[test]
    fn keeps_transparency() {
        let original = png_bytes(DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            64,
            64,
            Rgba([0, 0, 0, 0]),
        )));
        let variants = render_variants(&original).unwrap();
        assert!(decode(&variants[0].bytes).color().has_alpha());
    }

    #[test]
    fn output_carries_no_metadata_chunks() {
        let original = png_bytes(DynamicImage::ImageRgb8(RgbImage::from_pixel(
            300,
            300,
            Rgb([10, 20, 30]),
        )));
        for v in render_variants(&original).unwrap() {
            for chunk in [b"EXIF", b"XMP ", b"ICCP"] {
                assert!(
                    !has_chunk(&v.bytes, chunk),
                    "{} chunk present",
                    String::from_utf8_lossy(chunk)
                );
            }
        }
    }

    /// A JPEG carrying an EXIF APP1 segment with `Orientation = 6` (stored
    /// sideways, display rotated 90° clockwise), the way phones save portraits.
    fn sideways_jpeg_with_exif(width: u32, height: u32) -> Vec<u8> {
        let mut jpeg = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(RgbImage::from_pixel(width, height, Rgb([90, 90, 90])))
            .write_to(&mut jpeg, ImageFormat::Jpeg)
            .unwrap();
        let jpeg = jpeg.into_inner();

        // TIFF (little-endian) with one IFD entry: 0x0112 Orientation, SHORT, 1, 6.
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        tiff.extend_from_slice(&0u32.to_le_bytes());
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);

        let mut out = jpeg[..2].to_vec(); // SOI
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&app1);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    #[test]
    fn applies_exif_orientation_then_drops_the_exif() {
        let original = sideways_jpeg_with_exif(400, 200);
        for v in render_variants(&original).unwrap() {
            assert!(!has_chunk(&v.bytes, b"EXIF"));
            let img = decode(&v.bytes);
            assert!(
                img.height() > img.width(),
                "sideways original should come out upright (portrait), got {}x{}",
                img.width(),
                img.height()
            );
        }
    }

    #[test]
    fn rejects_bytes_that_are_not_an_image() {
        assert!(render_variants(b"definitely not an image").is_err());
    }

    #[test]
    fn variant_key_appends_size() {
        assert_eq!(
            variant_key("profile_image/abc", 128),
            "profile_image/abc/128.webp"
        );
    }
}

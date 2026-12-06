//! Adaptive image preparation modeled on ZCode's image budget and compression cascade.
//!
//! Ensures any image sent to a model fits within provider raw-byte and pixel-dimension
//! budgets (`MAX_IMAGE_RAW_BYTES = 3_750_000` bytes / 5 MiB base64,
//! `MAX_IMAGE_DIMENSION = 2_000` px) while rejecting inputs larger than
//! `MAX_INPUT_FILE_BYTES` (20 MiB) without unbounded reads.

use base64::Engine as _;
use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{
    AnimationDecoder, DynamicImage, ExtendedColorType, Frame, GenericImageView, ImageDecoder,
    ImageEncoder, ImageFormat, ImageReader, Limits, RgbImage,
};
use std::fmt;
use std::io::{Cursor, Read as _};
use std::path::Path;

/// Maximum input file size accepted for preparation (20 MiB).
pub const MAX_INPUT_FILE_BYTES: usize = 20 * 1024 * 1024;
/// Maximum raw byte size of a prepared image (3.75 MB raw ≈ 5 MB base64).
pub const MAX_IMAGE_RAW_BYTES: usize = 3_750_000;
/// Maximum width or height of a prepared image in pixels.
pub const MAX_IMAGE_DIMENSION: u32 = 2_000;
/// JPEG quality steps tried after initial resize.
pub const JPEG_QUALITY_STEPS: &[u8] = &[80, 60, 40, 20];
/// Progressive scale factors tried with JPEG compression.
pub const PROGRESSIVE_SCALES: &[f32] = &[0.75, 0.5, 0.25];
/// Last-resort max-edge targets at JPEG quality 20.
pub const FALLBACK_MAX_EDGES: &[u32] = &[1000, 800, 600, 400, 300, 200];

/// Safety cap on frame count when attempting to resize an animated GIF in place.
const MAX_ANIMATED_GIF_FRAMES_TO_RESIZE: usize = 60;

/// Budgets controlling image preparation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImagePrepOptions {
    /// Maximum input bytes read from disk or memory before failing.
    pub max_input_bytes: usize,
    /// Target maximum raw byte size for the output image.
    pub max_raw_bytes: usize,
    /// Target maximum width or height in pixels.
    pub max_dimension: u32,
}

impl Default for ImagePrepOptions {
    fn default() -> Self {
        Self {
            max_input_bytes: MAX_INPUT_FILE_BYTES,
            max_raw_bytes: MAX_IMAGE_RAW_BYTES,
            max_dimension: MAX_IMAGE_DIMENSION,
        }
    }
}

/// Result of preparing an image for model consumption or attachment storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedImage {
    /// Encoded image bytes (`<= options.max_raw_bytes`).
    pub bytes: Vec<u8>,
    /// Canonical MIME type (`image/png`, `image/jpeg`, `image/gif`, or `image/webp`).
    pub media_type: &'static str,
    /// Dimensions `(width, height)` of the prepared image, when known from headers or decoding.
    pub dimensions: Option<(u32, u32)>,
    /// Dimensions `(width, height)` of the original input image, when known.
    pub original_dimensions: Option<(u32, u32)>,
    /// Whether the image was resized or re-encoded to meet the budget.
    pub compressed: bool,
}

/// Errors returned during image preparation.
#[derive(Debug)]
pub enum ImagePrepError {
    Io(std::io::Error),
    TooLarge { max_bytes: usize },
    UnsupportedFormat,
    Decode(String),
    Encode(String),
    CannotFitBudget { bytes: usize, max_bytes: usize },
}

impl fmt::Display for ImagePrepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImagePrepError::Io(e) => write!(f, "{e}"),
            ImagePrepError::TooLarge { max_bytes } => {
                write!(f, "larger than {max_bytes} bytes")
            }
            ImagePrepError::UnsupportedFormat => {
                write!(f, "not a PNG, JPEG, GIF or WebP image")
            }
            ImagePrepError::Decode(msg) => write!(f, "failed to decode image: {msg}"),
            ImagePrepError::Encode(msg) => write!(f, "failed to encode image: {msg}"),
            ImagePrepError::CannotFitBudget { bytes, max_bytes } => {
                write!(
                    f,
                    "compressed image ({bytes} bytes) still exceeds {max_bytes}-byte budget"
                )
            }
        }
    }
}

impl std::error::Error for ImagePrepError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ImagePrepError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ImagePrepError {
    fn from(err: std::io::Error) -> Self {
        ImagePrepError::Io(err)
    }
}

/// Detect the canonical image MIME type from leading magic bytes.
pub fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Read `(width, height)` directly from PNG, GIF, JPEG, or WebP headers without full decoding.
pub fn image_size(bytes: &[u8], media_type: &str) -> Option<(u32, u32)> {
    let be = |b: &[u8]| u32::from(b[0]) << 8 | u32::from(b[1]);
    match media_type {
        "image/png" if bytes.len() >= 24 && &bytes[12..16] == b"IHDR" => {
            let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
            let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
            Some((w, h))
        }
        "image/gif" if bytes.len() >= 10 => Some((
            u32::from(u16::from_le_bytes([bytes[6], bytes[7]])),
            u32::from(u16::from_le_bytes([bytes[8], bytes[9]])),
        )),
        "image/jpeg" => {
            // Walk JPEG segments to the first Start-Of-Frame marker.
            let mut i = 2;
            while i + 1 < bytes.len() {
                while i < bytes.len() && bytes[i] == 0xFF {
                    i += 1;
                }
                if i >= bytes.len() {
                    return None;
                }
                let marker = bytes[i];
                i += 1;
                if marker == 0x00
                    || marker == 0xD8
                    || marker == 0xD9
                    || marker == 0x01
                    || (0xD0..=0xD7).contains(&marker)
                {
                    continue;
                }
                if i + 2 > bytes.len() {
                    return None;
                }
                let len = be(&bytes[i..i + 2]) as usize;
                let sof = matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
                if sof && i + 7 <= bytes.len() {
                    let h = be(&bytes[i + 3..i + 5]);
                    let w = be(&bytes[i + 5..i + 7]);
                    return Some((w, h));
                }
                if len < 2 || i + len > bytes.len() {
                    return None;
                }
                i += len;
            }
            None
        }
        "image/webp"
            if bytes.len() >= 30 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" =>
        {
            match &bytes[12..16] {
                b"VP8 " if bytes[23..26] == [0x9D, 0x01, 0x2A] => {
                    let w = u32::from(u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF);
                    let h = u32::from(u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF);
                    Some((w, h))
                }
                b"VP8L" if bytes[20] == 0x2F => {
                    let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
                    let w = (bits & 0x3FFF) + 1;
                    let h = ((bits >> 14) & 0x3FFF) + 1;
                    Some((w, h))
                }
                b"VP8X" => {
                    let w = (u32::from(bytes[24])
                        | (u32::from(bytes[25]) << 8)
                        | (u32::from(bytes[26]) << 16))
                        + 1;
                    let h = (u32::from(bytes[27])
                        | (u32::from(bytes[28]) << 8)
                        | (u32::from(bytes[29]) << 16))
                        + 1;
                    Some((w, h))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Detect `(width, height)` from raw image bytes using magic-byte sniffing + header parsing.
pub fn image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let media_type = image_type(bytes)?;
    image_size(bytes, media_type)
}

/// Extract `(width, height)` from base64-encoded image data (with optional `data:...;base64,` prefix).
///
/// Decodes only a small leading prefix first so PNG, GIF, WebP, and most JPEGs do not allocate
/// a full decoded buffer just for token estimation. Falls back to full decode only for JPEGs whose
/// Start-Of-Frame marker lies past the initial 64 KiB (e.g. large EXIF/ICC profiles).
pub fn image_dimensions_from_base64(data_base64: &str) -> Option<(u32, u32)> {
    let raw = match data_base64.strip_prefix("data:") {
        Some(rest) => rest.split_once(',').map_or("", |(_, d)| d),
        None => data_base64,
    }
    .trim();
    if raw.is_empty() {
        return None;
    }

    // 87_384 base64 chars = 65_538 bytes (multiple of 4, no padding ambiguity in the middle).
    const PREFIX_CHARS: usize = 87_384;
    if raw.len() <= PREFIX_CHARS {
        let bytes = base64::engine::general_purpose::STANDARD.decode(raw).ok()?;
        return image_dimensions(&bytes);
    }

    let prefix_str = raw.get(..PREFIX_CHARS)?;
    let prefix = base64::engine::general_purpose::STANDARD
        .decode(prefix_str)
        .ok()?;
    if let Some(dims) = image_dimensions(&prefix) {
        return Some(dims);
    }
    if image_type(&prefix) == Some("image/jpeg") {
        let full = base64::engine::general_purpose::STANDARD.decode(raw).ok()?;
        return image_dimensions(&full);
    }
    None
}

/// Estimate model token cost for an image of `width` × `height` pixels.
pub fn estimate_image_tokens(width: u32, height: u32) -> u64 {
    (width as u64 * height as u64) / 750
}

/// Estimate model token cost directly from base64-encoded image data, if header dimensions are available.
pub fn estimate_image_tokens_from_base64(data_base64: &str) -> Option<u64> {
    image_dimensions_from_base64(data_base64).map(|(w, h)| estimate_image_tokens(w, h))
}

/// Read and prepare an image file from `path` with default options (`20 MiB` input, `2000 px`, `3.75 MB`).
pub fn prepare_image_from_path(
    path: &Path,
    options: ImagePrepOptions,
) -> Result<PreparedImage, ImagePrepError> {
    let file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(options.max_input_bytes as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > options.max_input_bytes {
        return Err(ImagePrepError::TooLarge {
            max_bytes: options.max_input_bytes,
        });
    }
    prepare_image_bytes(&bytes, options)
}

/// Prepare in-memory image bytes according to `options`.
pub fn prepare_image_bytes(
    bytes: &[u8],
    options: ImagePrepOptions,
) -> Result<PreparedImage, ImagePrepError> {
    if bytes.len() > options.max_input_bytes {
        return Err(ImagePrepError::TooLarge {
            max_bytes: options.max_input_bytes,
        });
    }
    let media_type = image_type(bytes).ok_or(ImagePrepError::UnsupportedFormat)?;
    let format = format_from_media_type(media_type);
    let header_dims = image_size(bytes, media_type).or_else(|| decode_dimensions(bytes, format));

    let size_ok = bytes.len() <= options.max_raw_bytes;
    let dims_ok = match header_dims {
        Some((w, h)) => w <= options.max_dimension && h <= options.max_dimension,
        // Allow minimal magic-byte payloads without parsed dimensions when already within raw size.
        None => size_ok,
    };

    if size_ok && dims_ok {
        return Ok(PreparedImage {
            bytes: bytes.to_vec(),
            media_type,
            dimensions: header_dims,
            original_dimensions: header_dims,
            compressed: false,
        });
    }

    // Animated GIFs: try resizing frames cleanly when animated; fall back to first frame on overflow.
    if media_type == "image/gif"
        && let Some(prepared) = try_prepare_gif(bytes, header_dims, options)?
    {
        return Ok(prepared);
    }

    let img = decode_image(bytes, format)?;
    let original_dimensions = Some(img.dimensions());
    compress_image(img, media_type, original_dimensions, bytes.len(), options)
}

fn format_from_media_type(media_type: &str) -> ImageFormat {
    match media_type {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::WebP,
        _ => unreachable!("image_type only returns known formats"),
    }
}

fn decode_dimensions(bytes: &[u8], format: ImageFormat) -> Option<(u32, u32)> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(Limits::default());
    reader.into_dimensions().ok()
}

fn decode_image(bytes: &[u8], format: ImageFormat) -> Result<DynamicImage, ImagePrepError> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(Limits::default());
    reader
        .decode()
        .map_err(|e| ImagePrepError::Decode(e.to_string()))
}

/// Handle GIF resizing/compression: preserve animation when possible within a bounded frame count,
/// or fall back to the first composited frame for the standard cascade.
fn try_prepare_gif(
    bytes: &[u8],
    original_dimensions: Option<(u32, u32)>,
    options: ImagePrepOptions,
) -> Result<Option<PreparedImage>, ImagePrepError> {
    let mut decoder =
        GifDecoder::new(Cursor::new(bytes)).map_err(|e| ImagePrepError::Decode(e.to_string()))?;
    decoder
        .set_limits(Limits::default())
        .map_err(|e| ImagePrepError::Decode(e.to_string()))?;

    let mut frames_iter = decoder.into_frames();
    let first = match frames_iter.next() {
        Some(Ok(f)) => f,
        Some(Err(e)) => return Err(ImagePrepError::Decode(e.to_string())),
        None => return Err(ImagePrepError::Decode("GIF contains no frames".into())),
    };

    let mut frames = vec![first];
    let mut too_many_frames = false;
    for next in frames_iter {
        let frame = next.map_err(|e| ImagePrepError::Decode(e.to_string()))?;
        frames.push(frame);
        if frames.len() > MAX_ANIMATED_GIF_FRAMES_TO_RESIZE {
            too_many_frames = true;
            break;
        }
    }

    if frames.len() > 1 && !too_many_frames {
        let (orig_w, orig_h) = frames[0].buffer().dimensions();
        let (nw, nh) = downscale_dimensions(orig_w, orig_h, options.max_dimension);
        let mut out = Vec::new();
        let encode_res: Result<(), ImagePrepError> = (|| {
            let mut encoder = GifEncoder::new_with_speed(&mut out, 10);
            encoder
                .set_repeat(Repeat::Infinite)
                .map_err(|e| ImagePrepError::Encode(e.to_string()))?;
            for frame in &frames {
                let delay = frame.delay();
                let resized = if (nw, nh) == (orig_w, orig_h) {
                    frame.buffer().clone()
                } else {
                    image::imageops::resize(frame.buffer(), nw, nh, FilterType::Triangle)
                };
                encoder
                    .encode_frame(Frame::from_parts(resized, 0, 0, delay))
                    .map_err(|e| ImagePrepError::Encode(e.to_string()))?;
            }
            Ok(())
        })();
        if encode_res.is_ok() && out.len() <= options.max_raw_bytes {
            return Ok(Some(PreparedImage {
                bytes: out,
                media_type: "image/gif",
                dimensions: Some((nw, nh)),
                original_dimensions: original_dimensions.or(Some((orig_w, orig_h))),
                compressed: true,
            }));
        }
    }

    if frames.len() > 1 {
        let first_img = DynamicImage::ImageRgba8(frames.into_iter().next().unwrap().into_buffer());
        let orig_dims = original_dimensions.or_else(|| Some(first_img.dimensions()));
        return compress_image(first_img, "image/gif", orig_dims, bytes.len(), options).map(Some);
    }

    Ok(None)
}

fn compress_image(
    img: DynamicImage,
    original_media_type: &'static str,
    original_dimensions: Option<(u32, u32)>,
    original_bytes_len: usize,
    options: ImagePrepOptions,
) -> Result<PreparedImage, ImagePrepError> {
    let base = downscale_to_max_edge(&img, options.max_dimension);
    let base_dims = base.dimensions();

    // Step 2: resize to max edge `max_dimension` keeping format (except oversized PNG -> JPEG).
    let oversized_png =
        original_media_type == "image/png" && original_bytes_len > options.max_raw_bytes;
    if !oversized_png
        && let Ok(encoded) = encode_in_format(&base, original_media_type)
        && encoded.len() <= options.max_raw_bytes
    {
        return Ok(PreparedImage {
            bytes: encoded,
            media_type: original_media_type,
            dimensions: Some(base_dims),
            original_dimensions,
            compressed: true,
        });
    }

    // Step 3: JPEG quality steps [80, 60, 40, 20] at `base` dimensions.
    let base_rgb = composite_onto_white_rgb8(&base);
    let mut last_len = 0usize;
    for &quality in JPEG_QUALITY_STEPS {
        let encoded = encode_jpeg_rgb(&base_rgb, quality)?;
        last_len = encoded.len();
        if encoded.len() <= options.max_raw_bytes {
            return Ok(PreparedImage {
                bytes: encoded,
                media_type: "image/jpeg",
                dimensions: Some(base_dims),
                original_dimensions,
                compressed: true,
            });
        }
    }

    // Step 4: progressive scale reductions [0.75, 0.5, 0.25] + JPEG quality cascade.
    for &scale in PROGRESSIVE_SCALES {
        let sw = ((base_dims.0 as f32) * scale).round().max(1.0) as u32;
        let sh = ((base_dims.1 as f32) * scale).round().max(1.0) as u32;
        let scaled = if (sw, sh) == base_dims {
            base.clone()
        } else {
            base.resize_exact(sw, sh, FilterType::Triangle)
        };
        let scaled_rgb = composite_onto_white_rgb8(&scaled);
        for &quality in JPEG_QUALITY_STEPS {
            let encoded = encode_jpeg_rgb(&scaled_rgb, quality)?;
            last_len = encoded.len();
            if encoded.len() <= options.max_raw_bytes {
                return Ok(PreparedImage {
                    bytes: encoded,
                    media_type: "image/jpeg",
                    dimensions: Some((sw, sh)),
                    original_dimensions,
                    compressed: true,
                });
            }
        }
    }

    // Step 5: fallback max edges [1000, 800, 600, 400, 300, 200] at JPEG q=20.
    for &edge in FALLBACK_MAX_EDGES {
        let fallback = downscale_to_max_edge(&base, edge);
        let fallback_dims = fallback.dimensions();
        let fallback_rgb = composite_onto_white_rgb8(&fallback);
        let encoded = encode_jpeg_rgb(&fallback_rgb, 20)?;
        last_len = encoded.len();
        if encoded.len() <= options.max_raw_bytes {
            return Ok(PreparedImage {
                bytes: encoded,
                media_type: "image/jpeg",
                dimensions: Some(fallback_dims),
                original_dimensions,
                compressed: true,
            });
        }
    }

    Err(ImagePrepError::CannotFitBudget {
        bytes: last_len,
        max_bytes: options.max_raw_bytes,
    })
}

fn downscale_dimensions(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    if max_edge == 0 || (width <= max_edge && height <= max_edge) {
        return (width, height);
    }
    let scale = f64::from(max_edge) / f64::from(width.max(height));
    let nw = ((f64::from(width) * scale).round() as u32)
        .max(1)
        .min(max_edge);
    let nh = ((f64::from(height) * scale).round() as u32)
        .max(1)
        .min(max_edge);
    (nw, nh)
}

fn downscale_to_max_edge(img: &DynamicImage, max_edge: u32) -> DynamicImage {
    let (w, h) = img.dimensions();
    let (nw, nh) = downscale_dimensions(w, h, max_edge);
    if (nw, nh) == (w, h) {
        img.clone()
    } else {
        img.resize_exact(nw, nh, FilterType::Triangle)
    }
}

/// Composite images with alpha onto an opaque white background before JPEG encoding.
fn composite_onto_white_rgb8(img: &DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut rgb = RgbImage::new(w, h);
    for (x, y, px) in rgba.enumerate_pixels() {
        let [r, g, b, a] = px.0;
        let out = if a == 255 {
            [r, g, b]
        } else if a == 0 {
            [255, 255, 255]
        } else {
            let a16 = u16::from(a);
            let inv = 255 - a16;
            [
                ((u16::from(r) * a16 + 255 * inv + 127) / 255) as u8,
                ((u16::from(g) * a16 + 255 * inv + 127) / 255) as u8,
                ((u16::from(b) * a16 + 255 * inv + 127) / 255) as u8,
            ]
        };
        rgb.put_pixel(x, y, image::Rgb(out));
    }
    rgb
}

fn encode_in_format(img: &DynamicImage, media_type: &str) -> Result<Vec<u8>, ImagePrepError> {
    let mut buf = Vec::new();
    match media_type {
        "image/png" => img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png),
        "image/jpeg" => {
            let rgb = composite_onto_white_rgb8(img);
            return encode_jpeg_rgb(&rgb, 85);
        }
        "image/gif" => img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Gif),
        "image/webp" => img.write_to(&mut Cursor::new(&mut buf), ImageFormat::WebP),
        _ => return Err(ImagePrepError::UnsupportedFormat),
    }
    .map_err(|e| ImagePrepError::Encode(e.to_string()))?;
    Ok(buf)
}

fn encode_jpeg_rgb(rgb: &RgbImage, quality: u8) -> Result<Vec<u8>, ImagePrepError> {
    let mut buf = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut buf, quality);
    encoder
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            ExtendedColorType::Rgb8,
        )
        .map_err(|e| ImagePrepError::Encode(e.to_string()))?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba, RgbaImage};

    fn make_noisy_rgba(w: u32, h: u32) -> DynamicImage {
        let img = RgbaImage::from_fn(w, h, |x, y| {
            let v = ((x.wrapping_mul(2654435761) ^ y.wrapping_mul(2246822519)) >> 16) as u8;
            let g = ((x.wrapping_mul(1597334677) ^ y.wrapping_mul(3812015801)) >> 16) as u8;
            let b = ((x.wrapping_mul(974221) ^ y.wrapping_mul(73856093)) >> 16) as u8;
            Rgba([v, g, b, 255])
        });
        DynamicImage::ImageRgba8(img)
    }

    fn encode_test_png(img: &DynamicImage) -> Vec<u8> {
        let mut buf = Vec::new();
        img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .unwrap();
        buf
    }

    fn encode_test_jpeg(img: &DynamicImage, quality: u8) -> Vec<u8> {
        encode_jpeg_rgb(&composite_onto_white_rgb8(img), quality).unwrap()
    }

    fn encode_test_webp(img: &DynamicImage) -> Vec<u8> {
        let mut buf = Vec::new();
        img.write_to(&mut Cursor::new(&mut buf), ImageFormat::WebP)
            .unwrap();
        buf
    }

    #[test]
    fn compliant_image_is_returned_unchanged() {
        let img = make_noisy_rgba(120, 80);
        let raw = encode_test_png(&img);
        let prepared = prepare_image_bytes(&raw, ImagePrepOptions::default()).unwrap();
        assert!(!prepared.compressed);
        assert_eq!(prepared.media_type, "image/png");
        assert_eq!(prepared.dimensions, Some((120, 80)));
        assert_eq!(prepared.original_dimensions, Some((120, 80)));
        assert_eq!(prepared.bytes, raw);
    }

    #[test]
    fn wide_png_within_byte_budget_resizes_keeping_png_format() {
        let img = DynamicImage::ImageRgba8(ImageBuffer::from_pixel(
            2400,
            1200,
            Rgba([40, 80, 160, 255]),
        ));
        let raw = encode_test_png(&img);
        assert!(raw.len() < MAX_IMAGE_RAW_BYTES);

        let prepared = prepare_image_bytes(&raw, ImagePrepOptions::default()).unwrap();
        assert!(prepared.compressed);
        assert_eq!(prepared.media_type, "image/png");
        assert_eq!(prepared.original_dimensions, Some((2400, 1200)));
        assert_eq!(prepared.dimensions, Some((2000, 1000)));
        assert!(prepared.bytes.len() <= MAX_IMAGE_RAW_BYTES);
    }

    #[test]
    fn oversized_png_converts_to_jpeg_within_budget() {
        // 1600x1600 pseudo-random PNG exceeds 3.75 MB raw -> must convert to JPEG <= 3.75 MB.
        let img = make_noisy_rgba(1600, 1600);
        let raw = encode_test_png(&img);
        assert!(
            raw.len() > MAX_IMAGE_RAW_BYTES,
            "expected > 3.75MB raw PNG, got {}",
            raw.len()
        );

        let prepared = prepare_image_bytes(&raw, ImagePrepOptions::default()).unwrap();
        assert!(prepared.compressed);
        assert_eq!(prepared.media_type, "image/jpeg");
        assert!(prepared.bytes.len() <= MAX_IMAGE_RAW_BYTES);
        let (w, h) = prepared.dimensions.unwrap();
        assert!(w <= MAX_IMAGE_DIMENSION && h <= MAX_IMAGE_DIMENSION);
    }

    #[test]
    fn alpha_png_to_jpeg_composites_onto_white() {
        // Top-left transparent, bottom-right opaque red; oversized budget triggers PNG->JPEG.
        let rgba = RgbaImage::from_fn(200, 200, |x, y| {
            if x < 100 && y < 100 {
                Rgba([0, 0, 0, 0])
            } else {
                Rgba([200, 20, 20, 255])
            }
        });
        let raw = encode_test_png(&DynamicImage::ImageRgba8(rgba));
        let opts = ImagePrepOptions {
            max_input_bytes: MAX_INPUT_FILE_BYTES,
            max_raw_bytes: raw.len().saturating_sub(1),
            max_dimension: 200,
        };
        let prepared = prepare_image_bytes(&raw, opts).unwrap();
        assert_eq!(prepared.media_type, "image/jpeg");
        let decoded = image::load_from_memory(&prepared.bytes).unwrap().to_rgb8();
        let corner = decoded.get_pixel(10, 10);
        assert!(
            corner[0] > 240 && corner[1] > 240 && corner[2] > 240,
            "transparent pixels must composite to white, got {corner:?}"
        );
    }

    #[test]
    fn jpeg_quality_and_progressive_scale_cascade_shrinks_under_tight_budget() {
        let img = make_noisy_rgba(1200, 900);
        let raw = encode_test_jpeg(&img, 95);
        // Tight budget forces JPEG quality steps and progressive scaling / fallback edges.
        let opts = ImagePrepOptions {
            max_input_bytes: MAX_INPUT_FILE_BYTES,
            max_raw_bytes: 25_000,
            max_dimension: 2000,
        };
        let prepared = prepare_image_bytes(&raw, opts).unwrap();
        assert!(prepared.compressed);
        assert_eq!(prepared.media_type, "image/jpeg");
        assert!(prepared.bytes.len() <= 25_000);
        let (w, h) = prepared.dimensions.unwrap();
        assert!(w < 1200 && h < 900, "expected downscaled dims, got {w}x{h}");
    }

    #[test]
    fn fallback_edges_trigger_under_extreme_budget() {
        let img = make_noisy_rgba(1800, 1800);
        let raw = encode_test_jpeg(&img, 90);
        let opts = ImagePrepOptions {
            max_input_bytes: MAX_INPUT_FILE_BYTES,
            max_raw_bytes: 3_000,
            max_dimension: 2000,
        };
        let prepared = prepare_image_bytes(&raw, opts).unwrap();
        assert!(prepared.compressed);
        assert_eq!(prepared.media_type, "image/jpeg");
        assert!(prepared.bytes.len() <= 3_000);
        let (w, h) = prepared.dimensions.unwrap();
        assert!(
            w <= 400 && h <= 400,
            "expected fallback small edge, got {w}x{h}"
        );
    }

    #[test]
    fn impossible_budget_returns_cannot_fit_budget() {
        let img = make_noisy_rgba(400, 400);
        let raw = encode_test_jpeg(&img, 90);
        let opts = ImagePrepOptions {
            max_input_bytes: MAX_INPUT_FILE_BYTES,
            max_raw_bytes: 100,
            max_dimension: 2000,
        };
        let err = prepare_image_bytes(&raw, opts).unwrap_err();
        assert!(
            matches!(err, ImagePrepError::CannotFitBudget { .. }),
            "{err:?}"
        );
    }

    #[test]
    fn animated_gif_compliant_is_preserved_and_oversized_is_safely_prepared() {
        // Build a 2-frame animated GIF of 60x40.
        let mut small_gif = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut small_gif);
            enc.set_repeat(Repeat::Infinite).unwrap();
            let f1 = Frame::new(RgbaImage::from_pixel(60, 40, Rgba([255, 0, 0, 255])));
            let f2 = Frame::new(RgbaImage::from_pixel(60, 40, Rgba([0, 255, 0, 255])));
            enc.encode_frames([f1, f2]).unwrap();
        }
        // Compliant animated GIF stays untouched.
        let compliant = prepare_image_bytes(&small_gif, ImagePrepOptions::default()).unwrap();
        assert!(!compliant.compressed);
        assert_eq!(compliant.media_type, "image/gif");
        assert_eq!(compliant.bytes, small_gif);

        // Oversized dimensions trigger safe animated GIF resize keeping GIF format.
        let resized = prepare_image_bytes(
            &small_gif,
            ImagePrepOptions {
                max_input_bytes: MAX_INPUT_FILE_BYTES,
                max_raw_bytes: MAX_IMAGE_RAW_BYTES,
                max_dimension: 30,
            },
        )
        .unwrap();
        assert!(resized.compressed);
        assert_eq!(resized.media_type, "image/gif");
        assert_eq!(resized.dimensions, Some((30, 20)));
        let dec = GifDecoder::new(Cursor::new(&resized.bytes)).unwrap();
        assert_eq!(dec.into_frames().count(), 2);

        // Tight byte budget where animated GIF won't fit safely falls back to JPEG.
        let mut noisy_gif = Vec::new();
        {
            let mut enc = GifEncoder::new_with_speed(&mut noisy_gif, 10);
            enc.set_repeat(Repeat::Infinite).unwrap();
            let f1 = Frame::new(make_noisy_rgba(160, 120).to_rgba8());
            let f2 = Frame::new(make_noisy_rgba(160, 120).to_rgba8());
            enc.encode_frames([f1, f2]).unwrap();
        }
        let budget = noisy_gif.len() / 2;
        let fallback = prepare_image_bytes(
            &noisy_gif,
            ImagePrepOptions {
                max_input_bytes: MAX_INPUT_FILE_BYTES,
                max_raw_bytes: budget,
                max_dimension: 2000,
            },
        )
        .unwrap();
        assert!(fallback.compressed);
        assert_eq!(fallback.media_type, "image/jpeg");
        assert!(fallback.bytes.len() <= budget);
    }

    #[test]
    fn webp_dimension_parsing_and_resize_work() {
        let img = DynamicImage::ImageRgba8(ImageBuffer::from_pixel(
            2400,
            1200,
            Rgba([10, 120, 200, 255]),
        ));
        let raw = encode_test_webp(&img);
        assert_eq!(image_type(&raw), Some("image/webp"));
        assert_eq!(image_size(&raw, "image/webp"), Some((2400, 1200)));

        let prepared = prepare_image_bytes(&raw, ImagePrepOptions::default()).unwrap();
        assert!(prepared.compressed);
        assert_eq!(prepared.dimensions, Some((2000, 1000)));
        assert!(prepared.bytes.len() <= MAX_IMAGE_RAW_BYTES);
    }

    #[test]
    fn path_reader_enforces_20_mib_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("huge.png");
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&path).unwrap();
            f.write_all(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
                .unwrap();
            f.set_len(MAX_INPUT_FILE_BYTES as u64 + 1).unwrap();
        }
        let err = prepare_image_from_path(&path, ImagePrepOptions::default()).unwrap_err();
        assert!(matches!(err, ImagePrepError::TooLarge { .. }), "{err:?}");
    }

    #[test]
    fn token_estimation_and_base64_dimension_helpers_work() {
        assert_eq!(estimate_image_tokens(1500, 1000), 2000);
        assert_eq!(estimate_image_tokens(2000, 2000), 5333);
        assert_eq!(estimate_image_tokens(640, 480), 409);
        assert_eq!(estimate_image_tokens(0, 0), 0);

        let png_bytes = encode_test_png(&make_noisy_rgba(320, 180));
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
        assert_eq!(image_dimensions_from_base64(&b64), Some((320, 180)));
        assert_eq!(
            estimate_image_tokens_from_base64(&b64),
            Some((320 * 180) / 750)
        );

        let data_url = format!("data:image/png;base64,{b64}");
        assert_eq!(image_dimensions_from_base64(&data_url), Some((320, 180)));

        let jpg_bytes = encode_test_jpeg(&make_noisy_rgba(640, 480), 80);
        let jpg_b64 = base64::engine::general_purpose::STANDARD.encode(&jpg_bytes);
        assert_eq!(image_dimensions_from_base64(&jpg_b64), Some((640, 480)));

        // Malformed multi-byte UTF-8 crossing PREFIX_CHARS must return None without panicking.
        let malformed = "é".repeat(50_000);
        assert_eq!(image_dimensions_from_base64(&malformed), None);
    }
}

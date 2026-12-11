//! Thumbnails and review previews. Sources are opened read-only; derived files
//! live only in the app cache.
//!
//! Camera JPEGs are large (20–60 MP). The decoder's DCT scaling decodes them
//! directly at 1/2, 1/4 or 1/8 size, which is several times faster than a full
//! decode followed by a resize.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::{bail, Context, Result};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, RgbImage};

use crate::analyze::{self, Frame, PROXY_LONG_EDGE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DerivedKind {
    Thumb,
    Preview,
}

impl DerivedKind {
    /// Long-edge size in pixels.
    pub fn long_edge(self) -> u32 {
        match self {
            DerivedKind::Thumb => 512,
            DerivedKind::Preview => 2560,
        }
    }

    fn quality(self) -> u8 {
        match self {
            DerivedKind::Thumb => 80,
            DerivedKind::Preview => 88,
        }
    }

    /// The quality asked of Windows' own encoder, whose scale runs lower:
    /// at these settings it matches `quality` with `image`'s encoder
    /// (PSNR within 0.2 dB on 20 R5 frames, files about 10 % larger) and
    /// encodes a preview in 16 ms instead of 94.
    #[cfg(windows)]
    fn system_quality(self) -> u8 {
        match self {
            DerivedKind::Thumb => 87,
            DerivedKind::Preview => 93,
        }
    }
}

/// Writes `destination` from `source`.
pub fn generate(
    source: &Path,
    destination: &Path,
    kind: DerivedKind,
    orientation: u16,
) -> Result<()> {
    generate_set(source, &[(destination, kind)], orientation)
}

/// Writes several sizes from one read of the source. Camera JPEGs are tens of
/// megabytes, so reading each once matters more than the decode itself.
/// Each file goes to a temporary name first so a crash never leaves a
/// half-written image that looks valid.
pub fn generate_set(
    source: &Path,
    outputs: &[(&Path, DerivedKind)],
    orientation: u16,
) -> Result<()> {
    run(source, outputs, orientation, false).map(|_| ())
}

/// Like [`generate_set`], and measures sharpness and exposure on the way
/// down, at the proxy size the quick pass is tuned on. Costs one extra
/// resize, which the smaller outputs then start from.
pub fn generate_and_measure(
    source: &Path,
    outputs: &[(&Path, DerivedKind)],
    orientation: u16,
) -> Result<Frame> {
    run(source, outputs, orientation, true)?.context("image too small to measure")
}

/// Decodes `source` oriented and at proxy size, and measures it. For tools
/// that look at photos without a library.
pub fn measure_source(source: &Path, orientation: u16) -> Result<Frame> {
    generate_and_measure(source, &[], orientation)
}

/// The image the quick pass measures: `source` oriented, decoded at preview
/// size and brought to proxy size the same way the cache job does.
pub fn proxy_source(source: &Path, orientation: u16) -> Result<RgbImage> {
    let preview_edge = DerivedKind::Preview.long_edge();
    let image = apply_orientation(decode_scaled(source, preview_edge)?, orientation);
    let image = fit_long_edge(fit_long_edge(image, preview_edge), PROXY_LONG_EDGE);
    Ok(image.to_rgb8())
}

/// The proxy made from an upright decode already in hand (from
/// [`zoom_source`]), brought down the same way as [`proxy_source`]. When the
/// decoder's scaling gives the same size for both requests, as for a
/// 45-megapixel frame (8192 pixels: half for either), the pixels are the
/// same as [`proxy_source`]'s and the source is decoded once instead of twice.
pub fn proxy_of(decoded: &RgbImage) -> RgbImage {
    let preview_edge = DerivedKind::Preview.long_edge();
    let image = fit_long_edge(DynamicImage::ImageRgb8(decoded.clone()), preview_edge);
    fit_long_edge(image, PROXY_LONG_EDGE).to_rgb8()
}

/// The camera JPEG decoded at up to `long_edge` pixels (the decoders' DCT
/// scaling picks the nearest size at least that long) and turned upright: for
/// looking closely at part of a frame, such as the subject's box.
pub fn zoom_source(source: &Path, orientation: u16, long_edge: u32) -> Result<RgbImage> {
    Ok(apply_orientation(decode_scaled(source, long_edge)?, orientation).to_rgb8())
}

fn run(
    source: &Path,
    outputs: &[(&Path, DerivedKind)],
    orientation: u16,
    measure: bool,
) -> Result<Option<Frame>> {
    let largest = outputs.iter().map(|(_, kind)| kind.long_edge()).max();
    // Measures always come from the preview-sized image, whichever outputs
    // are made, so a photo scores the same as when measured from its preview.
    let preview_edge = DerivedKind::Preview.long_edge();
    let decode_edge = match (largest, measure) {
        (None, false) => return Ok(None),
        (largest, true) => largest.unwrap_or(0).max(preview_edge),
        (Some(largest), false) => largest,
    };
    let mut ordered: Vec<_> = outputs.to_vec();
    ordered.sort_by_key(|(_, kind)| std::cmp::Reverse(kind.long_edge()));

    // Orient once, then shrink step by step from the largest output down,
    // measuring when the chain passes the proxy size.
    let mut image = apply_orientation(decode_scaled(source, decode_edge)?, orientation);
    let focused = if measure {
        crate::afpoints::in_focus_upright(source, orientation)
    } else {
        Vec::new()
    };
    let mut edge = None;
    if measure {
        image = fit_long_edge(image, preview_edge);
        edge = analyze::edge_at(&image, &focused);
    }
    let mut frame: Option<Frame> = None;
    for (destination, kind) in ordered {
        if measure && frame.is_none() && kind.long_edge() < PROXY_LONG_EDGE {
            image = fit_long_edge(image, PROXY_LONG_EDGE);
            frame = analyze::measure_proxy(&image.to_rgb8(), &focused);
        }
        image = fit_long_edge(image, kind.long_edge());
        write_jpeg(&image, destination, kind)?;
    }
    if measure && frame.is_none() {
        frame = analyze::measure_at(image, &focused);
    }
    if let Some(frame) = frame.as_mut() {
        frame.focus_edge = frame.focus.and(edge);
    }
    Ok(frame)
}

/// Whether Windows' own JPEG encoder is tried first. On by default;
/// benchmarks switch it off to compare.
pub static SYSTEM_ENCODER: AtomicBool = AtomicBool::new(true);

/// `image` as JPEG bytes: Windows' own encoder when it is there, which is
/// several times faster, else `image`'s.
fn encode(image: &RgbImage, kind: DerivedKind) -> Result<Vec<u8>> {
    #[cfg(windows)]
    if SYSTEM_ENCODER.load(Ordering::Relaxed) {
        if let Some(bytes) = crate::wic::encode_jpeg(image, kind.system_quality()) {
            return Ok(bytes);
        }
    }
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, kind.quality())
        .encode_image(image)
        .context("encode derived jpeg")?;
    Ok(bytes)
}

fn write_jpeg(image: &DynamicImage, destination: &Path, kind: DerivedKind) -> Result<()> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    // Two writers of the same image (the background job and a preview asked
    // for by the loupe, or a card import) each get their own temporary file.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temporary =
        destination.with_extension(format!("{}.tmp", NEXT.fetch_add(1, Ordering::Relaxed)));
    let bytes = encode(&image.to_rgb8(), kind)?;
    {
        let file =
            File::create(&temporary).with_context(|| format!("create {}", temporary.display()))?;
        let mut writer = BufWriter::new(file);
        writer
            .write_all(&bytes)
            .and_then(|()| writer.flush())
            .with_context(|| format!("write {}", temporary.display()))?;
    }
    if let Err(error) = fs::rename(&temporary, destination) {
        // deletes-own: the cache's own temporary file, which lost the race to a finished one.
        let _ = fs::remove_file(&temporary);
        // The other writer got there first, or its file is being shown.
        if !destination.exists() {
            return Err(error).with_context(|| format!("finalise {}", destination.display()));
        }
    }
    Ok(())
}

/// Whether Windows' own JPEG decoder (Windows Imaging Component) is tried
/// first. On by default; benchmarks switch it off to compare.
pub static SYSTEM_DECODER: AtomicBool = AtomicBool::new(true);

fn decode_scaled(source: &Path, long_edge: u32) -> Result<DynamicImage> {
    let bytes = fs::read(source).with_context(|| format!("open {}", source.display()))?;
    #[cfg(windows)]
    if let Some(image) = crate::nvjpeg::decode_scaled(&bytes, long_edge) {
        return Ok(DynamicImage::ImageRgb8(image));
    }
    #[cfg(windows)]
    if SYSTEM_DECODER.load(Ordering::Relaxed) {
        if let Some(image) = crate::wic::decode_scaled(&bytes, long_edge) {
            return Ok(DynamicImage::ImageRgb8(image));
        }
    }
    let mut decoder = jpeg_decoder::Decoder::new(bytes.as_slice());
    decoder.read_info().context("read jpeg header")?;
    let info = decoder.info().context("jpeg header missing")?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    if width == 0 || height == 0 {
        bail!("jpeg has no pixels");
    }
    // Ask for the smallest DCT scale that is still at least `long_edge` long.
    let ratio = f64::from(long_edge) / f64::from(width.max(height));
    if ratio < 1.0 {
        let request = |side: u32| {
            (f64::from(side) * ratio)
                .ceil()
                .clamp(1.0, f64::from(u16::MAX)) as u16
        };
        decoder
            .scale(request(width), request(height))
            .context("scale jpeg")?;
    }
    let pixels = decoder.decode().context("decode jpeg")?;
    let info = decoder.info().context("jpeg header missing")?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    let image = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            RgbImage::from_raw(width, height, pixels).map(DynamicImage::ImageRgb8)
        }
        jpeg_decoder::PixelFormat::L8 => {
            GrayImage::from_raw(width, height, pixels).map(DynamicImage::ImageLuma8)
        }
        jpeg_decoder::PixelFormat::L16 => {
            let gray: Vec<u8> = pixels
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| pair[0])
                .collect();
            GrayImage::from_raw(width, height, gray).map(DynamicImage::ImageLuma8)
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            let rgb: Vec<u8> = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|cmyk| {
                    let k = u16::from(cmyk[3]);
                    [0, 1, 2].map(|index| ((u16::from(cmyk[index]) * k) / 255) as u8)
                })
                .collect();
            RgbImage::from_raw(width, height, rgb).map(DynamicImage::ImageRgb8)
        }
    };
    image.context("decoded buffer has the wrong size")
}

/// Shrinks `image` so its long edge is `long_edge` (never enlarges), with a
/// triangle (bilinear) filter widened to the scale, as `image`'s Triangle
/// resize does, but with SIMD: about ten times the speed.
pub fn fit_long_edge(image: DynamicImage, long_edge: u32) -> DynamicImage {
    let (width, height) = (image.width(), image.height());
    if width.max(height) <= long_edge {
        return image;
    }
    let scaled = |side: u32, long: u32| {
        ((u64::from(side) * u64::from(long_edge) + u64::from(long) / 2) / u64::from(long)).max(1)
            as u32
    };
    let (new_width, new_height) = if width >= height {
        (long_edge, scaled(height, width))
    } else {
        (scaled(width, height), long_edge)
    };
    let options = fast_image_resize::ResizeOptions::new().resize_alg(
        fast_image_resize::ResizeAlg::Convolution(fast_image_resize::FilterType::Bilinear),
    );
    let mut resizer = fast_image_resize::Resizer::new();
    match image {
        DynamicImage::ImageRgb8(_) | DynamicImage::ImageLuma8(_) => {
            let mut resized = match image {
                DynamicImage::ImageRgb8(_) => DynamicImage::new_rgb8(new_width, new_height),
                _ => DynamicImage::new_luma8(new_width, new_height),
            };
            match resizer.resize(&image, &mut resized, &options) {
                Ok(()) => resized,
                // Not expected for these two pixel types; fall back rather than fail.
                Err(_) => image.resize_exact(new_width, new_height, FilterType::Triangle),
            }
        }
        other => other.resize_exact(new_width, new_height, FilterType::Triangle),
    }
}

pub fn apply_orientation(image: DynamicImage, orientation: u16) -> DynamicImage {
    match orientation {
        2 => image.fliph(),
        3 => image.rotate180(),
        4 => image.flipv(),
        5 => image.rotate90().fliph(),
        6 => image.rotate90(),
        7 => image.rotate270().fliph(),
        8 => image.rotate270(),
        _ => image,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageReader, Rgb};

    fn write_test_jpeg(path: &Path, width: u32, height: u32) {
        let image = RgbImage::from_fn(width, height, |x, y| {
            Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        image.save(path).unwrap();
    }

    #[test]
    fn thumbnail_fits_the_long_edge_and_keeps_the_aspect_ratio() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("big.jpg");
        let destination = dir.path().join("cache/ab/big_t.jpg");
        write_test_jpeg(&source, 3000, 2000);

        generate(&source, &destination, DerivedKind::Thumb, 1).unwrap();
        let thumb = ImageReader::open(&destination).unwrap().decode().unwrap();
        assert_eq!((thumb.width(), thumb.height()), (512, 341));
        assert!(!destination.with_extension("tmp").exists());
    }

    #[test]
    fn rotates_portrait_orientation_and_never_upscales() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("small.jpg");
        let destination = dir.path().join("small_p.jpg");
        write_test_jpeg(&source, 400, 300);

        generate(&source, &destination, DerivedKind::Preview, 6).unwrap();
        let preview = ImageReader::open(&destination).unwrap().decode().unwrap();
        assert_eq!((preview.width(), preview.height()), (300, 400));
    }

    #[test]
    fn source_bytes_are_unchanged_after_generation() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("src.jpg");
        write_test_jpeg(&source, 1200, 800);
        let before = fs::read(&source).unwrap();
        generate(&source, &dir.path().join("t.jpg"), DerivedKind::Thumb, 1).unwrap();
        generate(&source, &dir.path().join("p.jpg"), DerivedKind::Preview, 1).unwrap();
        assert_eq!(before, fs::read(&source).unwrap());
    }

    #[test]
    fn one_read_writes_both_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("src.jpg");
        write_test_jpeg(&source, 4000, 3000);
        let (thumb, preview) = (dir.path().join("t.jpg"), dir.path().join("p.jpg"));
        generate_set(
            &source,
            &[
                (&thumb, DerivedKind::Thumb),
                (&preview, DerivedKind::Preview),
            ],
            8,
        )
        .unwrap();
        let thumb = ImageReader::open(&thumb).unwrap().decode().unwrap();
        let preview = ImageReader::open(&preview).unwrap().decode().unwrap();
        assert_eq!((thumb.width(), thumb.height()), (384, 512));
        assert_eq!((preview.width(), preview.height()), (1920, 2560));
    }

    #[test]
    fn measuring_on_the_way_down_matches_measuring_the_preview() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("src.jpg");
        RgbImage::from_fn(4000, 3000, |x, y| {
            let value = if (x / 5 + y / 7) % 2 == 0 { 30 } else { 220 };
            Rgb([value, value, (x % 256) as u8])
        })
        .save(&source)
        .unwrap();
        let (thumb, preview) = (dir.path().join("t.jpg"), dir.path().join("p.jpg"));
        let frame = generate_and_measure(
            &source,
            &[
                (&thumb, DerivedKind::Thumb),
                (&preview, DerivedKind::Preview),
            ],
            1,
        )
        .unwrap();
        assert!(thumb.exists() && preview.exists());
        // From the cached preview (JPEG-compressed once more) the numbers
        // stay close: within 5 %.
        let again = analyze::measure_preview(&preview).unwrap();
        assert!((again.peak - frame.peak).abs() <= frame.peak * 0.05);
        assert!((again.whole - frame.whole).abs() <= frame.whole * 0.05);
        // Without outputs the source is still measured at proxy size.
        let alone = measure_source(&source, 1).unwrap();
        assert!((alone.peak - frame.peak).abs() <= frame.peak * 0.05);
    }

    #[test]
    fn the_proxy_of_the_close_decode_is_the_proxy_of_the_source() {
        // As wide as a 45-megapixel frame, so half size is what both the
        // proxy (2560) and the close look (4096) ask the decoder for.
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("src.jpg");
        RgbImage::from_fn(8192, 600, |x, y| {
            let value = if (x / 9 + y / 13) % 2 == 0 { 40 } else { 210 };
            Rgb([value, (y % 256) as u8, (x % 256) as u8])
        })
        .save(&source)
        .unwrap();
        for orientation in [1, 6] {
            let zoom = zoom_source(&source, orientation, 4096).unwrap();
            assert_eq!(zoom.width().max(zoom.height()), 4096);
            assert_eq!(
                proxy_of(&zoom),
                proxy_source(&source, orientation).unwrap(),
                "orientation {orientation}"
            );
        }
    }

    #[test]
    fn corrupt_jpeg_is_an_error_not_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("bad.jpg");
        fs::write(&source, b"\xFF\xD8garbage").unwrap();
        assert!(generate(&source, &dir.path().join("t.jpg"), DerivedKind::Thumb, 1).is_err());
    }
}

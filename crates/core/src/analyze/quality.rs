//! Sharpness and exposure measures, ported from v1's `quality.py` (kept in
//! `reference/ai-worker`). The tests compare against numbers that code
//! produced, so thresholds tuned on v1 keep their meaning.

use image::RgbImage;
use serde::Serialize;

/// Long edge of the image the measures are taken on. Sharpness numbers
/// depend on scale, so this must not change without re-tuning the presets.
pub const PROXY_LONG_EDGE: u32 = 1600;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quality {
    pub width: u32,
    pub height: u32,
    /// Variance of the 4-neighbour Laplacian: higher is sharper.
    pub laplacian_variance: f64,
    /// Mean squared central-difference gradient.
    pub tenengrad: f64,
    pub luminance_mean: f64,
    /// Standard deviation of luminance.
    pub contrast: f64,
    /// Share of pixels at 5 or below.
    pub shadow_clip: f64,
    /// Share of pixels at 250 or above.
    pub highlight_clip: f64,
}

/// What the quick pass measures on every photo, in one sweep of the pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    /// Laplacian variance of the whole frame (v1's global focus).
    pub whole: f64,
    /// Laplacian variance of the sharpest tile. A sharp subject on a blurred
    /// background (shallow focus, panning) scores high here even when the
    /// whole frame does not; a frame with nothing sharp anywhere scores low.
    pub peak: f64,
    pub shadow_clip: f64,
    pub highlight_clip: f64,
    /// Sharpness in the weakest direction at the best tile: the smaller
    /// eigenvalue of a tile's Sobel structure tensor per pixel (Shi and
    /// Tomasi's corner strength), on Rec. 709 luminance. Motion blur leaves
    /// edges along one direction only and this near zero, so it tells a pan
    /// that held the car (thousands) from one that smeared it (hundreds),
    /// which `peak` cannot: the streaks are sharp across.
    pub crisp: f64,
    /// Sharpness at the AF points the camera reports in focus
    /// (`analyze::focus`); `None` when the photo names none.
    pub focus: Option<f64>,
    /// Where those AF points are: the box around them, as upright shares
    /// of the frame (left, top, width, height).
    pub focus_box: Option<[f32; 4]>,
    /// Whether it is sharp there, whatever the texture (`focus::edge`, at
    /// preview size): under about 1.6 blurred or smeared, from about 2.4 sharp.
    pub focus_edge: Option<f64>,
}

/// Tiles are about this many proxy pixels on a side: 8 × 5 on a 3:2 frame.
const TILE: u32 = 200;

/// Measures sharpness (whole frame and sharpest tile) and clipping.
/// `None` when the image is under 3 pixels on a side.
pub fn measure_frame(image: &RgbImage) -> Option<Frame> {
    let (width, height) = image.dimensions();
    if width < 3 || height < 3 {
        return None;
    }
    let gray = luminance(image);
    // Rec. 709 luminance for the gradients, as `profile` and the card use.
    let luma: Vec<f32> = image
        .pixels()
        .map(|pixel| {
            let [r, g, b] = pixel.0;
            0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)
        })
        .collect();
    let w = width as usize;
    let columns = (width as f32 / TILE as f32).round().max(1.0) as u32;
    let rows = (height as f32 / TILE as f32).round().max(1.0) as u32;
    let tile_of: Vec<usize> = (0..width)
        .map(|x| (x * columns / width).min(columns - 1) as usize)
        .collect();
    // Per tile: count, sum and sum of squares of the Laplacian, then the
    // structure tensor (gx², gy², gx·gy).
    let mut tiles = vec![(0u32, 0.0f64, 0.0f64); (columns * rows) as usize];
    let mut tensors = vec![[0.0f64; 3]; (columns * rows) as usize];
    let (mut sum, mut squares) = (0.0, 0.0);
    for y in 1..height as usize - 1 {
        let row = (y as u32 * rows / height).min(rows - 1) as usize * columns as usize;
        let (above, here, below) = (
            &gray[(y - 1) * w..y * w],
            &gray[y * w..(y + 1) * w],
            &gray[(y + 1) * w..(y + 2) * w],
        );
        let (up, middle, down) = (
            &luma[(y - 1) * w..y * w],
            &luma[y * w..(y + 1) * w],
            &luma[(y + 1) * w..(y + 2) * w],
        );
        for x in 1..w - 1 {
            let laplacian = f64::from(above[x])
                + f64::from(below[x])
                + f64::from(here[x - 1])
                + f64::from(here[x + 1])
                - 4.0 * f64::from(here[x]);
            sum += laplacian;
            squares += laplacian * laplacian;
            let index = row + tile_of[x];
            let tile = &mut tiles[index];
            tile.0 += 1;
            tile.1 += laplacian;
            tile.2 += laplacian * laplacian;
            let gx = (up[x + 1] + 2.0 * middle[x + 1] + down[x + 1])
                - (up[x - 1] + 2.0 * middle[x - 1] + down[x - 1]);
            let gy =
                (down[x - 1] + 2.0 * down[x] + down[x + 1]) - (up[x - 1] + 2.0 * up[x] + up[x + 1]);
            let (gx, gy) = (f64::from(gx), f64::from(gy));
            let tensor = &mut tensors[index];
            tensor[0] += gx * gx;
            tensor[1] += gy * gy;
            tensor[2] += gx * gy;
        }
    }
    let variance = |count: f64, sum: f64, squares: f64| {
        let mean = sum / count;
        (squares / count - mean * mean).max(0.0)
    };
    let inner = f64::from(width - 2) * f64::from(height - 2);
    let peak = tiles
        .iter()
        .filter(|tile| tile.0 > 0)
        .map(|tile| variance(f64::from(tile.0), tile.1, tile.2))
        .fold(0.0, f64::max);
    let crisp = tiles
        .iter()
        .zip(&tensors)
        .filter(|(tile, _)| tile.0 > 0)
        .map(|(tile, [xx, yy, xy])| {
            let spread = ((xx - yy) * (xx - yy) + 4.0 * xy * xy).sqrt();
            ((xx + yy - spread) / 2.0).max(0.0) / f64::from(tile.0)
        })
        .fold(0.0, f64::max);
    let count = gray.len() as f64;
    Some(Frame {
        crisp,
        focus: None,
        focus_box: None,
        focus_edge: None,
        whole: variance(inner, sum, squares),
        peak,
        shadow_clip: gray.iter().filter(|value| **value <= 5.0).count() as f64 / count,
        highlight_clip: gray.iter().filter(|value| **value >= 250.0).count() as f64 / count,
    })
}

/// Luminance with the weights v1 used (ITU-R BT.601).
pub fn luminance(image: &RgbImage) -> Vec<f32> {
    image
        .pixels()
        .map(|pixel| {
            let [r, g, b] = pixel.0;
            f32::from(r) * 0.299 + f32::from(g) * 0.587 + f32::from(b) * 0.114
        })
        .collect()
}

/// Measures a whole image. `None` when it is too small (under 3 pixels on a side).
pub fn measure(image: &RgbImage) -> Option<Quality> {
    let (width, height) = image.dimensions();
    measure_gray(&luminance(image), width, height, (0, 0, width, height))
}

/// Measures the part of an image inside `box` (left, top, right, bottom in
/// pixels), rounded the way v1 rounded it. `None` when the part is under 24
/// pixels on a side: too small to judge.
pub fn measure_crop(gray: &[f32], width: u32, height: u32, area: [f32; 4]) -> Option<Quality> {
    let round = |value: f32| f64::from(value).round_ties_even();
    let (w, h) = (f64::from(width), f64::from(height));
    let left = round(area[0]).clamp(0.0, w - 1.0);
    let top = round(area[1]).clamp(0.0, h - 1.0);
    let right = round(area[2]).clamp(left + 1.0, w);
    let bottom = round(area[3]).clamp(top + 1.0, h);
    let crop = (left as u32, top as u32, right as u32, bottom as u32);
    if crop.2 - crop.0 < 24 || crop.3 - crop.1 < 24 {
        return None;
    }
    measure_gray(gray, width, height, crop)
}

fn measure_gray(
    gray: &[f32],
    width: u32,
    height: u32,
    (left, top, right, bottom): (u32, u32, u32, u32),
) -> Option<Quality> {
    let (crop_width, crop_height) = (right - left, bottom - top);
    if crop_width < 3 || crop_height < 3 || gray.len() < (width * height) as usize {
        return None;
    }
    let at = |x: u32, y: u32| f64::from(gray[(y * width + x) as usize]);

    let (mut sum, mut sum_squares, mut shadows, mut highlights) = (0.0, 0.0, 0usize, 0usize);
    for y in top..bottom {
        for x in left..right {
            let value = at(x, y);
            sum += value;
            sum_squares += value * value;
            shadows += usize::from(value <= 5.0);
            highlights += usize::from(value >= 250.0);
        }
    }
    let count = f64::from(crop_width) * f64::from(crop_height);
    let mean = sum / count;

    let (mut laplacian_sum, mut laplacian_squares, mut gradient) = (0.0, 0.0, 0.0);
    for y in top + 1..bottom - 1 {
        for x in left + 1..right - 1 {
            let centre = at(x, y);
            let laplacian =
                at(x, y - 1) + at(x, y + 1) + at(x - 1, y) + at(x + 1, y) - 4.0 * centre;
            laplacian_sum += laplacian;
            laplacian_squares += laplacian * laplacian;
            let gx = at(x + 1, y) - at(x - 1, y);
            let gy = at(x, y + 1) - at(x, y - 1);
            gradient += gx * gx + gy * gy;
        }
    }
    let inner = f64::from(crop_width - 2) * f64::from(crop_height - 2);
    let laplacian_mean = laplacian_sum / inner;

    Some(Quality {
        width: crop_width,
        height: crop_height,
        laplacian_variance: (laplacian_squares / inner - laplacian_mean * laplacian_mean).max(0.0),
        tenengrad: gradient / inner,
        luminance_mean: mean,
        contrast: (sum_squares / count - mean * mean).max(0.0).sqrt(),
        shadow_clip: shadows as f64 / count,
        highlight_clip: highlights as f64 / count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pattern v1's numbers were computed on (see the module comment).
    fn pattern() -> RgbImage {
        RgbImage::from_fn(64, 48, |x, y| {
            image::Rgb([
                ((x * 7 + y * 3) % 256) as u8,
                ((x * x + y * 13) % 256) as u8,
                (((x ^ y) * 5) % 256) as u8,
            ])
        })
    }

    fn close(actual: f64, expected: f64) {
        let tolerance = expected.abs() * 1e-5 + 1e-6;
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} differs from v1's {expected}"
        );
    }

    #[test]
    fn whole_image_measures_match_v1() {
        // From reference/ai-worker: measure_quality on the same pattern.
        let quality = measure(&pattern()).unwrap();
        assert_eq!((quality.width, quality.height), (64, 48));
        close(quality.laplacian_variance, 18429.587890625);
        close(quality.tenengrad, 6351.60986328125);
        close(quality.luminance_mean, 126.12992095947266);
        close(quality.contrast, 49.596160888671875);
        close(quality.shadow_clip, 0.0009765625);
        close(quality.highlight_clip, 0.0);
    }

    #[test]
    fn crop_measures_match_v1_including_its_rounding() {
        // measure_crop(image, (10.4, 5.6, 45.2, 40.0)) in v1: 35 × 34 pixels.
        let image = pattern();
        let gray = luminance(&image);
        let quality = measure_crop(&gray, 64, 48, [10.4, 5.6, 45.2, 40.0]).unwrap();
        assert_eq!((quality.width, quality.height), (35, 34));
        close(quality.laplacian_variance, 17278.45703125);
        close(quality.tenengrad, 7647.37451171875);
        close(quality.luminance_mean, 123.44542694091797);
        close(quality.contrast, 49.65409469604492);
        close(quality.shadow_clip, 0.0008403361344537816);
        // Under 24 pixels wide: too small to judge, as in v1.
        assert_eq!(measure_crop(&gray, 64, 48, [0.0, 0.0, 20.0, 30.0]), None);
    }

    #[test]
    fn the_quick_pass_agrees_with_v1_on_the_whole_frame() {
        let image = pattern();
        let frame = measure_frame(&image).unwrap();
        let quality = measure(&image).unwrap();
        close(frame.whole, quality.laplacian_variance);
        close(frame.shadow_clip, quality.shadow_clip);
        close(frame.highlight_clip, quality.highlight_clip);
        assert!(frame.peak >= frame.whole * 0.5);
    }

    #[test]
    fn a_sharp_subject_on_a_blurred_background_keeps_a_high_peak() {
        // A blurred frame with one sharp patch: the whole frame scores low,
        // the sharpest tile scores like the sharp original.
        let sharp = RgbImage::from_fn(1600, 1067, |x, y| {
            let value = if (x / 3 + y / 3) % 2 == 0 { 40 } else { 210 };
            image::Rgb([value, value, value])
        });
        let mut mixed = image::imageops::blur(&sharp, 6.0);
        for y in 400..600 {
            for x in 600..800 {
                mixed.put_pixel(x, y, *sharp.get_pixel(x, y));
            }
        }
        let blurred = measure_frame(&image::imageops::blur(&sharp, 6.0)).unwrap();
        let mixed = measure_frame(&mixed).unwrap();
        let sharp = measure_frame(&sharp).unwrap();
        assert!(mixed.whole < sharp.whole / 5.0);
        assert!(mixed.peak > sharp.peak * 0.5);
        assert!(blurred.peak < sharp.peak / 20.0);
    }

    #[test]
    fn a_flat_image_has_no_sharpness_and_a_blurred_one_less_than_the_original() {
        let flat = RgbImage::from_pixel(40, 40, image::Rgb([128, 128, 128]));
        assert_eq!(measure(&flat).unwrap().laplacian_variance, 0.0);
        let sharp = pattern();
        let blurred = image::imageops::blur(&sharp, 2.0);
        assert!(
            measure(&blurred).unwrap().laplacian_variance
                < measure(&sharp).unwrap().laplacian_variance / 4.0
        );
        assert_eq!(measure(&RgbImage::new(2, 10)), None);
    }

    #[test]
    fn crisp_tells_sharp_every_way_from_sharp_one_way_and_matches_the_profile() {
        // Squares: edges both ways. Stripes: edges one way only, like a car
        // smeared along a pan, and just as sharp across.
        let squares = RgbImage::from_fn(400, 300, |x, y| {
            let on = (x / 8 + y / 8) % 2 == 0;
            image::Rgb(if on { [220, 220, 220] } else { [30, 30, 30] })
        });
        let stripes = RgbImage::from_fn(400, 300, |_, y| {
            let on = (y / 8) % 2 == 0;
            image::Rgb(if on { [220, 220, 220] } else { [30, 30, 30] })
        });
        let (sharp, smeared) = (
            measure_frame(&squares).unwrap(),
            measure_frame(&stripes).unwrap(),
        );
        assert!(sharp.crisp > 1000.0, "{}", sharp.crisp);
        assert!(smeared.crisp < 1.0, "{}", smeared.crisp);
        assert!(
            smeared.peak > 1000.0,
            "the sharpest tile alone cannot tell them apart"
        );
        for image in [&squares, &stripes] {
            let profiled = super::super::profile::profile(image).unwrap().crisp;
            assert_eq!(measure_frame(image).unwrap().crisp, profiled);
        }
    }
}

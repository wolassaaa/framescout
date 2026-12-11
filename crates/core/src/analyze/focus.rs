//! How sharp the photo is where the camera focused: the Laplacian variance
//! inside the AF points it reports in focus (`afpoints`), on the same proxy
//! the quick pass measures. The sharpest tile of the frame (`Frame::peak`)
//! is often the background or a fence; the AF points sit on what the camera
//! tracked, so a car that is soft where the camera aimed scores low here
//! however sharp the grandstand behind it is.
//!
//! Checked on bursts of the F1 library whose detector scores tied at the
//! top (2026-12-11): ranked by this, the best frame on the 1600-pixel proxy
//! was the one ranked best at full resolution in 10 bursts of 10, and by
//! eye the frames that ranked last were the smeared ones and the ones whose
//! point had slid off the car.

use image::RgbImage;

use super::quality::luminance;
use crate::afpoints::Area;

/// An AF point smaller than this many proxy pixels on a side is not measured.
const SMALLEST: u32 = 8;

/// The sharpness at the AF points in focus, as upright shares of `image`.
/// With many points (whole-area tracking) the sharper half is taken, the
/// subject, rather than the odd point that fell on the sky: the median of
/// that half. `None` without points to measure.
pub fn measure(image: &RgbImage, areas: &[Area]) -> Option<f64> {
    if areas.is_empty() {
        return None;
    }
    let (width, height) = image.dimensions();
    let gray = luminance(image);
    let mut values: Vec<f64> = areas
        .iter()
        .filter_map(|area| laplacian_variance(&gray, width, height, *area))
        .collect();
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let sharper = &values[values.len() / 2..];
    Some(sharper[sharper.len() / 2])
}

/// Tiles `edge` judges, in preview pixels, and how far apart they start.
const EDGE_TILE: usize = 32;
const EDGE_STEP: usize = 16;

/// A tile whose luminance varies less than this (variance) is flat: there
/// is no edge in it to judge.
const EDGE_FLAT: f64 = 60.0;

/// Whether the photo is sharp where the camera focused, as a number that
/// does not depend on how much texture or contrast is there: per tile of the
/// region around the AF points, the gradient energy in the tile's weakest
/// direction (the smaller eigenvalue of its Sobel structure tensor) over
/// the tile's luminance variance, and the mean of the best tenth of tiles.
/// An edge blurred over σ pixels scores about 1/σ², and a smear leaves the
/// weakest direction near nothing, so both kinds of blur read low whatever
/// the subject. `image` is the preview (2560 pixels on the long edge): the
/// size the person judges at, and the size `SOFT` and `BLURRED` in the
/// interface are tuned on.
///
/// `focus` ranks a burst but cannot say whether its best frame is sharp:
/// a Laplacian variance mostly counts texture, so a smeared car with
/// lettering outscores a sharp one in plain livery. On 64 frames of 3.14
/// (2026-12-11), looked at side by side at preview size, every frame under
/// 1.6 here was smeared or out of focus, nearly every frame from 2.4 up was
/// sharp, and between were soft ones, sharp faces and plain liveries (little
/// edge to judge). A fence in front of the car scores the fence: those
/// frames read sharp. A car, hard edges everywhere, reads higher than a
/// face at the same sharpness: the interface draws its lines per subject
/// (`rank.ts`), a car's higher (2.2 and 3.2, after 356 more frames).
pub fn edge(image: &RgbImage, areas: &[Area]) -> Option<f64> {
    let [left, top, width, height] = bounds(areas)?;
    let (image_width, image_height) = (image.width() as f32, image.height() as f32);
    let (cx, cy) = (
        (left + width / 2.0) * image_width,
        (top + height / 2.0) * image_height,
    );
    let half = (width * image_width / 2.0)
        .max(height * image_height / 2.0)
        .max(48.0);
    let clamp = |value: f32, size: f32| value.round().clamp(0.0, size) as usize;
    let (x0, x1) = (clamp(cx - half, image_width), clamp(cx + half, image_width));
    let (y0, y1) = (
        clamp(cy - half, image_height),
        clamp(cy + half, image_height),
    );
    edge_in(image, [x0, y0, x1, y1])
}

/// `edge` over the whole of `image`: the subject's box cut out at preview
/// size, to judge the subject itself wherever the camera's points fell. On
/// 120 cars of 3.15 looked at side by side (2026-12-12) a car's lines held
/// here too: under 2.2 smeared, from 3.2 sharp, unless a fence stood in
/// front, whose wire reads 5 to 9 over a car blurred behind it. That is
/// what the CLIP judge (`clip`) is for.
pub fn edge_whole(image: &RgbImage) -> Option<f64> {
    edge_in(
        image,
        [0, 0, image.width() as usize, image.height() as usize],
    )
}

/// `edge` over the pixels `[x0, x1)` by `[y0, y1)`.
fn edge_in(image: &RgbImage, [x0, y0, x1, y1]: [usize; 4]) -> Option<f64> {
    let (w, h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    if w < EDGE_TILE || h < EDGE_TILE {
        return None;
    }
    let gray: Vec<f64> = (y0..y1)
        .flat_map(|y| {
            (x0..x1).map(move |x| {
                let [r, g, b] = image.get_pixel(x as u32, y as u32).0;
                0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)
            })
        })
        .collect();
    let at = |x: usize, y: usize| gray[y * w + x];
    // Sobel gradients, zero on the region's border.
    let mut gx = vec![0.0; w * h];
    let mut gy = vec![0.0; w * h];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            gx[y * w + x] = (at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1))
                - (at(x - 1, y - 1) + 2.0 * at(x - 1, y) + at(x - 1, y + 1));
            gy[y * w + x] = (at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1))
                - (at(x - 1, y - 1) + 2.0 * at(x, y - 1) + at(x + 1, y - 1));
        }
    }
    let mut values = Vec::new();
    for ty in (0..=h - EDGE_TILE).step_by(EDGE_STEP) {
        for tx in (0..=w - EDGE_TILE).step_by(EDGE_STEP) {
            let (mut sum, mut squares) = (0.0, 0.0);
            for y in ty..ty + EDGE_TILE {
                for x in tx..tx + EDGE_TILE {
                    let value = at(x, y);
                    sum += value;
                    squares += value * value;
                }
            }
            let count = (EDGE_TILE * EDGE_TILE) as f64;
            let variance = squares / count - (sum / count) * (sum / count);
            if variance < EDGE_FLAT {
                continue;
            }
            let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
            for y in ty + 1..ty + EDGE_TILE - 1 {
                for x in tx + 1..tx + EDGE_TILE - 1 {
                    let (dx, dy) = (gx[y * w + x], gy[y * w + x]);
                    xx += dx * dx;
                    yy += dy * dy;
                    xy += dx * dy;
                }
            }
            let inner = ((EDGE_TILE - 2) * (EDGE_TILE - 2)) as f64;
            let (xx, yy, xy) = (xx / inner, yy / inner, xy / inner);
            let spread = ((xx - yy) * (xx - yy) + 4.0 * xy * xy).sqrt();
            values.push(((xx + yy - spread) / 2.0).max(0.0) / variance);
        }
    }
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| b.total_cmp(a));
    let best = &values[..(values.len() / 10).max(1)];
    Some(best.iter().sum::<f64>() / best.len() as f64)
}

/// The box around `areas` (left, top, width, height); `None` without any.
pub fn bounds(areas: &[Area]) -> Option<[f32; 4]> {
    let left = areas.iter().map(|a| a[0]).reduce(f32::min)?;
    let top = areas.iter().map(|a| a[1]).reduce(f32::min)?;
    let right = areas.iter().map(|a| a[0] + a[2]).reduce(f32::max)?;
    let bottom = areas.iter().map(|a| a[1] + a[3]).reduce(f32::max)?;
    Some([left, top, right - left, bottom - top])
}

fn laplacian_variance(gray: &[f32], width: u32, height: u32, area: Area) -> Option<f64> {
    let [l, t, w, h] = area;
    let pixel = |share: f32, size: u32| ((share * size as f32).round().max(0.0) as u32).min(size);
    let (left, top) = (pixel(l, width), pixel(t, height));
    let (right, bottom) = (pixel(l + w, width), pixel(t + h, height));
    if right < left + SMALLEST || bottom < top + SMALLEST {
        return None;
    }
    let at = |x: u32, y: u32| f64::from(gray[(y * width + x) as usize]);
    let (mut sum, mut squares, mut count) = (0.0, 0.0, 0.0);
    for y in top + 1..bottom - 1 {
        for x in left + 1..right - 1 {
            let value = at(x, y - 1) + at(x, y + 1) + at(x - 1, y) + at(x + 1, y) - 4.0 * at(x, y);
            sum += value;
            squares += value * value;
            count += 1.0;
        }
    }
    let mean = sum / count;
    Some((squares / count - mean * mean).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// Fine stripes on the right half, flat grey on the left.
    fn half_sharp() -> RgbImage {
        RgbImage::from_fn(200, 100, |x, _| {
            if x >= 100 && x % 2 == 0 {
                Rgb([255, 255, 255])
            } else {
                Rgb([100, 100, 100])
            }
        })
    }

    #[test]
    fn measures_where_the_camera_focused_not_the_sharpest_part() {
        let image = half_sharp();
        let on_flat = measure(&image, &[[0.1, 0.2, 0.2, 0.4]]).unwrap();
        let on_stripes = measure(&image, &[[0.6, 0.2, 0.2, 0.4]]).unwrap();
        assert_eq!(on_flat, 0.0);
        assert!(on_stripes > 1000.0);
    }

    #[test]
    fn many_points_are_judged_by_their_sharper_half() {
        let image = half_sharp();
        let stripes = [0.6, 0.2, 0.2, 0.4];
        let flat = [0.1, 0.2, 0.2, 0.4];
        let mostly_flat = measure(&image, &[flat, flat, stripes, stripes]).unwrap();
        assert!(mostly_flat > 1000.0);
    }

    #[test]
    fn the_box_holds_every_point() {
        let found = bounds(&[[0.1, 0.2, 0.1, 0.1], [0.5, 0.1, 0.2, 0.3]]).unwrap();
        let expected = [0.1, 0.1, 0.6, 0.3];
        assert!(
            found
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-6),
            "{found:?}"
        );
        assert_eq!(bounds(&[]), None);
    }

    /// A checkerboard of 16-pixel squares, box-blurred over `blur` pixels both ways
    /// (or along x only when `smear`).
    fn checks(blur: u32, smear: bool) -> RgbImage {
        let sharp = |x: u32, y: u32| {
            if (x / 16 + y / 16).is_multiple_of(2) {
                200.0
            } else {
                50.0
            }
        };
        RgbImage::from_fn(256, 256, |x, y| {
            let mut sum = 0.0;
            let mut count = 0.0;
            for dy in 0..blur.max(1) {
                for dx in 0..blur.max(1) {
                    if smear && dy > 0 {
                        continue;
                    }
                    sum += sharp(x + dx, y + if smear { 0 } else { dy });
                    count += 1.0;
                }
            }
            let value = (sum / count) as u8;
            Rgb([value, value, value])
        })
    }

    #[test]
    fn edge_reads_blur_and_smear_whatever_the_contrast() {
        let area = [[0.3, 0.3, 0.4, 0.4]];
        let sharp = edge(&checks(1, false), &area).unwrap();
        let blurred = edge(&checks(8, false), &area).unwrap();
        let smeared = edge(&checks(16, true), &area).unwrap();
        assert!(sharp > 3.0, "{sharp}");
        assert!(blurred < sharp / 2.0, "{blurred} {sharp}");
        assert!(smeared < sharp / 2.0, "{smeared} {sharp}");
        // Halving the contrast leaves it as it was.
        let mut faint = checks(1, false);
        for pixel in faint.pixels_mut() {
            pixel.0 = pixel.0.map(|v| v / 2);
        }
        let faint = edge(&faint, &area).unwrap();
        assert!((faint - sharp).abs() < sharp * 0.05, "{faint} {sharp}");
    }

    #[test]
    fn edge_needs_points_and_something_not_flat() {
        assert_eq!(edge(&checks(1, false), &[]), None);
        let flat = RgbImage::from_pixel(256, 256, Rgb([90, 90, 90]));
        assert_eq!(edge(&flat, &[[0.3, 0.3, 0.4, 0.4]]), None);
    }

    #[test]
    fn edge_of_a_whole_image_tells_sharp_from_blurred() {
        let sharp = edge_whole(&checks(1, false)).unwrap();
        let blurred = edge_whole(&checks(8, false)).unwrap();
        assert!(sharp > 3.0 && blurred < sharp * 0.75, "{sharp} {blurred}");
        assert_eq!(edge_whole(&RgbImage::new(16, 16)), None);
    }

    #[test]
    fn no_points_or_points_too_small_give_nothing() {
        let image = half_sharp();
        assert_eq!(measure(&image, &[]), None);
        assert_eq!(measure(&image, &[[0.5, 0.5, 0.01, 0.01]]), None);
    }
}

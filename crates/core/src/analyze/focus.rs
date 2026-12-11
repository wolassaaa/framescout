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

    #[test]
    fn no_points_or_points_too_small_give_nothing() {
        let image = half_sharp();
        assert_eq!(measure(&image, &[]), None);
        assert_eq!(measure(&image, &[[0.5, 0.5, 0.01, 0.01]]), None);
    }
}

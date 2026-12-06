//! What a photo is like, from arithmetic on its pixels alone: tone, noise,
//! colour, the direction of any blur, a tilted horizon, and a fingerprint
//! for near-duplicates. No model and no looking: each figure is a classic
//! image statistic, cheap enough to take on every photo of a shoot.
//!
//! Exploratory: `examples/profile_scan.rs` takes these on real shoots so the
//! thresholds below can be checked by eye before any of them drives a
//! suggestion.

use image::RgbImage;
use serde::Serialize;

/// The tonal character of a frame, from its luminance histogram. Low key and
/// underexposed are both dark; low key still holds bright tones (a lit
/// subject on a dark ground), underexposed has none. Likewise high key and
/// overexposed: overexposed has lost much of its brightest detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tone {
    Underexposed,
    LowKey,
    Normal,
    HighKey,
    Overexposed,
    /// Little tonal range at all: haze, fog, flare, a frame of one surface.
    Flat,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    /// Luminance percentiles, 0 (black) to 1 (white).
    pub p01: f64,
    pub p05: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub mean: f64,
    /// Log-average luminance (Reinhard's "key" of a scene), 0 to 1.
    pub key: f64,
    pub shadow_clip: f64,
    pub highlight_clip: f64,
    pub tone: Tone,
    /// RMS contrast: standard deviation of luminance, 0 to 0.5.
    pub contrast: f64,
    /// Estimated noise, standard deviation in 8-bit levels (Immerkær 1996),
    /// taken on the flatter half of the frame so detail is not counted.
    pub noise: f64,
    /// Hasler and Süsstrunk's colourfulness (2003): about 15 is muted, 45
    /// moderately colourful, 80 and above very colourful.
    pub colorfulness: f64,
    /// Mean HSV saturation, 0 to 1.
    pub saturation: f64,
    /// Overall tint of the midtones, relative to their brightness (0 is
    /// neutral), and its direction in degrees on the opponent-colour plane:
    /// 0 red, 90 yellow, 180 green, 270 blue.
    pub cast: f64,
    pub cast_hue: f64,
    /// How much the gradients of the frame's softer half share one direction:
    /// 0 when they point every way, 1 when all along one line. Motion blur
    /// (panning, camera shake along a line) raises it.
    pub streak: f64,
    /// Direction of those streaks in degrees: 0 horizontal, 90 vertical.
    pub streak_angle: f64,
    /// The same as `streak`, for the sharpest tile only. In a good pan the
    /// subject is sharp every way and this stays low; when the pan failed the
    /// sharpest part is streaked too.
    pub peak_streak: f64,
    /// Sharpness in the weakest direction, at its best tile: the smaller
    /// eigenvalue of a tile's structure tensor per pixel (Shi and Tomasi's
    /// corner strength). Motion blur leaves edges along one direction only and
    /// this near zero; a subject sharp every way (wheels, gaps, lettering)
    /// keeps it up. Separates a good pan from a failed one better than
    /// `peak_streak`, which is high for both.
    pub crisp: f64,
    /// Where the sharpest tile is, as fractions of width and height.
    pub peak_x: f64,
    pub peak_y: f64,
    /// Share of tiles at least half as sharp as the sharpest: small when one
    /// subject is isolated by focus or panning, large when all of it is sharp.
    pub sharp_area: f64,
    /// Tilt in degrees of the frame's strongest near-level lines, positive
    /// when they rise to the right; `None` when no line dominates.
    pub tilt: Option<f64>,
    /// 64-bit difference hash: near-identical frames differ in few bits.
    pub hash: u64,
}

/// Tiles as in `quality::measure_frame`: about 200 proxy pixels on a side.
const TILE: u32 = 200;

/// Describes an image (normally the 1600-pixel proxy). `None` under 3 pixels on a side.
pub fn profile(image: &RgbImage) -> Option<Profile> {
    let (width, height) = image.dimensions();
    if width < 3 || height < 3 {
        return None;
    }
    let pixels = (width * height) as usize;
    // Luminance, with a 256-level histogram for percentiles and a finer one
    // (1/16 of a level) for the means and the log-average, in one pass: a
    // logarithm or floating-point sums per pixel would cost more than the
    // rest of the tone measures.
    let mut histogram = [0u32; 256];
    let mut fine = vec![0u32; 256 * 16 + 1];
    let luma: Vec<f32> = image
        .pixels()
        .map(|pixel| {
            let [r, g, b] = pixel.0;
            let value = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
            histogram[(value.round() as usize).min(255)] += 1;
            fine[((value * 16.0).round() as usize).min(256 * 16)] += 1;
            value
        })
        .collect();
    let (mut sum, mut squares, mut log_sum) = (0.0f64, 0.0f64, 0.0f64);
    for (bin, &n) in fine.iter().enumerate().filter(|(_, n)| **n > 0) {
        let level = bin as f64 / (16.0 * 255.0);
        let n = f64::from(n);
        sum += n * level;
        squares += n * level * level;
        log_sum += n * (level + 1e-4).ln();
    }
    let count = pixels as f64;
    let percentile = |share: f64| {
        let target = (share * count).ceil().max(1.0) as u32;
        let mut seen = 0;
        for (level, &n) in histogram.iter().enumerate() {
            seen += n;
            if seen >= target {
                return level as f64 / 255.0;
            }
        }
        1.0
    };
    let mean = sum / count;
    let contrast = (squares / count - mean * mean).max(0.0).sqrt();
    let shadow_clip = f64::from(histogram[..=5].iter().sum::<u32>()) / count;
    let highlight_clip = f64::from(histogram[250..].iter().sum::<u32>()) / count;
    let (p01, p05, p50, p95, p99) = (
        percentile(0.01),
        percentile(0.05),
        percentile(0.50),
        percentile(0.95),
        percentile(0.99),
    );
    let tone = classify_tone(p01, p50, p99, highlight_clip);

    // Colour.
    // Integer sums: rg = r − g and twice yb = r + g − 2b are whole numbers.
    let (mut rg_sum, mut rg_squares, mut yb2_sum, mut yb2_squares) = (0i64, 0i64, 0i64, 0i64);
    let (mut mid_rg, mut mid_yb2, mut mid_level, mut mids) = (0i64, 0i64, 0.0f64, 0u32);
    let reciprocal: [f32; 256] = std::array::from_fn(|v| if v == 0 { 0.0 } else { 1.0 / v as f32 });
    let mut saturation = 0.0f64;
    for (pixels_row, luma_row) in image
        .as_raw()
        .chunks_exact(3 * width as usize)
        .zip(luma.chunks_exact(width as usize))
    {
        let mut row_saturation = 0.0f32;
        for (pixel, &value) in pixels_row.as_chunks::<3>().0.iter().zip(luma_row) {
            let (r, g, b) = (
                i64::from(pixel[0]),
                i64::from(pixel[1]),
                i64::from(pixel[2]),
            );
            let rg = r - g;
            let yb2 = r + g - 2 * b;
            rg_sum += rg;
            rg_squares += rg * rg;
            yb2_sum += yb2;
            yb2_squares += yb2 * yb2;
            let high = pixel[0].max(pixel[1]).max(pixel[2]);
            let low = pixel[0].min(pixel[1]).min(pixel[2]);
            row_saturation += f32::from(high - low) * reciprocal[usize::from(high)];
            if (38.0..=217.0).contains(&value) {
                mid_rg += rg;
                mid_yb2 += yb2;
                mid_level += f64::from(value);
                mids += 1;
            }
        }
        saturation += f64::from(row_saturation);
    }
    let (rg_sum, rg_squares) = (rg_sum as f64, rg_squares as f64);
    let (yb_sum, yb_squares) = (yb2_sum as f64 / 2.0, yb2_squares as f64 / 4.0);
    let (mid_rg, mid_yb) = (mid_rg as f64, mid_yb2 as f64 / 2.0);
    let spread = |sum: f64, squares: f64| (squares / count - (sum / count).powi(2)).max(0.0);
    let colorfulness = (spread(rg_sum, rg_squares) + spread(yb_sum, yb_squares)).sqrt()
        + 0.3 * ((rg_sum / count).powi(2) + (yb_sum / count).powi(2)).sqrt();
    let (cast, cast_hue) = if mids == 0 {
        (0.0, 0.0)
    } else {
        let mids = f64::from(mids);
        let (rg, yb) = (mid_rg / mids, mid_yb / mids);
        (
            (rg * rg + yb * yb).sqrt() / (mid_level / mids),
            yb.atan2(rg).to_degrees().rem_euclid(360.0),
        )
    };

    // Gradients: noise on the flat half, direction of blur, sharpest tile, tilt.
    let w = width as usize;
    let inner = ((width - 2) * (height - 2)) as usize;
    // Squared gradient magnitudes: only their order matters for finding the
    // flat half, and a square root per pixel is not free.
    let mut magnitudes = Vec::with_capacity(inner);
    let mut noise_terms = Vec::with_capacity(inner);
    let columns = (width as f32 / TILE as f32).round().max(1.0) as u32;
    let rows = (height as f32 / TILE as f32).round().max(1.0) as u32;
    let mut tiles = vec![Tile::default(); (columns * rows) as usize];
    // Tile column of every x, worked out once.
    let tile_of: Vec<usize> = (0..width)
        .map(|x| (x * columns / width).min(columns - 1) as usize)
        .collect();
    // Edge-angle histogram for tilt: 0.25-degree bins within 15 degrees of level.
    const TILT_RANGE: f64 = 15.0;
    const TILT_BIN: f64 = 0.25;
    const STRONG_EDGE: f32 = 120.0;
    let mut level_lines = vec![0.0f64; (2.0 * TILT_RANGE / TILT_BIN) as usize + 1];
    for y in 1..height as usize - 1 {
        let row = (y as u32 * rows / height).min(rows - 1) as usize;
        let tiles_row = &mut tiles[row * columns as usize..(row + 1) * columns as usize];
        let above = &luma[(y - 1) * w..y * w];
        let here = &luma[y * w..(y + 1) * w];
        let below = &luma[(y + 1) * w..(y + 2) * w];
        for x in 1..w - 1 {
            let (n, s, west, e) = (above[x], below[x], here[x - 1], here[x + 1]);
            let (nw, ne, sw, se) = (above[x - 1], above[x + 1], below[x - 1], below[x + 1]);
            let centre = here[x];
            let gx = (ne + 2.0 * e + se) - (nw + 2.0 * west + sw);
            let gy = (sw + 2.0 * s + se) - (nw + 2.0 * n + ne);
            let squared = gx * gx + gy * gy;
            // Immerkær's mask: second differences that cancel smooth ramps.
            let noise = (4.0 * centre - 2.0 * (n + s + west + e) + (nw + ne + sw + se)).abs();
            let laplacian = f64::from(n + s + west + e - 4.0 * centre);
            let clipped = !(3.0..=252.0).contains(&centre);
            magnitudes.push(if clipped { f32::INFINITY } else { squared });
            noise_terms.push(noise);

            let (gx, gy) = (f64::from(gx), f64::from(gy));
            let tile = &mut tiles_row[tile_of[x]];
            tile.count += 1;
            tile.laplacian += laplacian;
            tile.laplacian_squares += laplacian * laplacian;
            tile.xx += gx * gx;
            tile.yy += gy * gy;
            tile.xy += gx * gy;

            // An edge runs across its gradient. Image y grows downwards, so
            // a line rising to the right has a gradient pointing up-right.
            if squared > STRONG_EDGE * STRONG_EDGE {
                let edge = (-gy).atan2(gx).to_degrees() - 90.0;
                let edge = (edge + 90.0).rem_euclid(180.0) - 90.0;
                if edge.abs() <= TILT_RANGE {
                    let bin = ((edge + TILT_RANGE) / TILT_BIN).round() as usize;
                    let last = level_lines.len() - 1;
                    level_lines[bin.min(last)] += f64::from(squared).sqrt();
                }
            }
        }
    }
    let noise = flat_noise(&magnitudes, &noise_terms);

    for tile in &mut tiles {
        let n = f64::from(tile.count.max(1));
        let mean = tile.laplacian / n;
        tile.sharpness = (tile.laplacian_squares / n - mean * mean).max(0.0);
    }
    let (peak_index, peak) = tiles
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.sharpness.total_cmp(&b.1.sharpness))
        .map(|(index, tile)| (index, tile.sharpness))
        .unwrap_or((0, 0.0));
    let sharp_area = tiles
        .iter()
        .filter(|tile| tile.sharpness >= peak * 0.5)
        .count() as f64
        / tiles.len() as f64;
    let (peak_streak, _) = tiles[peak_index].coherence();
    let crisp = tiles.iter().map(Tile::weakest).fold(0.0, f64::max);
    // The softer half of the tiles: where motion blur shows, and where a
    // sharp subject does not mask it.
    let mut order: Vec<usize> = (0..tiles.len()).collect();
    order.sort_by(|&a, &b| tiles[a].sharpness.total_cmp(&tiles[b].sharpness));
    let mut soft = Tile::default();
    for &index in &order[..tiles.len().div_ceil(2)] {
        soft.xx += tiles[index].xx;
        soft.yy += tiles[index].yy;
        soft.xy += tiles[index].xy;
    }
    let (streak, streak_angle) = soft.coherence();

    Some(Profile {
        p01,
        p05,
        p50,
        p95,
        p99,
        mean,
        key: (log_sum / count).exp(),
        shadow_clip,
        highlight_clip,
        tone,
        contrast,
        noise,
        colorfulness,
        saturation: saturation / count,
        cast,
        cast_hue,
        streak,
        streak_angle,
        peak_streak,
        crisp,
        peak_x: (f64::from(peak_index as u32 % columns) + 0.5) / f64::from(columns),
        peak_y: (f64::from(peak_index as u32 / columns) + 0.5) / f64::from(rows),
        sharp_area,
        tilt: dominant_tilt(&level_lines, TILT_RANGE, TILT_BIN),
        hash: difference_hash(&luma, width, height),
    })
}

#[derive(Debug, Clone, Copy, Default)]
struct Tile {
    count: u32,
    laplacian: f64,
    laplacian_squares: f64,
    sharpness: f64,
    xx: f64,
    yy: f64,
    xy: f64,
}

impl Tile {
    /// Mean gradient energy in the tile's weakest direction.
    fn weakest(&self) -> f64 {
        let difference = self.xx - self.yy;
        let spread = (difference * difference + 4.0 * self.xy * self.xy).sqrt();
        ((self.xx + self.yy - spread) / 2.0).max(0.0) / f64::from(self.count.max(1))
    }

    /// Coherence of the structure tensor (0 every direction, 1 one line)
    /// and the direction of the streaks it implies, in degrees from level.
    fn coherence(&self) -> (f64, f64) {
        let trace = self.xx + self.yy;
        if trace <= f64::EPSILON {
            return (0.0, 0.0);
        }
        let difference = self.xx - self.yy;
        let coherence = (difference * difference + 4.0 * self.xy * self.xy).sqrt() / trace;
        // Main gradient direction, counter-clockwise with y pointing up
        // (image rows grow downwards, hence the sign); streaks run across it.
        let gradient = 0.5 * (-2.0 * self.xy).atan2(difference).to_degrees();
        let streak = (gradient + 90.0).rem_euclid(180.0);
        (coherence, streak)
    }
}

/// First guesses, to be checked on real shoots (`examples/profile_scan.rs`).
fn classify_tone(p01: f64, p50: f64, p99: f64, highlight_clip: f64) -> Tone {
    if p99 - p01 < 0.3 {
        Tone::Flat
    } else if p50 < 0.25 && p99 < 0.6 {
        Tone::Underexposed
    } else if p50 < 0.25 {
        Tone::LowKey
    } else if p50 > 0.7 && (highlight_clip > 0.15 || p01 > 0.4) {
        Tone::Overexposed
    } else if p50 > 0.65 {
        Tone::HighKey
    } else {
        Tone::Normal
    }
}

/// Immerkær's estimate, over the half of the frame with the weakest
/// gradients (detail would otherwise read as noise). Clipped pixels hold no
/// noise and are left out.
fn flat_noise(magnitudes: &[f32], noise_terms: &[f32]) -> f64 {
    // The median from every 7th value is as good and much cheaper to find.
    let mut usable: Vec<f32> = magnitudes
        .iter()
        .step_by(7)
        .copied()
        .filter(|m| m.is_finite())
        .collect();
    if usable.is_empty() {
        return 0.0;
    }
    let middle = usable.len() / 2;
    let (_, &mut median, _) = usable.select_nth_unstable_by(middle, f32::total_cmp);
    let (mut sum, mut count) = (0.0f64, 0u32);
    for (&magnitude, &term) in magnitudes.iter().zip(noise_terms) {
        if magnitude <= median {
            sum += f64::from(term);
            count += 1;
        }
    }
    if count == 0 {
        return 0.0;
    }
    (std::f64::consts::PI / 2.0).sqrt() * sum / f64::from(count) / 6.0
}

/// The tilt of the strongest near-level lines, if one direction clearly
/// stands out of the ±15° window.
fn dominant_tilt(bins: &[f64], range: f64, bin: f64) -> Option<f64> {
    let total: f64 = bins.iter().sum();
    if total <= 0.0 {
        return None;
    }
    // Smooth over a degree so one line spread across bins counts once.
    let width = (1.0 / bin) as usize;
    let mut best = (0usize, 0.0f64);
    for start in 0..bins.len().saturating_sub(width) {
        let mass: f64 = bins[start..start + width].iter().sum();
        if mass > best.1 {
            best = (start, mass);
        }
    }
    // A one-degree window holds 1/30 of the range; ask for a fifth of all.
    if best.1 < total * 0.2 {
        return None;
    }
    let window = &bins[best.0..best.0 + width];
    let centre = window
        .iter()
        .enumerate()
        .map(|(i, mass)| (best.0 + i) as f64 * mass)
        .sum::<f64>()
        / best.1;
    Some(centre * bin - range)
}

/// dHash: luminance shrunk to 9 × 8, one bit per left-right comparison.
fn difference_hash(luma: &[f32], width: u32, height: u32) -> u64 {
    // Mean luminance of a 9 × 8 grid of cells, straight from the pixels.
    let (w, h) = (width as usize, height as usize);
    let mut cells = [[0.0f64; 9]; 8];
    let mut counts = [[0u32; 9]; 8];
    let column_of: Vec<usize> = (0..w).map(|x| x * 9 / w).collect();
    for y in 0..h {
        let row = y * 8 / h;
        let mut sums = [0.0f32; 9];
        let mut ns = [0u32; 9];
        for (x, &value) in luma[y * w..(y + 1) * w].iter().enumerate() {
            sums[column_of[x]] += value;
            ns[column_of[x]] += 1;
        }
        for c in 0..9 {
            cells[row][c] += f64::from(sums[c]);
            counts[row][c] += ns[c];
        }
    }
    let mut hash = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            hash <<= 1;
            let left = cells[y][x] / f64::from(counts[y][x].max(1));
            let right = cells[y][x + 1] / f64::from(counts[y][x + 1].max(1));
            if left < right {
                hash |= 1;
            }
        }
    }
    hash
}

/// Bits that differ between two fingerprints: 0–5 is the same picture,
/// above about 12 a different one.
pub fn hash_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A fixed pseudo-random sequence, uniform in [-1, 1).
    fn noise_source(seed: u64) -> impl FnMut() -> f64 {
        let mut state = seed;
        move || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
        }
    }

    fn filled(width: u32, height: u32, mut f: impl FnMut(u32, u32) -> [u8; 3]) -> RgbImage {
        RgbImage::from_fn(width, height, |x, y| Rgb(f(x, y)))
    }

    #[test]
    fn tone_tells_low_key_from_underexposed() {
        // A dark frame with a lit subject: low key.
        let low_key = filled(400, 300, |x, y| {
            if (180..220).contains(&x) && (130..170).contains(&y) {
                [240, 235, 230]
            } else {
                [20, 20, 22]
            }
        });
        assert_eq!(profile(&low_key).unwrap().tone, Tone::LowKey);
        // Dark everywhere, nothing bright: underexposed.
        let under = filled(400, 300, |x, _| {
            let v = 10 + (x % 100) as u8;
            [v, v, v]
        });
        assert_eq!(profile(&under).unwrap().tone, Tone::Underexposed);
        // A full ramp: normal.
        let ramp = filled(256, 100, |x, _| [x as u8, x as u8, x as u8]);
        let ramp = profile(&ramp).unwrap();
        assert_eq!(ramp.tone, Tone::Normal);
        assert!((ramp.p50 - 0.5).abs() < 0.02);
        // Bright with most highlights blown: overexposed.
        let blown = filled(400, 300, |x, _| {
            if x < 100 {
                [60, 60, 60]
            } else {
                [255, 255, 255]
            }
        });
        assert_eq!(profile(&blown).unwrap().tone, Tone::Overexposed);
        // One grey: flat.
        assert_eq!(
            profile(&filled(50, 50, |_, _| [128; 3])).unwrap().tone,
            Tone::Flat
        );
    }

    #[test]
    fn noise_is_estimated_from_flat_areas() {
        // Uniform noise of amplitude 12 has a standard deviation of 12/√3 ≈ 6.9.
        let mut random = noise_source(7);
        let noisy = filled(600, 400, |_, _| {
            let v = (128.0 + 12.0 * random()).round() as u8;
            [v, v, v]
        });
        let noise = profile(&noisy).unwrap().noise;
        // Taking the flatter half reads a little low on pure noise.
        assert!((4.0..8.0).contains(&noise), "noise {noise}");
        // Strong detail without noise does not read as noise.
        let detail = filled(600, 400, |x, y| {
            if (x / 16 + y / 16) % 2 == 0 {
                [40; 3]
            } else {
                [210; 3]
            }
        });
        assert!(profile(&detail).unwrap().noise < 1.0);
    }

    #[test]
    fn colour_measures_tell_grey_from_colourful_and_find_a_tint() {
        let grey = profile(&filled(200, 200, |x, _| [x as u8; 3])).unwrap();
        assert!(grey.colorfulness < 1.0 && grey.saturation < 0.01 && grey.cast < 0.01);
        let colourful = profile(&filled(200, 200, |x, y| match (x / 50 + y / 50) % 3 {
            0 => [220, 30, 30],
            1 => [30, 200, 40],
            _ => [30, 40, 220],
        }))
        .unwrap();
        assert!(colourful.colorfulness > 80.0, "{}", colourful.colorfulness);
        // Greys pushed towards blue: a cast pointing at blue (270°).
        let blue = profile(&filled(200, 200, |x, _| {
            let v = 60 + (x / 2) as u8;
            [v, v, v.saturating_add(40)]
        }))
        .unwrap();
        assert!(blue.cast > 0.1);
        assert!((blue.cast_hue - 270.0).abs() < 1.0, "{}", blue.cast_hue);
    }

    #[test]
    fn streaks_follow_motion_blur_and_a_sharp_subject_breaks_them() {
        // Horizontal streaks (rows of different brightness): coherent, level.
        let mut random = noise_source(3);
        let row_values: Vec<u8> = (0..400).map(|_| (128.0 + 60.0 * random()) as u8).collect();
        let streaked = profile(&filled(600, 400, |_, y| [row_values[y as usize]; 3])).unwrap();
        assert!(streaked.streak > 0.95, "{}", streaked.streak);
        assert!(streaked.streak_angle.min(180.0 - streaked.streak_angle) < 1.0);
        assert!(streaked.peak_streak > 0.95);
        assert!(streaked.crisp < 1.0, "{}", streaked.crisp);
        // A checkerboard subject filling the top middle tile of those streaks:
        // the sharpest tile points every way.
        let panned = profile(&filled(600, 400, |x, y| {
            if (200..400).contains(&x) && y < 200 {
                if (x / 3 + y / 3) % 2 == 0 {
                    [20; 3]
                } else {
                    [235; 3]
                }
            } else {
                [row_values[y as usize]; 3]
            }
        }))
        .unwrap();
        assert!(panned.peak_streak < 0.3, "{}", panned.peak_streak);
        assert!(
            panned.crisp > 1000.0 * streaked.crisp.max(1.0),
            "{}",
            panned.crisp
        );
        assert!(panned.streak > 0.9);
        assert_eq!((panned.peak_x, panned.peak_y), (0.5, 0.25));
        // Noise points every way.
        let mut random = noise_source(5);
        let speckle = profile(&filled(400, 400, |_, _| {
            [(128.0 + 50.0 * random()) as u8; 3]
        }))
        .unwrap();
        assert!(speckle.streak < 0.1, "{}", speckle.streak);
    }

    #[test]
    fn tilt_is_found_on_a_leaning_horizon() {
        // Sky above a line rising 3° to the right, ground below.
        let slope = 3.0f64.to_radians().tan();
        // Anti-aliased, as a resized photo is: each pixel mixes by coverage.
        let horizon = filled(800, 500, |x, y| {
            let line = 250.0 - (f64::from(x) - 400.0) * slope;
            let sky = (line - f64::from(y) + 0.5).clamp(0.0, 1.0);
            let mix = |a: f64, b: f64| (a * sky + b * (1.0 - sky)).round() as u8;
            [mix(200.0, 60.0), mix(210.0, 70.0), mix(230.0, 40.0)]
        });
        let tilt = profile(&horizon).unwrap().tilt.expect("a dominant line");
        assert!((tilt - 3.0).abs() < 0.3, "tilt {tilt}");
        // No lines at all: no tilt.
        assert_eq!(
            profile(&filled(200, 200, |_, _| [90; 3])).unwrap().tilt,
            None
        );
    }

    #[test]
    fn near_identical_frames_share_a_fingerprint() {
        let scene = |shift: u32, light: i32| {
            filled(320, 240, move |x, y| {
                let v = (((x + shift) / 20 * 37 + y / 30 * 91) % 200) as i32 + 20 + light;
                [v.clamp(0, 255) as u8; 3]
            })
        };
        let a = profile(&scene(0, 0)).unwrap().hash;
        let b = profile(&scene(1, 8)).unwrap().hash;
        let other = profile(&filled(320, 240, |x, y| [((x * y) % 251) as u8; 3]))
            .unwrap()
            .hash;
        assert!(hash_distance(a, b) <= 5, "{}", hash_distance(a, b));
        assert!(hash_distance(a, other) > 12, "{}", hash_distance(a, other));
    }
}

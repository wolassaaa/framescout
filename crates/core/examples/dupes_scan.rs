//! Near-duplicates on a contiguous run of real frames: how far apart the
//! 64-bit difference hashes (`analyze::profile`) of neighbouring frames are
//! inside a burst and across burst boundaries, and which frames a "keep the
//! sharpest of each near-identical run" rule would set aside.
//! `cargo run --release -p framescout-core --example dupes_scan -- <photo folder> <output folder> [first] [count]`
//!
//! Reads (never writes) `count` photos (default 400) from position `first`
//! (default 0) in name order, and writes to `<output folder>`: `dupes.csv`
//! and, in `runs\`, small copies of the frames of the largest near-identical
//! runs, named by run, position, hash distance to the previous frame and
//! sharpness.

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use framescout_core::analyze::profile::{hash_distance, profile};
use framescout_core::analyze::quality::measure_frame;
use framescout_core::bursts::{capture_seconds, BURST_GAP_SECONDS};
use framescout_core::derive::proxy_source;
use framescout_core::meta::read_meta;
use framescout_core::scan::scan_folder;
use image::imageops::FilterType;
use rayon::prelude::*;

struct Row {
    jpeg: PathBuf,
    time: Option<f64>,
    camera: Option<String>,
    peak: f64,
    crisp: f64,
    hash: u64,
    thumb: image::RgbImage,
    /// Luminance at 800 pixels, for frame differencing.
    gray: image::GrayImage,
}

/// Side of the blocks frames are compared in, on the 800-pixel image.
const BLOCK: u32 = 16;

/// Mean absolute difference over the overlap of `a` and `b` moved by
/// (dx, dy), sampling every `step`th pixel.
fn shifted_difference(
    a: &image::GrayImage,
    b: &image::GrayImage,
    dx: i32,
    dy: i32,
    step: usize,
) -> f64 {
    let (w, h) = (a.width() as i32, a.height() as i32);
    let (mut sum, mut n) = (0u64, 0u64);
    for y in (dy.max(0)..h + dy.min(0)).step_by(step) {
        for x in (dx.max(0)..w + dx.min(0)).step_by(step) {
            let p = a.get_pixel((x - dx) as u32, (y - dy) as u32)[0];
            let q = b.get_pixel(x as u32, y as u32)[0];
            sum += u64::from(p.abs_diff(q));
            n += 1;
        }
    }
    sum as f64 / n.max(1) as f64
}

/// The shift that best lays `a` over `b` (hand-held cameras move a little
/// between frames): a coarse search at a quarter size, then a fine one.
fn align(a: &image::GrayImage, b: &image::GrayImage) -> (i32, i32) {
    let small = |g: &image::GrayImage| {
        image::imageops::resize(g, g.width() / 4, g.height() / 4, FilterType::Triangle)
    };
    let (sa, sb) = (small(a), small(b));
    let mut best = (0, 0, f64::MAX);
    // ±200 pixels across and ±80 up and down at 800: in a pan at 20 frames
    // a second the background slides a quarter of the frame.
    for dy in -20..=20 {
        for dx in -50..=50 {
            let d = shifted_difference(&sa, &sb, dx, dy, 1);
            if d < best.2 {
                best = (dx, dy, d);
            }
        }
    }
    let (cx, cy) = (best.0 * 4, best.1 * 4);
    let mut fine = (cx, cy, f64::MAX);
    for dy in cy - 4..=cy + 4 {
        for dx in cx - 4..=cx + 4 {
            let d = shifted_difference(a, b, dx, dy, 2);
            if d < fine.2 {
                fine = (dx, dy, d);
            }
        }
    }
    (fine.0, fine.1)
}

/// Mean absolute difference per block of `b` against `a` moved by (dx, dy);
/// blocks that `a` does not cover count as unchanged.
fn block_difference(a: &image::GrayImage, b: &image::GrayImage, (dx, dy): (i32, i32)) -> Vec<f32> {
    let (columns, rows) = (b.width() / BLOCK, b.height() / BLOCK);
    let (w, h) = (a.width() as i32, a.height() as i32);
    let mut out = vec![0f32; (columns * rows) as usize];
    for by in 0..rows {
        for bx in 0..columns {
            let (mut sum, mut n) = (0u32, 0u32);
            for y in by * BLOCK..(by + 1) * BLOCK {
                for x in bx * BLOCK..(bx + 1) * BLOCK {
                    let (ax, ay) = (x as i32 - dx, y as i32 - dy);
                    if ax >= 0 && ay >= 0 && ax < w && ay < h {
                        sum += u32::from(
                            a.get_pixel(ax as u32, ay as u32)[0].abs_diff(b.get_pixel(x, y)[0]),
                        );
                        n += 1;
                    }
                }
            }
            if n > 0 {
                out[(by * columns + bx) as usize] = sum as f32 / n as f32;
            }
        }
    }
    out
}

/// Laplacian variance of one block.
fn block_sharpness(gray: &image::GrayImage, bx: u32, by: u32) -> f64 {
    let (mut n, mut sum, mut squares) = (0f64, 0f64, 0f64);
    for y in (by * BLOCK).max(1)..((by + 1) * BLOCK).min(gray.height() - 1) {
        for x in (bx * BLOCK).max(1)..((bx + 1) * BLOCK).min(gray.width() - 1) {
            let at = |x: u32, y: u32| f64::from(gray.get_pixel(x, y)[0]);
            let l = at(x - 1, y) + at(x + 1, y) + at(x, y - 1) + at(x, y + 1) - 4.0 * at(x, y);
            n += 1.0;
            sum += l;
            squares += l * l;
        }
    }
    if n == 0.0 {
        0.0
    } else {
        squares / n - (sum / n).powi(2)
    }
}

/// Corner strength of one block: the smaller eigenvalue of its Sobel
/// structure tensor per pixel. A straight line scores nothing, however
/// sharp: it looks the same slid along itself, so it cannot tell whether it
/// moved.
fn block_corners(gray: &image::GrayImage, bx: u32, by: u32) -> f64 {
    let (mut xx, mut yy, mut xy, mut n) = (0f64, 0f64, 0f64, 0f64);
    for y in (by * BLOCK).max(1)..((by + 1) * BLOCK).min(gray.height() - 1) {
        for x in (bx * BLOCK).max(1)..((bx + 1) * BLOCK).min(gray.width() - 1) {
            let at = |x: u32, y: u32| f64::from(gray.get_pixel(x, y)[0]);
            let gx = at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1)
                - at(x - 1, y - 1)
                - 2.0 * at(x - 1, y)
                - at(x - 1, y + 1);
            let gy = at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1)
                - at(x - 1, y - 1)
                - 2.0 * at(x, y - 1)
                - at(x + 1, y - 1);
            xx += gx * gx;
            yy += gy * gy;
            xy += gx * gy;
            n += 1.0;
        }
    }
    let spread = ((xx - yy) * (xx - yy) + 4.0 * xy * xy).sqrt();
    ((xx + yy - spread) / 2.0).max(0.0) / n.max(1.0)
}

/// The moving subject of frame `b`, from its neighbours `a` and `c` taken from
/// the same spot: blocks that changed both from `a` to `b` and from `b` to
/// `c`. Returns the blocks and the sharpness of the sharpest of them, or
/// `None` when nothing (or nearly everything) moved.
/// Runs of two or more consecutive frames, each within `threshold` bits of
/// the one before: `(first, end)` index ranges.
fn near_identical_runs(distance: &[Option<u32>], threshold: u32) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut start = 0;
    for index in 1..=distance.len() {
        // One past the end closes the last run.
        let joined = distance
            .get(index)
            .copied()
            .flatten()
            .is_some_and(|d| d <= threshold);
        if !joined {
            if index - start >= 2 {
                runs.push((start, index));
            }
            start = index;
        }
    }
    runs
}

/// A frame's moving subject: its blocks, the sharpness of the sharpest, and
/// whether the camera was panning (the subject found as what stayed put).
type Subject = (Vec<(u32, u32)>, f64, bool);

/// Frames further apart than this (pixels at 800) were taken while panning.
const PAN_SHIFT: i32 = 40;

fn moving_subject(
    a: &image::GrayImage,
    b: &image::GrayImage,
    c: &image::GrayImage,
) -> Option<Subject> {
    let columns = b.width() / BLOCK;
    let median = |v: &[f32]| {
        let mut sorted = v.to_vec();
        sorted.sort_by(f32::total_cmp);
        sorted[sorted.len() / 2]
    };
    let total = ((b.width() / BLOCK) * (b.height() / BLOCK)) as usize;
    let (shift_before, shift_after) = (align(a, b), align(c, b));
    let moved = |(dx, dy): (i32, i32)| dx.abs().max(dy.abs());
    let panned = moved(shift_before).max(moved(shift_after)) > PAN_SHIFT;
    let blocks: Vec<(u32, u32)> = if panned {
        // The camera followed something: the pan smears everything it did
        // not follow, so what still has detail is what it followed. (Asking
        // for blocks that also stayed put found none: a sharp car changes
        // more between frames than the smeared background, wheels turning
        // and the car drifting in the frame.)
        let detail: Vec<f64> = (0..total as u32)
            .map(|i| block_sharpness(b, i % columns, i / columns))
            .collect();
        let most = detail.iter().copied().fold(0.0, f64::max);
        let textured: Vec<usize> = (0..total)
            .filter(|&i| detail[i] > 50.0_f64.max(0.15 * most))
            .collect();
        let chosen: Vec<usize> = if textured.len() * 4 <= total {
            textured
        } else {
            // A fast shutter left the background sharp too. Then the subject
            // is the detail that moved least against the frame: each block
            // may match its neighbour frame up to 8 pixels off.
            let settled = |other: &image::GrayImage| {
                let mut best = block_difference(other, b, (0, 0));
                for dy in [-8, -4, 0, 4, 8] {
                    for dx in [-8, -4, 0, 4, 8] {
                        for (kept, new) in best.iter_mut().zip(block_difference(other, b, (dx, dy)))
                        {
                            *kept = kept.min(new);
                        }
                    }
                }
                best
            };
            let (before, after) = (settled(a), settled(c));
            // Only blocks with detail both ways can show they stayed put:
            // rails and the track's edge look the same slid along a pan.
            let corners: Vec<f64> = textured
                .iter()
                .map(|&i| block_corners(b, i as u32 % columns, i as u32 / columns))
                .collect();
            let strongest = corners.iter().copied().fold(0.0, f64::max);
            let cornered: Vec<usize> = textured
                .iter()
                .zip(&corners)
                .filter(|(_, c)| **c > 0.15 * strongest)
                .map(|(&i, _)| i)
                .collect();
            if cornered.is_empty() {
                return None;
            }
            let typical = |v: &[f32]| median(&cornered.iter().map(|&i| v[i]).collect::<Vec<f32>>());
            let (still_before, still_after) = (0.5 * typical(&before), 0.5 * typical(&after));
            cornered
                .into_iter()
                .filter(|&i| before[i] < still_before && after[i] < still_after)
                .collect()
        };
        chosen
            .into_iter()
            .map(|i| (i as u32 % columns, i as u32 / columns))
            .collect()
    } else {
        let before = block_difference(a, b, shift_before);
        let after = block_difference(c, b, shift_after);
        // What is left after alignment: edges a sub-pixel off, and the subject.
        let (floor_before, floor_after) = (
            12f32.max(4.0 * median(&before)),
            12f32.max(4.0 * median(&after)),
        );
        before
            .iter()
            .zip(&after)
            .enumerate()
            .filter(|(_, (x, y))| **x > floor_before && **y > floor_after)
            .map(|(i, _)| (i as u32 % columns, i as u32 / columns))
            .collect()
    };
    if blocks.len() < 2 || blocks.len() * 4 > total {
        return None;
    }
    // Group touching blocks (8-neighbours); the subject is the group with the
    // most sharpness in it: parallax in an out-of-focus foreground also
    // survives the alignment, but it is soft.
    let sharp: Vec<f64> = blocks
        .iter()
        .map(|&(x, y)| block_sharpness(b, x, y))
        .collect();
    let mut group = vec![usize::MAX; blocks.len()];
    let mut groups = 0;
    for start in 0..blocks.len() {
        if group[start] != usize::MAX {
            continue;
        }
        group[start] = groups;
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            for j in 0..blocks.len() {
                if group[j] == usize::MAX
                    && blocks[i].0.abs_diff(blocks[j].0) <= 1
                    && blocks[i].1.abs_diff(blocks[j].1) <= 1
                {
                    group[j] = groups;
                    stack.push(j);
                }
            }
        }
        groups += 1;
    }
    let (mut weight, mut size) = (vec![0.0; groups], vec![0usize; groups]);
    for (i, &g) in group.iter().enumerate() {
        weight[g] += sharp[i];
        size[g] += 1;
    }
    // A subject in focus holds some of the frame's finest detail; a soft
    // foreground (a head, a phone, the near tyre wall) does not, and one or
    // two blocks alone are more often a seam than a car.
    let rows = b.height() / BLOCK;
    let finest = (0..rows)
        .flat_map(|y| (0..columns).map(move |x| (x, y)))
        .map(|(x, y)| block_sharpness(b, x, y))
        .fold(0.0, f64::max);
    let chosen = (0..groups)
        .filter(|&g| size[g] >= 3 && weight[g] / size[g] as f64 > 0.2 * finest)
        .max_by(|&x, &y| weight[x].total_cmp(&weight[y]))?;
    let subject: Vec<(u32, u32)> = (0..blocks.len())
        .filter(|&i| group[i] == chosen)
        .map(|i| blocks[i])
        .collect();
    let sharpest = (0..blocks.len())
        .filter(|&i| group[i] == chosen)
        .map(|i| sharp[i])
        .fold(0.0, f64::max);
    Some((subject, sharpest, panned))
}

/// Outlines blocks of the 800-pixel image on a thumbnail.
fn outline(thumb: &mut image::RgbImage, blocks: &[(u32, u32)], panned: bool) {
    // Red: found as what moved; blue: as what stayed put while panning.
    let colour = if panned {
        [40, 140, 255]
    } else {
        [255, 40, 40]
    };
    let scale = thumb.width() as f32 / 800.0;
    for &(bx, by) in blocks {
        let x0 = (bx * BLOCK) as f32 * scale;
        let y0 = (by * BLOCK) as f32 * scale;
        let side = BLOCK as f32 * scale;
        for t in 0..side.ceil() as u32 {
            for (x, y) in [
                (x0 as u32 + t, y0 as u32),
                (x0 as u32 + t, (y0 + side) as u32),
                (x0 as u32, y0 as u32 + t),
                ((x0 + side) as u32, y0 as u32 + t),
            ] {
                if x < thumb.width() && y < thumb.height() {
                    thumb.put_pixel(x, y, image::Rgb(colour));
                }
            }
        }
    }
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(
        args.next()
            .expect("usage: dupes_scan <folder> <output> [first] [count]"),
    );
    let output = PathBuf::from(args.next().expect("output folder"));
    let first: usize = args.next().map_or(0, |value| value.parse().expect("first"));
    let count: usize = args
        .next()
        .map_or(400, |value| value.parse().expect("count"));
    let runs_folder = output.join("runs");
    fs::create_dir_all(&runs_folder)?;

    let mut photos: Vec<PathBuf> = scan_folder(&folder)
        .photos
        .into_iter()
        .map(|photo| photo.jpeg)
        .collect();
    photos.sort();
    let chosen = &photos[first.min(photos.len())..(first + count).min(photos.len())];
    println!(
        "{} photos in the folder, reading {} from #{first}",
        photos.len(),
        chosen.len()
    );

    let started = Instant::now();
    let rows: Vec<Row> = chosen
        .par_iter()
        .filter_map(|jpeg| {
            let meta = read_meta(jpeg);
            let image = proxy_source(jpeg, meta.orientation).ok()?;
            let frame = measure_frame(&image)?;
            let profile = profile(&image)?;
            Some(Row {
                jpeg: jpeg.clone(),
                time: meta.captured_at.as_deref().and_then(capture_seconds),
                camera: meta.camera.clone(),
                peak: frame.peak,
                crisp: profile.crisp,
                hash: profile.hash,
                thumb: image::imageops::resize(&image, 360, 240, FilterType::Triangle),
                gray: image::imageops::resize(
                    &image::DynamicImage::ImageRgb8(image).to_luma8(),
                    800,
                    533,
                    FilterType::Triangle,
                ),
            })
        })
        .collect();
    println!("read and measured in {:.1?}", started.elapsed());

    // Bursts as `bursts::assign_bursts` cuts them.
    let mut burst = vec![0usize; rows.len()];
    for index in 1..rows.len() {
        let joined = match (rows[index - 1].time, rows[index].time) {
            (Some(a), Some(b)) => {
                (0.0..=BURST_GAP_SECONDS).contains(&(b - a))
                    && rows[index - 1].camera == rows[index].camera
            }
            _ => false,
        };
        burst[index] = burst[index - 1] + usize::from(!joined);
    }
    let distance: Vec<Option<u32>> = (0..rows.len())
        .map(|index| (index > 0).then(|| hash_distance(rows[index - 1].hash, rows[index].hash)))
        .collect();

    let spread = |values: &mut Vec<u32>| {
        values.sort_unstable();
        let at = |q: f64| {
            values
                .get(((values.len() as f64 - 1.0) * q).round() as usize)
                .copied()
                .unwrap_or(0)
        };
        format!(
            "n {} · p10 {} · median {} · p90 {} · max {}",
            values.len(),
            at(0.1),
            at(0.5),
            at(0.9),
            at(1.0)
        )
    };
    let mut inside: Vec<u32> = (1..rows.len())
        .filter(|&i| burst[i] == burst[i - 1])
        .filter_map(|i| distance[i])
        .collect();
    let mut across: Vec<u32> = (1..rows.len())
        .filter(|&i| burst[i] != burst[i - 1])
        .filter_map(|i| distance[i])
        .collect();
    println!(
        "bursts: {} (of which {} with 2+ frames)",
        burst.last().map_or(0, |b| b + 1),
        {
            let mut sizes = vec![0usize; burst.last().map_or(0, |b| b + 1)];
            for &b in &burst {
                sizes[b] += 1;
            }
            sizes.iter().filter(|&&s| s >= 2).count()
        }
    );
    println!(
        "hash distance to the previous frame, same burst:      {}",
        spread(&mut inside)
    );
    println!(
        "hash distance to the previous frame, across a cut:    {}",
        spread(&mut across)
    );

    // Near-identical runs at a few thresholds: consecutive frames with
    // distance ≤ t, inside one burst or not. A run of n frames would leave
    // its sharpest and set aside n − 1.
    for threshold in [4u32, 8, 12, 16] {
        let found = near_identical_runs(&distance, threshold);
        let runs = found.len();
        let aside: usize = found.iter().map(|(a, b)| b - a - 1).sum();
        println!("threshold {threshold:>2}: {runs} near-identical runs, {aside} of {} frames would be second-best", rows.len());
    }

    // Copies of the largest runs at threshold 10 for a look.
    let threshold = 10;
    let mut runs = near_identical_runs(&distance, threshold);
    runs.sort_by_key(|(a, b)| std::cmp::Reverse(b - a));
    let mut located = 0;
    let mut differs = 0;
    for (number, (a, b)) in runs.iter().enumerate() {
        // Subject sharpness for the inner frames of a still-camera run.
        let subject: Vec<Option<Subject>> = (*a..*b)
            .map(|i| {
                (i > *a && i + 1 < *b)
                    .then(|| moving_subject(&rows[i - 1].gray, &rows[i].gray, &rows[i + 1].gray))
                    .flatten()
            })
            .collect();
        located += subject.iter().filter(|s| s.is_some()).count();
        let best_whole = (*a..*b)
            .max_by(|&x, &y| rows[x].peak.total_cmp(&rows[y].peak))
            .unwrap();
        let best_subject = (*a..*b)
            .filter(|&i| subject[i - a].is_some())
            .max_by(|&x, &y| {
                subject[x - a]
                    .as_ref()
                    .unwrap()
                    .1
                    .total_cmp(&subject[y - a].as_ref().unwrap().1)
            });
        if best_subject.is_some_and(|s| s != best_whole) {
            differs += 1;
        }
        if number >= 8 {
            continue;
        }
        for index in *a..*b {
            let mut mark = String::new();
            if index == best_whole {
                mark.push_str("_WHOLE");
            }
            if Some(index) == best_subject {
                mark.push_str("_SUBJECT");
            }
            let mut thumb = rows[index].thumb.clone();
            let mut subject_value = 0.0;
            if let Some((blocks, value, panned)) = &subject[index - a] {
                subject_value = *value;
                outline(&mut thumb, blocks, *panned);
            }
            let name = format!(
                "run{number}_{:02}_d{:02}_p{:04.0}_s{:04.0}{mark}.jpg",
                index - a,
                distance[index].filter(|_| index > *a).unwrap_or(0),
                rows[index].peak,
                subject_value
            );
            thumb.save(runs_folder.join(name))?;
        }
    }
    println!(
        "threshold {threshold}: moving subject found in {located} frames; in {differs} of {} runs the frame with the sharpest subject is not the frame with the sharpest tile",
        runs.len()
    );

    // Every inner frame of every burst of 3+, still or panned.
    let bursts_folder = output.join("bursts");
    fs::create_dir_all(&bursts_folder)?;
    let inner: Vec<usize> = (1..rows.len().saturating_sub(1))
        .filter(|&i| burst[i - 1] == burst[i] && burst[i] == burst[i + 1])
        .collect();
    let found: Vec<(usize, Option<Subject>)> = inner
        .par_iter()
        .map(|&i| {
            (
                i,
                moving_subject(&rows[i - 1].gray, &rows[i].gray, &rows[i + 1].gray),
            )
        })
        .collect();
    println!(
        "all bursts: moving subject found in {} of {} inner frames ({} of them while panning)",
        found.iter().filter(|(_, s)| s.is_some()).count(),
        found.len(),
        found
            .iter()
            .filter(|(_, s)| s.as_ref().is_some_and(|s| s.2))
            .count()
    );
    // Thumbs for the frames of the 6 longest bursts, outlined.
    let mut lengths: Vec<(usize, usize)> = Vec::new();
    for (i, &b) in burst.iter().enumerate() {
        match lengths.last_mut() {
            Some((start, length)) if burst[*start] == b => *length += 1,
            _ => lengths.push((i, 1)),
        }
    }
    lengths.sort_by_key(|(_, length)| std::cmp::Reverse(*length));
    let chosen_bursts: Vec<usize> = lengths
        .iter()
        .take(6)
        .map(|(start, _)| burst[*start])
        .collect();
    for (i, subject) in &found {
        let Some(number) = chosen_bursts.iter().position(|&b| b == burst[*i]) else {
            continue;
        };
        let mut thumb = rows[*i].thumb.clone();
        let value = subject.as_ref().map_or(0.0, |(_, v, _)| *v);
        if let Some((blocks, _, panned)) = subject {
            outline(&mut thumb, blocks, *panned);
        }
        thumb.save(bursts_folder.join(format!(
            "burst{number}_{i:03}_p{:04.0}_s{value:04.0}.jpg",
            rows[*i].peak
        )))?;
    }

    let mut csv = String::from("file,time,burst,distance_to_previous,peak,crisp,hash\n");
    for (index, row) in rows.iter().enumerate() {
        csv.push_str(&format!(
            "{},{},{},{},{:.1},{:.1},{:016x}\n",
            row.jpeg.file_name().unwrap().to_string_lossy(),
            row.time.map_or(String::new(), |t| format!("{t:.2}")),
            burst[index],
            distance[index].map_or(String::new(), |d| d.to_string()),
            row.peak,
            row.crisp,
            row.hash
        ));
    }
    fs::write(output.join("dupes.csv"), csv)?;
    println!("wrote {}", output.display());
    Ok(())
}

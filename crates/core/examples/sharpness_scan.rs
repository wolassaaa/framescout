//! How the quick sharpness pass sees a real folder, for tuning its thresholds:
//! `cargo run --release -p framescout-core --example sharpness_scan -- <photo folder> <output folder> [photos]`
//!
//! Reads (never writes) up to `photos` JPEGs spread evenly over the folder
//! (default 400), measures each, and writes to `<output folder>`:
//! `scores.csv` (one row per photo) and small copies of the photos at the
//! low and high ends and around each threshold, named by their score, to
//! look at. Prints how the scores spread and the time per photo.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use framescout_core::analyze::{Frame, Reason, Score, MOTORSPORT};
use framescout_core::derive::measure_source;
use framescout_core::meta::read_meta;
use framescout_core::scan::scan_folder;
use image::imageops::FilterType;
use rayon::prelude::*;

/// A photo to measure and its shutter speed when known without reading it.
type Listed = (PathBuf, Option<f64>);

struct Row {
    jpeg: PathBuf,
    exposure_time: Option<f64>,
    iso: Option<u32>,
    orientation: u16,
    frame: Frame,
    score: Score,
}

fn percentile(sorted: &[f64], share: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * share).round() as usize]
}

fn shutter(seconds: Option<f64>) -> String {
    match seconds {
        Some(s) if s > 0.0 && s < 1.0 => format!("1/{:.0}", 1.0 / s),
        Some(s) => format!("{s}s"),
        None => "-".into(),
    }
}

/// A 900-pixel copy to look at, named by score so they sort.
fn keep_copy(row: &Row, folder: &Path, group: &str) -> anyhow::Result<()> {
    let image = framescout_core::derive::apply_orientation(
        image::open(&row.jpeg)?.resize(900, 900, FilterType::Triangle),
        row.orientation,
    );
    let name = format!(
        "{group}-{:07.1}-{}-{}.jpg",
        row.frame.peak,
        shutter(row.exposure_time).replace('/', "_"),
        row.jpeg.file_stem().unwrap_or_default().to_string_lossy()
    );
    image.to_rgb8().save(folder.join(name))?;
    Ok(())
}

/// Previews and shutter speeds of a demo export, when `folder` is one.
fn read_demo(folder: &Path) -> anyhow::Result<Option<Vec<Listed>>> {
    let manifest = folder.join("manifest.json");
    if !manifest.is_file() {
        return Ok(None);
    }
    let value: serde_json::Value = serde_json::from_str(&fs::read_to_string(manifest)?)?;
    let mut photos = Vec::new();
    for shoot in value["photos"]
        .as_object()
        .into_iter()
        .flat_map(|map| map.values())
    {
        for photo in shoot.as_array().into_iter().flatten() {
            let Some(preview) = photo["previewPath"].as_str() else {
                continue;
            };
            let name = preview.rsplit('/').next().unwrap_or(preview);
            photos.push((
                folder.join("img").join(name),
                photo["exposureTime"].as_f64(),
            ));
        }
    }
    Ok(Some(photos))
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(
        args.next()
            .expect("usage: sharpness_scan <folder> <output> [photos]"),
    );
    let output = PathBuf::from(args.next().expect("output folder"));
    let limit: usize = args
        .next()
        .map_or(400, |value| value.parse().expect("photo count"));
    fs::create_dir_all(&output)?;

    // A demo export (`examples/export_demo.rs`) holds previews and the
    // photos' metadata in manifest.json instead of camera files.
    let demo = read_demo(&folder)?;
    let photos: Vec<Listed> = match &demo {
        Some(photos) => photos.clone(),
        None => scan_folder(&folder)
            .photos
            .into_iter()
            .map(|photo| (photo.jpeg, None))
            .collect(),
    };
    let step = (photos.len() as f64 / limit as f64).max(1.0);
    let chosen: Vec<Listed> = (0..limit.min(photos.len()))
        .map(|index| photos[(index as f64 * step) as usize].clone())
        .collect();
    println!(
        "{} photos in the folder, measuring {}",
        photos.len(),
        chosen.len()
    );

    let started = Instant::now();
    let mut rows: Vec<Row> = chosen
        .par_iter()
        .filter_map(|(jpeg, demo_shutter)| {
            let mut meta = read_meta(jpeg);
            if demo.is_some() {
                // Previews are already upright and carry no EXIF of their own.
                meta.orientation = 1;
                meta.exposure_time = *demo_shutter;
            }
            match measure_source(jpeg, meta.orientation) {
                Ok(frame) => Some(Row {
                    jpeg: jpeg.clone(),
                    exposure_time: meta.exposure_time,
                    iso: meta.iso,
                    orientation: meta.orientation,
                    score: Score::new(&frame, meta.exposure_time, &MOTORSPORT),
                    frame,
                }),
                Err(error) => {
                    eprintln!("{}: {error:#}", jpeg.display());
                    None
                }
            }
        })
        .collect();
    let elapsed = started.elapsed();
    println!(
        "measured {} in {:.1?}: {:.1} ms per photo with all cores (decode included)",
        rows.len(),
        elapsed,
        elapsed.as_secs_f64() * 1000.0 / rows.len().max(1) as f64
    );

    rows.sort_by(|a, b| a.frame.peak.total_cmp(&b.frame.peak));
    let peaks: Vec<f64> = rows.iter().map(|row| row.frame.peak).collect();
    let mut wholes: Vec<f64> = rows.iter().map(|row| row.frame.whole).collect();
    wholes.sort_by(f64::total_cmp);
    for (name, values) in [("peak (sharpest tile)", &peaks), ("whole frame", &wholes)] {
        println!(
            "{name}: min {:.1}  p5 {:.1}  p10 {:.1}  p25 {:.1}  median {:.1}  p75 {:.1}  p95 {:.1}  max {:.1}",
            values[0],
            percentile(values, 0.05),
            percentile(values, 0.10),
            percentile(values, 0.25),
            percentile(values, 0.5),
            percentile(values, 0.75),
            percentile(values, 0.95),
            values[values.len() - 1]
        );
    }
    let count = |verdict: &str| {
        rows.iter()
            .filter(|row| format!("{:?}", row.score.verdict) == verdict)
            .count()
    };
    println!(
        "with thresholds review < {} and reject < {}: keep {}, review {}, reject {}",
        MOTORSPORT.review_below,
        MOTORSPORT.reject_below,
        count("Keep"),
        count("Review"),
        count("Reject")
    );

    let mut csv = String::from(
        "file,shutter,iso,peak,whole,shadow_clip,highlight_clip,crisp,verdict,reasons\n",
    );
    for row in &rows {
        csv.push_str(&format!(
            "{},{},{},{:.2},{:.2},{:.4},{:.4},{:.1},{:?},{:?}\n",
            row.jpeg.display(),
            shutter(row.exposure_time),
            row.iso.map(|iso| iso.to_string()).unwrap_or_default(),
            row.frame.peak,
            row.frame.whole,
            row.frame.shadow_clip,
            row.frame.highlight_clip,
            row.frame.crisp,
            row.score.verdict,
            row.score.reasons
        ));
    }
    fs::write(output.join("scores.csv"), csv)?;

    // Copies to look at: the lowest, around each threshold, and the highest.
    let around = |threshold: f64| {
        let at = rows.partition_point(|row| row.frame.peak < threshold);
        at.saturating_sub(4)..(at + 4).min(rows.len())
    };
    let groups = [
        ("a-lowest", 0..12.min(rows.len())),
        ("b-reject-line", around(MOTORSPORT.reject_below)),
        ("c-review-line", around(MOTORSPORT.review_below)),
        ("d-highest", rows.len().saturating_sub(6)..rows.len()),
    ];
    for (group, range) in groups {
        rows[range].par_iter().for_each(|row| {
            if let Err(error) = keep_copy(row, &output, group) {
                eprintln!("copy {}: {error:#}", row.jpeg.display());
            }
        });
    }
    // Possible pans the pass asks about because nothing is sharp every way.
    let smeared: Vec<&Row> = rows
        .iter()
        .filter(|row| row.score.reasons.contains(&Reason::Smeared))
        .collect();
    println!("possible pans asked about as smeared: {}", smeared.len());
    smeared.par_iter().take(48).for_each(|row| {
        if let Err(error) = keep_copy(row, &output, "e-smeared") {
            eprintln!("copy {}: {error:#}", row.jpeg.display());
        }
    });
    println!(
        "scores.csv and copies to look at are in {}",
        output.display()
    );
    Ok(())
}

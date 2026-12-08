//! Writes down, for every photo in the library, whether review by burst (`B`)
//! would keep it, so the record survives the cache being cleared or the
//! library moving to a machine without the model:
//! `cargo run --release -p framescout-core --example library_record -- <output.csv> [--data <app data folder>]`
//!
//! One row per photo, in shoot and capture order. `suggestion` is what
//! confirming the photo's burst would do as things stand: a photo kept or
//! rejected by hand goes that way (`decided_by` = `mark`); otherwise the
//! burst is ranked as the review ranks it (the detector's score when it has
//! looked at every frame, else the quick pass's sharpness) and the first 1,
//! 2 or 3 frames are kept (`decided_by` = `preselection`). The quick pass's
//! own verdict and reasons are in their own columns.
//!
//! The file is UTF-8 with a byte-order mark so Excel reads the Chinese.
//! Only the library is read; photos and the cache are not touched.

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use anyhow::{bail, Context};
use framescout_core::library::{Library, Photo};

/// As `defaultKeep` in `src/lib/burstReview.ts`.
fn default_keep(size: usize) -> usize {
    if size <= 5 {
        1
    } else if size <= 20 {
        2
    } else {
        3
    }
}

fn field(text: &str) -> String {
    if text.contains([',', '"', '\n']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

fn tag<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn main() -> anyhow::Result<()> {
    let usage = "usage: library_record <output.csv> [--data <dir>]";
    let mut output = None;
    let mut data = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => data = Some(PathBuf::from(args.next().context(usage)?)),
            _ if output.is_none() => output = Some(PathBuf::from(arg)),
            _ => bail!(usage),
        }
    }
    let output = output.context(usage)?;
    let data = match data {
        Some(data) => data,
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?)
            .join("com.framescout.app"),
    };
    let library = Library::open(&data)?;

    let mut csv = String::from(
        "\u{feff}shoot,file,jpeg_path,raw_path,captured_at,burst,burst_size,rank_in_burst,ranked_by,suggestion,decided_by,flag,rating,subject_category,subject_score,quick_verdict,quick_reasons,sharpness\n",
    );
    let mut totals = (0usize, 0usize, 0usize);
    for shoot in library.shoots()? {
        let photos = library.photos(&shoot.id)?;
        let (mut kept, mut dropped) = (0usize, 0usize);
        let mut start = 0;
        while start < photos.len() {
            let burst = photos[start].burst;
            let end = photos[start..]
                .iter()
                .position(|photo| photo.burst != burst)
                .map_or(photos.len(), |offset| start + offset);
            let frames: &[Photo] = &photos[start..end];
            let scored = frames.iter().all(|photo| photo.subject.is_some());
            let score = |photo: &Photo| -> f64 {
                if scored {
                    photo.subject.as_ref().map_or(-1.0, |s| f64::from(s.score))
                } else {
                    photo.score.as_ref().map_or(-1.0, |s| s.sharpness)
                }
            };
            let mut order: Vec<usize> = (0..frames.len()).collect();
            // Best first; ties stay in the order they were taken.
            order.sort_by(|&a, &b| {
                score(&frames[b])
                    .total_cmp(&score(&frames[a]))
                    .then(a.cmp(&b))
            });
            let mut rank = vec![0; frames.len()];
            for (position, &index) in order.iter().enumerate() {
                rank[index] = position;
            }
            let keep = default_keep(frames.len());
            for (index, photo) in frames.iter().enumerate() {
                let (suggestion, decided_by) = match photo.flag {
                    1 => ("可以", "mark"),
                    -1 => ("不可以", "mark"),
                    _ if rank[index] < keep => ("可以", "preselection"),
                    _ => ("不可以", "preselection"),
                };
                if suggestion == "可以" {
                    kept += 1;
                } else {
                    dropped += 1;
                }
                let subject = photo.subject.as_ref();
                let quick = photo.score.as_ref();
                let reasons: Vec<String> = quick
                    .map(|q| q.reasons.iter().map(tag).collect())
                    .unwrap_or_default();
                let _ = writeln!(
                    csv,
                    "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                    field(&shoot.name),
                    field(&photo.file_name),
                    field(&photo.jpeg_path),
                    field(photo.raw_path.as_deref().unwrap_or("")),
                    photo.meta.captured_at.as_deref().unwrap_or(""),
                    burst + 1,
                    frames.len(),
                    rank[index] + 1,
                    if scored { "subject" } else { "sharpness" },
                    suggestion,
                    decided_by,
                    photo.flag,
                    photo.rating,
                    subject.map(|s| tag(&s.category)).unwrap_or_default(),
                    subject.map(|s| s.score.to_string()).unwrap_or_default(),
                    quick.map(|q| tag(&q.verdict)).unwrap_or_default(),
                    reasons.join(" "),
                    quick
                        .map(|q| format!("{:.1}", q.sharpness))
                        .unwrap_or_default(),
                );
            }
            start = end;
        }
        println!(
            "{}: {} photos, {} 可以, {} 不可以",
            shoot.name,
            photos.len(),
            kept,
            dropped
        );
        totals.0 += photos.len();
        totals.1 += kept;
        totals.2 += dropped;
    }
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&output, csv).with_context(|| format!("write {}", output.display()))?;
    println!(
        "in all: {} photos, {} 可以, {} 不可以 -> {}",
        totals.0,
        totals.1,
        totals.2,
        output.display()
    );
    Ok(())
}

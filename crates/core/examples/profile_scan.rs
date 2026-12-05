//! What the pixel-arithmetic profile (`analyze::profile`) says about a real
//! folder, to check its figures by eye before any of them drives a suggestion:
//! `cargo run --release -p framescout-core --example profile_scan -- <photo folder> <output folder> [photos]`
//!
//! Reads (never writes) up to `photos` JPEGs spread evenly over the folder
//! (default 600) and writes to `<output folder>`: `profiles.csv`, one small
//! copy of every photo in `thumbs\`, and in `groups\` the photos at the
//! extremes of each measure, named by group and value, to look at.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use framescout_core::analyze::profile::{profile, Profile, Tone};
use framescout_core::analyze::quality::{measure_frame, Frame};
use framescout_core::derive::proxy_source;
use framescout_core::meta::read_meta;
use framescout_core::scan::scan_folder;
use image::imageops::FilterType;
use rayon::prelude::*;

struct Row {
    jpeg: PathBuf,
    thumb: PathBuf,
    exposure_time: Option<f64>,
    iso: Option<u32>,
    frame: Frame,
    profile: Profile,
}

fn shutter(seconds: Option<f64>) -> String {
    match seconds {
        Some(s) if s > 0.0 && s < 1.0 => format!("1/{:.0}", 1.0 / s),
        Some(s) => format!("{s}s"),
        None => "-".into(),
    }
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(
        args.next()
            .expect("usage: profile_scan <folder> <output> [photos]"),
    );
    let output = PathBuf::from(args.next().expect("output folder"));
    let limit: usize = args
        .next()
        .map_or(600, |value| value.parse().expect("photo count"));
    let thumbs = output.join("thumbs");
    let groups = output.join("groups");
    fs::create_dir_all(&thumbs)?;
    fs::create_dir_all(&groups)?;

    let photos: Vec<PathBuf> = scan_folder(&folder)
        .photos
        .into_iter()
        .map(|photo| photo.jpeg)
        .collect();
    let step = (photos.len() as f64 / limit as f64).max(1.0);
    let chosen: Vec<&PathBuf> = (0..limit.min(photos.len()))
        .map(|index| &photos[(index as f64 * step) as usize])
        .collect();
    println!(
        "{} photos in the folder, profiling {}",
        photos.len(),
        chosen.len()
    );

    let started = Instant::now();
    let reading = AtomicU64::new(0);
    let measuring = AtomicU64::new(0);
    let rows: Vec<Row> = chosen
        .par_iter()
        .enumerate()
        .filter_map(|(index, jpeg)| {
            let meta = read_meta(jpeg);
            let begun = Instant::now();
            let image = match proxy_source(jpeg, meta.orientation) {
                Ok(image) => image,
                Err(error) => {
                    eprintln!("{}: {error:#}", jpeg.display());
                    return None;
                }
            };
            reading.fetch_add(begun.elapsed().as_micros() as u64, Ordering::Relaxed);
            let begun = Instant::now();
            let frame = measure_frame(&image)?;
            let profile = profile(&image)?;
            measuring.fetch_add(begun.elapsed().as_micros() as u64, Ordering::Relaxed);
            let thumb = thumbs.join(format!(
                "{index:05}-{}.jpg",
                jpeg.file_stem().unwrap_or_default().to_string_lossy()
            ));
            let small = image::DynamicImage::ImageRgb8(image.clone()).resize(
                480,
                480,
                FilterType::Triangle,
            );
            if let Err(error) = small.to_rgb8().save(&thumb) {
                eprintln!("thumb {}: {error}", thumb.display());
            }
            Some(Row {
                jpeg: (*jpeg).clone(),
                thumb,
                exposure_time: meta.exposure_time,
                iso: meta.iso,
                frame,
                profile,
            })
        })
        .collect();
    let elapsed = started.elapsed();
    let n = rows.len().max(1) as f64;
    println!(
        "profiled {} in {:.1?} ({:.1} ms per photo with all cores); per photo on one core: read and decode {:.1} ms, all measures {:.1} ms",
        rows.len(),
        elapsed,
        elapsed.as_secs_f64() * 1000.0 / n,
        reading.load(Ordering::Relaxed) as f64 / 1000.0 / n,
        measuring.load(Ordering::Relaxed) as f64 / 1000.0 / n
    );

    // Spread of each measure.
    let spread = |name: &str, values: Vec<f64>| {
        let mut values = values;
        values.sort_by(f64::total_cmp);
        let at = |share: f64| values[((values.len() - 1) as f64 * share).round() as usize];
        println!(
            "{name:>14}: min {:.3}  p5 {:.3}  p25 {:.3}  median {:.3}  p75 {:.3}  p95 {:.3}  max {:.3}",
            values[0],
            at(0.05),
            at(0.25),
            at(0.5),
            at(0.75),
            at(0.95),
            values[values.len() - 1]
        );
    };
    if rows.is_empty() {
        return Ok(());
    }
    spread("key", rows.iter().map(|r| r.profile.key).collect());
    spread("median luma", rows.iter().map(|r| r.profile.p50).collect());
    spread(
        "contrast",
        rows.iter().map(|r| r.profile.contrast).collect(),
    );
    spread("noise", rows.iter().map(|r| r.profile.noise).collect());
    spread(
        "colorfulness",
        rows.iter().map(|r| r.profile.colorfulness).collect(),
    );
    spread("cast", rows.iter().map(|r| r.profile.cast).collect());
    spread("streak", rows.iter().map(|r| r.profile.streak).collect());
    spread(
        "peak streak",
        rows.iter().map(|r| r.profile.peak_streak).collect(),
    );
    spread("crisp", rows.iter().map(|r| r.profile.crisp).collect());
    spread(
        "sharp area",
        rows.iter().map(|r| r.profile.sharp_area).collect(),
    );
    let tilted: Vec<f64> = rows.iter().filter_map(|r| r.profile.tilt).collect();
    println!(
        "{:>14}: found on {} of {}",
        "tilt",
        tilted.len(),
        rows.len()
    );
    if !tilted.is_empty() {
        spread("tilt", tilted);
    }
    for tone in [
        Tone::Underexposed,
        Tone::LowKey,
        Tone::Normal,
        Tone::HighKey,
        Tone::Overexposed,
        Tone::Flat,
    ] {
        println!(
            "{:>14}: {}",
            format!("{tone:?}"),
            rows.iter().filter(|r| r.profile.tone == tone).count()
        );
    }

    let mut csv = String::from(
        "file,shutter,iso,peak,whole,tone,p01,p50,p99,key,contrast,shadow_clip,highlight_clip,noise,colorfulness,saturation,cast,cast_hue,streak,streak_angle,peak_streak,crisp,peak_x,peak_y,sharp_area,tilt,hash\n",
    );
    for r in &rows {
        let p = &r.profile;
        csv.push_str(&format!(
            "{},{},{},{:.1},{:.1},{:?},{:.3},{:.3},{:.3},{:.3},{:.3},{:.4},{:.4},{:.2},{:.1},{:.3},{:.3},{:.0},{:.3},{:.0},{:.3},{:.1},{:.2},{:.2},{:.3},{},{:016x}\n",
            r.jpeg.display(),
            shutter(r.exposure_time),
            r.iso.map(|iso| iso.to_string()).unwrap_or_default(),
            r.frame.peak,
            r.frame.whole,
            p.tone,
            p.p01,
            p.p50,
            p.p99,
            p.key,
            p.contrast,
            p.shadow_clip,
            p.highlight_clip,
            p.noise,
            p.colorfulness,
            p.saturation,
            p.cast,
            p.cast_hue,
            p.streak,
            p.streak_angle,
            p.peak_streak,
            p.crisp,
            p.peak_x,
            p.peak_y,
            p.sharp_area,
            p.tilt.map(|t| format!("{t:.2}")).unwrap_or_default(),
            p.hash
        ));
    }
    fs::write(output.join("profiles.csv"), csv)?;

    // The extremes of each measure, to look at.
    let slow = |r: &Row| r.exposure_time.is_some_and(|s| s > 1.0 / 250.0 + 1e-9);
    let pick = |group: &str, mut members: Vec<&Row>, key: &dyn Fn(&Row) -> f64, count: usize| {
        members.sort_by(|a, b| key(b).total_cmp(&key(a)));
        for row in members.into_iter().take(count) {
            let name = format!(
                "{group}-{:08.3}-{}-{}.jpg",
                key(row),
                shutter(row.exposure_time).replace('/', "_"),
                row.jpeg.file_stem().unwrap_or_default().to_string_lossy()
            );
            if let Err(error) = fs::copy(&row.thumb, groups.join(name)) {
                eprintln!("copy {}: {error}", row.thumb.display());
            }
        }
    };
    let all: Vec<&Row> = rows.iter().collect();
    for tone in [
        Tone::Underexposed,
        Tone::LowKey,
        Tone::HighKey,
        Tone::Overexposed,
        Tone::Flat,
    ] {
        let members = all
            .iter()
            .copied()
            .filter(|r| r.profile.tone == tone)
            .collect();
        pick(&format!("tone-{tone:?}"), members, &|r| r.profile.p50, 8);
    }
    pick("noise", all.clone(), &|r| r.profile.noise, 8);
    pick("colourful", all.clone(), &|r| r.profile.colorfulness, 8);
    pick("muted", all.clone(), &|r| -r.profile.colorfulness, 8);
    pick("cast", all.clone(), &|r| r.profile.cast, 8);
    pick("streak", all.clone(), &|r| r.profile.streak, 8);
    pick(
        "tilt",
        all.iter()
            .copied()
            .filter(|r| r.profile.tilt.is_some())
            .collect(),
        &|r| r.profile.tilt.unwrap_or(0.0).abs(),
        8,
    );
    // Pans: slow shutter and a streaked background. Least and most crisp
    // in the weakest direction: failed pans should come first, good ones last.
    let pans: Vec<&Row> = all
        .iter()
        .copied()
        .filter(|r| slow(r) && r.profile.streak > 0.8)
        .collect();
    println!(
        "{:>14}: {} slower than 1/250 s with a streaked background",
        "pans",
        pans.len()
    );
    spread(
        "crisp in pans",
        pans.iter().map(|r| r.profile.crisp).collect(),
    );
    pick("pan-least-crisp", pans.clone(), &|r| -r.profile.crisp, 16);
    pick("pan-most-crisp", pans, &|r| r.profile.crisp, 8);
    pick(
        "isolated",
        all.iter()
            .copied()
            .filter(|r| r.frame.peak > 200.0)
            .collect(),
        &|r| -r.profile.sharp_area,
        8,
    );
    println!(
        "profiles.csv, thumbs and groups are in {}",
        output.display()
    );
    Ok(())
}

//! Quick-pass measures on the CPU against the graphics card, on real photos
//! (needs `--features gpu`):
//! `cargo run --release -p framescout-core --features gpu --example gpu_bench -- <photo folder> [photos]`
//!
//! Reads (never writes) up to `photos` JPEGs spread over the folder (default
//! 200), decodes them to the proxy once, then times each step separately:
//! reading and decoding, the CPU measures (one core and all cores) and the
//! card (upload, compute and read-back, in batches). Also prints how far the
//! card's figures are from the CPU's.

use std::path::PathBuf;
use std::time::Instant;

use framescout_core::analyze::gpu::GpuMeasurer;
use framescout_core::analyze::profile::profile;
use framescout_core::analyze::quality::measure_frame;
use framescout_core::derive::proxy_source;
use framescout_core::meta::read_meta;
use framescout_core::scan::scan_folder;
use image::RgbImage;
use rayon::prelude::*;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().expect("usage: gpu_bench <folder> [photos]"));
    let limit: usize = args
        .next()
        .map_or(200, |value| value.parse().expect("photo count"));
    let photos: Vec<PathBuf> = scan_folder(&folder)
        .photos
        .into_iter()
        .map(|photo| photo.jpeg)
        .collect();
    let step = (photos.len() as f64 / limit as f64).max(1.0);
    let chosen: Vec<&PathBuf> = (0..limit.min(photos.len()))
        .map(|index| &photos[(index as f64 * step) as usize])
        .collect();

    let started = Instant::now();
    let images: Vec<RgbImage> = chosen
        .par_iter()
        .filter_map(|jpeg| proxy_source(jpeg, read_meta(jpeg).orientation).ok())
        .collect();
    let decode = started.elapsed();
    let n = images.len() as f64;
    println!(
        "{} photos read and decoded to {}×{} in {:.1?} ({:.1} ms per photo, all cores)",
        images.len(),
        images[0].width(),
        images[0].height(),
        decode,
        decode.as_secs_f64() * 1000.0 / n
    );

    let started = Instant::now();
    for image in images.iter().take(20) {
        let _ = measure_frame(image);
        let _ = profile(image);
    }
    let one_core = started.elapsed().as_secs_f64() * 1000.0 / images.len().min(20) as f64;
    let sample = images.len().min(20) as f64;
    let started = Instant::now();
    for image in images.iter().take(20) {
        let _ = measure_frame(image);
    }
    let sharpness_only = started.elapsed().as_secs_f64() * 1000.0 / sample;
    let started = Instant::now();
    for image in images.iter().take(20) {
        let _ = profile(image);
    }
    let profile_only = started.elapsed().as_secs_f64() * 1000.0 / sample;
    println!("one core: sharpness {sharpness_only:.1} ms, profile {profile_only:.1} ms per photo");
    let started = Instant::now();
    let cpu: Vec<_> = images
        .par_iter()
        .map(|image| (measure_frame(image).unwrap(), profile(image).unwrap()))
        .collect();
    let all_cores = started.elapsed().as_secs_f64() * 1000.0 / n;
    println!("CPU measures (sharpness + full profile): {one_core:.1} ms per photo on one core, {all_cores:.2} ms with all cores");

    let measurer = GpuMeasurer::new()?;
    println!("graphics card: {}", measurer.adapter);
    let refs: Vec<&RgbImage> = images.iter().collect();
    // Warm up: shader compilation and first allocations.
    measurer.measure(&refs[..1])?;
    for batch in [1usize, 16, 64] {
        let started = Instant::now();
        let mut gpu = Vec::with_capacity(refs.len());
        for chunk in refs.chunks(batch) {
            gpu.extend(measurer.measure(chunk)?);
        }
        let per = started.elapsed().as_secs_f64() * 1000.0 / n;
        println!("card, batches of {batch:>2}: {per:.2} ms per photo (upload, compute, read-back, tiles on CPU)");
        if batch == 64 {
            let mut worst = [0.0f64; 3];
            for ((frame, profile), card) in cpu.iter().zip(&gpu) {
                let off = |a: f64, b: f64| (a - b).abs() / b.abs().max(1e-9);
                worst[0] = worst[0].max(off(card.whole, frame.whole));
                worst[1] = worst[1].max(off(card.peak, frame.peak));
                worst[2] = worst[2].max(off(card.crisp, profile.crisp));
            }
            println!(
                "largest difference from the CPU: whole {:.2}%, sharpest tile {:.2}%, crisp {:.2}%",
                worst[0] * 100.0,
                worst[1] * 100.0,
                worst[2] * 100.0
            );
        }
    }
    Ok(())
}

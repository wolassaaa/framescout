//! Windows' own JPEG decoder (Windows Imaging Component, tried first by
//! `derive`) against `jpeg-decoder`, on real photos: time on one core from
//! file to the 1600-pixel proxy, how far the pixels differ and how far the
//! sharpness figures move.
//! `cargo run --release -p framescout-core --example wic_probe -- <photo folder> [photos]`

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use framescout_core::analyze::quality::measure_frame;
use framescout_core::derive::{proxy_source, SYSTEM_DECODER};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().expect("usage: wic_probe <folder> [photos]"));
    let limit: usize = args
        .next()
        .map_or(10, |value| value.parse().expect("photo count"));
    let files: Vec<PathBuf> = std::fs::read_dir(&folder)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("jpg"))
        })
        .take(limit)
        .collect();

    let mut time = [Duration::ZERO; 2];
    let (mut worst_pixel, mut mean_pixel, mut worst_sharpness) = (0.0f64, 0.0f64, 0.0f64);
    for file in &files {
        let mut proxies = Vec::new();
        for (index, system) in [false, true].into_iter().enumerate() {
            SYSTEM_DECODER.store(system, Ordering::Relaxed);
            let started = Instant::now();
            proxies.push(proxy_source(file, 1)?);
            time[index] += started.elapsed();
        }
        let (a, b) = (&proxies[0], &proxies[1]);
        anyhow::ensure!(a.dimensions() == b.dimensions(), "sizes differ");
        let difference: f64 = a
            .as_raw()
            .iter()
            .zip(b.as_raw())
            .map(|(x, y)| f64::from(x.abs_diff(*y)))
            .sum::<f64>()
            / a.as_raw().len() as f64;
        mean_pixel += difference / files.len() as f64;
        worst_pixel = worst_pixel.max(difference);
        let (fa, fb) = (measure_frame(a).unwrap(), measure_frame(b).unwrap());
        for (x, y) in [
            (fa.peak, fb.peak),
            (fa.whole, fb.whole),
            (fa.crisp, fb.crisp),
        ] {
            worst_sharpness = worst_sharpness.max((x - y).abs() / x.abs().max(1e-9));
        }
    }
    let n = files.len() as f64;
    let ms = |d: Duration| d.as_secs_f64() * 1000.0 / n;
    println!(
        "{} photos, one core, file to 1600-pixel proxy:",
        files.len()
    );
    println!("  jpeg-decoder {:6.1} ms per photo", ms(time[0]));
    println!("  Windows      {:6.1} ms per photo", ms(time[1]));
    println!(
        "  mean absolute pixel difference {mean_pixel:.2} levels (worst photo {worst_pixel:.2})"
    );
    println!(
        "  sharpness figures differ by at most {:.1}%",
        worst_sharpness * 100.0
    );
    Ok(())
}

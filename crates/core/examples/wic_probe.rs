//! The JPEG decoders `derive` can use, on real photos: `jpeg-decoder`,
//! Windows' own (Windows Imaging Component) and, when nvJPEG is found, the
//! graphics card's JPEG engine (`nvjpeg.rs`). Time from file to the
//! 1600-pixel proxy one photo at a time, and how far the pixels and the
//! sharpness figures move from `jpeg-decoder`'s.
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

    #[cfg(windows)]
    let card = framescout_core::nvjpeg::describe();
    #[cfg(not(windows))]
    let card: Option<String> = None;
    println!("{}", card.as_deref().unwrap_or("no graphics card decoder"));
    // jpeg-decoder, Windows, the card.
    let decoders: &[(&str, bool, bool)] = if card.is_some() {
        &[
            ("jpeg-decoder", false, false),
            ("Windows", true, false),
            ("card", true, true),
        ]
    } else {
        &[("jpeg-decoder", false, false), ("Windows", true, false)]
    };
    let count = decoders.len();
    let mut time = vec![Duration::ZERO; count];
    let mut mean_pixel = vec![0.0f64; count];
    let mut worst_pixel = vec![0.0f64; count];
    let mut mean_sharpness = vec![[0.0f64; 3]; count];
    let mut worst_sharpness = vec![0.0f64; count];
    for file in &files {
        let mut proxies = Vec::new();
        for (index, (_, system, gpu)) in decoders.iter().enumerate() {
            SYSTEM_DECODER.store(*system, Ordering::Relaxed);
            #[cfg(windows)]
            framescout_core::nvjpeg::set_gpu_decoding(*gpu);
            #[cfg(not(windows))]
            let _ = gpu;
            let started = Instant::now();
            proxies.push(proxy_source(file, 1)?);
            time[index] += started.elapsed();
        }
        let reference = &proxies[0];
        let reference_frame = measure_frame(reference).unwrap();
        for (index, proxy) in proxies.iter().enumerate().skip(1) {
            anyhow::ensure!(reference.dimensions() == proxy.dimensions(), "sizes differ");
            let difference: f64 = reference
                .as_raw()
                .iter()
                .zip(proxy.as_raw())
                .map(|(x, y)| f64::from(x.abs_diff(*y)))
                .sum::<f64>()
                / reference.as_raw().len() as f64;
            mean_pixel[index] += difference / files.len() as f64;
            worst_pixel[index] = worst_pixel[index].max(difference);
            let frame = measure_frame(proxy).unwrap();
            for (measure, (x, y)) in [
                (reference_frame.peak, frame.peak),
                (reference_frame.whole, frame.whole),
                (reference_frame.crisp, frame.crisp),
            ]
            .into_iter()
            .enumerate()
            {
                let change = (y - x) / x.abs().max(1e-9);
                mean_sharpness[index][measure] += change / files.len() as f64;
                worst_sharpness[index] = worst_sharpness[index].max(change.abs());
            }
        }
    }
    let n = files.len() as f64;
    let ms = |d: Duration| d.as_secs_f64() * 1000.0 / n;
    println!(
        "{} photos, one at a time, file to 1600-pixel proxy:",
        files.len()
    );
    for (index, (name, _, _)) in decoders.iter().enumerate() {
        print!("  {name:12} {:6.1} ms per photo", ms(time[index]));
        if index > 0 {
            print!(
                "; pixels differ by {:.2} levels on average (worst photo {:.2}); sharpest tile {:+.1}%, whole frame {:+.1}%, crisp {:+.1}% on average, worst {:.1}%",
                mean_pixel[index],
                worst_pixel[index],
                mean_sharpness[index][0] * 100.0,
                mean_sharpness[index][1] * 100.0,
                mean_sharpness[index][2] * 100.0,
                worst_sharpness[index] * 100.0
            );
        }
        println!();
    }
    Ok(())
}

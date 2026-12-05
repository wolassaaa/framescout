//! Where decoding time goes, on one core: reading the file, the JPEG decode
//! at each DCT scale, and the resizes down to preview and proxy size.
//! `cargo run --release -p framescout-core --example decode_probe -- <photo folder> [photos]`

use std::path::PathBuf;
use std::time::{Duration, Instant};

use framescout_core::analyze::quality::measure_frame;
use framescout_core::derive::fit_long_edge;
use image::imageops::FilterType;
use image::{DynamicImage, RgbImage};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().expect("usage: decode_probe <folder> [photos]"));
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
    let mut read = Duration::ZERO;
    let mut decode = [Duration::ZERO; 4];
    let mut resize = Duration::ZERO;
    let mut fast = Duration::ZERO;
    let mut zune = Duration::ZERO;
    let mut worst = 0.0f64;
    let mut sizes = [(0u16, 0u16); 4];
    for file in &files {
        let started = Instant::now();
        let bytes = std::fs::read(file)?;
        read += started.elapsed();
        // `image`'s own JPEG decoder (zune-jpeg), full size only.
        let started = Instant::now();
        let _ = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)?;
        zune += started.elapsed();
        // Full size, 1/2, 1/4, 1/8.
        for (index, divisor) in [1u16, 2, 4, 8].into_iter().enumerate() {
            let mut decoder = jpeg_decoder::Decoder::new(bytes.as_slice());
            decoder.read_info()?;
            let info = decoder.info().unwrap();
            decoder.scale(info.width.div_ceil(divisor), info.height.div_ceil(divisor))?;
            let started = Instant::now();
            let pixels = decoder.decode()?;
            decode[index] += started.elapsed();
            let info = decoder.info().unwrap();
            sizes[index] = (info.width, info.height);
            if divisor == 2 {
                let image = DynamicImage::ImageRgb8(
                    RgbImage::from_raw(u32::from(info.width), u32::from(info.height), pixels)
                        .unwrap(),
                );
                let started = Instant::now();
                let preview = image.resize(2560, 2560, FilterType::Triangle);
                let slow_proxy = preview.resize(1600, 1600, FilterType::Triangle);
                resize += started.elapsed();
                let started = Instant::now();
                let fast_proxy = fit_long_edge(fit_long_edge(image, 2560), 1600);
                fast += started.elapsed();
                // How far the sharpness figures move with the SIMD resize.
                let slow = measure_frame(&slow_proxy.to_rgb8()).unwrap();
                let quick = measure_frame(&fast_proxy.to_rgb8()).unwrap();
                worst = worst.max((quick.peak - slow.peak).abs() / slow.peak.max(1e-9));
                worst = worst.max((quick.whole - slow.whole).abs() / slow.whole.max(1e-9));
            }
        }
    }
    let n = files.len() as f64;
    let ms = |d: Duration| d.as_secs_f64() * 1000.0 / n;
    println!("{} photos, one core, per photo:", files.len());
    println!("  read file            {:7.1} ms", ms(read));
    for (index, divisor) in [1, 2, 4, 8].into_iter().enumerate() {
        println!(
            "  decode at 1/{divisor} ({}×{}) {:7.1} ms",
            sizes[index].0,
            sizes[index].1,
            ms(decode[index])
        );
    }
    println!(
        "  decode, image crate (zune-jpeg, full size) {:5.1} ms",
        ms(zune)
    );
    println!(
        "  resize 1/2 → 2560 → 1600 {:5.1} ms (image crate)",
        ms(resize)
    );
    println!("  same with SIMD resize    {:5.1} ms", ms(fast));
    println!("  sharpness difference at most {:.1}%", worst * 100.0);
    Ok(())
}

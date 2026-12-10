//! Read-only speed check against a real folder:
//! `cargo run --release -p framescout-core --example bench_import -- <photo folder> [sample]`
//! The library and cache go to a temporary directory that is deleted afterwards.
//! `FRAMESCOUT_JPEG` and `FRAMESCOUT_ENCODER` pick the decoder and encoder
//! to compare (see below).

use std::time::{Instant, SystemTime};

use framescout_core::{DerivedKind, Library};
use rayon::prelude::*;

fn main() -> anyhow::Result<()> {
    // `FRAMESCOUT_JPEG=jpeg-decoder` compares against the decoder used
    // before Windows' own; `FRAMESCOUT_JPEG=gpu` lets the worker threads
    // decode on the graphics card's JPEG engine (needs nvJPEG, see
    // `nvjpeg.rs`), as the app's background jobs do.
    match std::env::var("FRAMESCOUT_JPEG").as_deref() {
        Ok("jpeg-decoder") => {
            framescout_core::derive::SYSTEM_DECODER
                .store(false, std::sync::atomic::Ordering::Relaxed);
            println!("decoder: jpeg-decoder");
        }
        #[cfg(windows)]
        Ok("gpu") => {
            rayon::ThreadPoolBuilder::new()
                .start_handler(|_| framescout_core::nvjpeg::set_gpu_decoding(true))
                .build_global()?;
            println!(
                "decoder: {}",
                framescout_core::nvjpeg::describe()
                    .unwrap_or_else(|| "graphics card unavailable, Windows' own".into())
            );
        }
        _ => {}
    }
    // `FRAMESCOUT_ENCODER=image` compares against the encoder used before
    // Windows' own.
    if std::env::var("FRAMESCOUT_ENCODER").as_deref() == Ok("image") {
        framescout_core::derive::SYSTEM_ENCODER.store(false, std::sync::atomic::Ordering::Relaxed);
        println!("encoder: image");
    }
    let mut args = std::env::args().skip(1);
    let folder = args.next().expect("usage: bench_import <folder> [sample]");
    let sample: usize = args
        .next()
        .map_or(200, |value| value.parse().expect("sample count"));
    // Skip photos earlier runs may have pulled into the OS file cache.
    let offset: usize = args
        .next()
        .map_or(0, |value| value.parse().expect("offset"));
    let data = tempfile::tempdir()?;
    let library = Library::open(data.path())?;

    let started = Instant::now();
    let shoot = library.import_folder(folder.as_ref())?;
    println!(
        "import: {} photos ({} with RAW, {} RAW-only) in {:.2?}",
        shoot.photo_count,
        shoot.raw_count,
        shoot.raw_only,
        started.elapsed()
    );

    let photos = library.photos(&shoot.id)?;
    let sample: Vec<_> = photos.iter().skip(offset).take(sample).collect();
    let modified_before: Vec<SystemTime> = sample
        .iter()
        .map(|photo| std::fs::metadata(&photo.jpeg_path).and_then(|m| m.modified()))
        .collect::<Result<_, _>>()?;

    let first = Instant::now();
    library.ensure_derived(&sample[0].id, DerivedKind::Preview)?;
    println!("first preview (cold): {:.2?}", first.elapsed());

    let started = Instant::now();
    let failures = sample
        .par_iter()
        .skip(1)
        .filter(|photo| library.ensure_all(&photo.id).is_err())
        .count();
    let elapsed = started.elapsed();
    let count = sample.len() - 1;
    println!(
        "thumb+preview, one read each: {count} images in {elapsed:.2?} ({:.1} ms/image wall, {failures} failed)",
        elapsed.as_secs_f64() * 1000.0 / count as f64
    );

    let unchanged = sample.iter().zip(&modified_before).all(|(photo, before)| {
        std::fs::metadata(&photo.jpeg_path)
            .and_then(|m| m.modified())
            .ok()
            == Some(*before)
    });
    println!("sources unchanged: {unchanged}");
    if let Some(photo) = sample.first() {
        println!(
            "example: {} | {:?} | {:?} | {:?}",
            photo.file_name, photo.meta.camera, photo.meta.lens, photo.meta.captured_at
        );
    }
    Ok(())
}

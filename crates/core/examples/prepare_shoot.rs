//! Gets a folder ready to cull without opening the window, with the app's own
//! code and into the app's own library:
//! `cargo run --release -p framescout-core --features detector --example prepare_shoot -- <folder> [--data <app data folder>] [--model <model.onnx>] [--threads <n>]`
//!
//! Imports the folder as the app does (a folder imported before keeps its
//! marks), makes every thumbnail, preview and quick sharpness score, then
//! runs the subject detector over every photo it has not seen and stores
//! category, score and box. Opening the shoot in the app afterwards finds
//! all of it done, so review by burst (`B`) is ranked from the start.
//!
//! Photos are only read; nothing is written next to them. The library is
//! `%LOCALAPPDATA%\com.framescout.app` unless `--data` names another folder.
//! The model is found as the app finds it: `--model`, `FRAMESCOUT_MODEL`,
//! then `models\owlv2\model.onnx` or `models\yolox_s.onnx` in the data
//! folder or a folder above the working directory. Do not run it while the
//! app has the same shoot open.
//!
//! Each thread decodes a whole camera JPEG at a time, a few hundred
//! megabytes for 45 megapixels, so the default is 4 threads: on a machine
//! whose memory is mostly taken, one thread per core runs out of it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use anyhow::{bail, Context};
use framescout_core::analyze::subject::{analyse, model_name, model_path, Finder};
use framescout_core::library::{eager_previews, Library};
use framescout_core::DerivedKind;
use rayon::prelude::*;

fn main() -> anyhow::Result<()> {
    let usage =
        "usage: prepare_shoot <folder> [--data <dir>] [--model <model.onnx>] [--threads <n>]";
    let mut folder = None;
    let mut data = None;
    let mut model = None;
    let mut threads = 4;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => data = Some(PathBuf::from(args.next().context(usage)?)),
            "--model" => model = Some(PathBuf::from(args.next().context(usage)?)),
            "--threads" => threads = args.next().context(usage)?.parse::<usize>()?.max(1),
            _ if folder.is_none() => folder = Some(PathBuf::from(arg)),
            _ => bail!(usage),
        }
    }
    let folder = folder.context(usage)?;
    let data = match data {
        Some(data) => data,
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?)
            .join("com.framescout.app"),
    };
    let named = model.or_else(|| std::env::var_os("FRAMESCOUT_MODEL").map(PathBuf::from));
    let mut roots = vec![data.clone()];
    roots.extend(std::env::current_dir()?.ancestors().map(PathBuf::from));
    let model = model_path(named.as_deref(), &roots)
        .context("no detector model found (models\\owlv2\\model.onnx or --model)")?;
    let name = model_name(&model);

    // As the app does: decode on the graphics card's JPEG engine when nvJPEG
    // is there.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .start_handler(|_| {
            #[cfg(windows)]
            framescout_core::nvjpeg::set_gpu_decoding(true);
        })
        .build()?;

    let started = Instant::now();
    // As the app does: thumbnails and previews beside the photos.
    let library = Library::open_beside_photos(&data, &data.join("cache"))?;
    let shoot = library.import_folder(&folder)?;
    let photos = library.photos(&shoot.id)?;
    println!("library: {}", data.display());
    println!("threads: {threads}");
    println!(
        "shoot: {} — {} photos, {} unreadable ({:.1} s)",
        shoot.root,
        photos.len(),
        shoot.unreadable,
        started.elapsed().as_secs_f64()
    );
    if shoot.unreadable > 0 {
        println!("some of the folder could not be read: no photo record was removed");
    }

    // Thumbnails, previews and quick scores. With the cache's drive short of
    // room, thumbnails only, as the app does.
    let previews = eager_previews(library.cache_free_space(&folder));
    if !previews {
        println!("the cache's drive is short of room: thumbnails only, previews when shown");
    }
    let cached = Instant::now();
    let done = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let shown = Mutex::new(Instant::now());
    let total = photos.len();
    pool.install(|| {
        photos.par_iter().for_each(|photo| {
            let fallback = || {
                if previews {
                    library.ensure_all(&photo.id).map(|_| ())
                } else {
                    library
                        .ensure_derived(&photo.id, DerivedKind::Thumb)
                        .map(|_| ())
                }
            };
            if library.prepare_with(&photo.id, previews).is_err() && fallback().is_err() {
                failed.fetch_add(1, Ordering::Relaxed);
            }
            let done = done.fetch_add(1, Ordering::Relaxed) + 1;
            let mut shown = shown.lock().unwrap();
            if shown.elapsed().as_secs() >= 10 {
                *shown = Instant::now();
                eprintln!("previews {done} / {total}");
            }
        });
    });
    let cache_seconds = cached.elapsed().as_secs_f64();
    println!(
        "previews and quick scores: {total} photos in {cache_seconds:.0} s ({:.0} ms a photo), {} failed",
        cache_seconds * 1000.0 / total.max(1) as f64,
        failed.load(Ordering::Relaxed)
    );

    // The subject detector, one call at a time as in the app.
    let loading = Instant::now();
    let finder = Finder::load(&model)?;
    // The CLIP judge, when its files are beside the detector's.
    let clip = framescout_core::analyze::subject::clip_path(&roots)
        .and_then(|folder| framescout_core::analyze::clip::Clip::load(&folder).ok());
    // With the judge, cars stored without its reading are judged as well.
    let jobs = library.subjects_pending(&shoot.id, name, clip.is_some())?;
    eprintln!("CLIP judge: {}", if clip.is_some() { "on" } else { "off" });
    println!(
        "model: {name} ({}), loaded in {:.1} s; {} photos to look at",
        model.display(),
        loading.elapsed().as_secs_f64(),
        jobs.len()
    );
    let looked = Instant::now();
    let done = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let pending = jobs.len();
    pool.install(|| {
        jobs.par_iter().for_each(|job| {
            match analyse(&finder, clip.as_ref(), &job.jpeg, job.orientation)
                .and_then(|subject| library.store_subject(job, name, &subject))
            {
                Ok(()) => {}
                Err(error) => {
                    failed.fetch_add(1, Ordering::Relaxed);
                    eprintln!("{}: {error:#}", job.jpeg.display());
                }
            }
            let done = done.fetch_add(1, Ordering::Relaxed) + 1;
            let mut shown = shown.lock().unwrap();
            if shown.elapsed().as_secs() >= 10 {
                *shown = Instant::now();
                eprintln!("subjects {done} / {pending}");
            }
        });
    });
    let look_seconds = looked.elapsed().as_secs_f64();
    println!(
        "subjects: {pending} photos in {look_seconds:.0} s ({:.0} ms a photo), {} failed",
        look_seconds * 1000.0 / pending.max(1) as f64,
        failed.load(Ordering::Relaxed)
    );

    // What the shoot looks like now.
    let photos = library.photos(&shoot.id)?;
    let mut categories: BTreeMap<String, usize> = BTreeMap::new();
    let mut bands = [0usize; 5];
    let mut scored = 0;
    for subject in photos.iter().filter_map(|photo| photo.subject.as_ref()) {
        scored += 1;
        *categories
            .entry(
                serde_json::to_string(&subject.category)?
                    .trim_matches('"')
                    .to_string(),
            )
            .or_default() += 1;
        bands[usize::from(subject.score.min(99) / 20)] += 1;
    }
    println!("with a subject score: {scored} of {}", photos.len());
    println!("categories: {categories:?}");
    println!(
        "scores 0-19: {}, 20-39: {}, 40-59: {}, 60-79: {}, 80-100: {}",
        bands[0], bands[1], bands[2], bands[3], bands[4]
    );
    println!("took {:.0} s in all", started.elapsed().as_secs_f64());
    Ok(())
}

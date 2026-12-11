//! Looks again at photos the app's library already has subject results for,
//! with the code as it is now, and compares:
//! `cargo run --release -p framescout-core --features detector --example subject_recheck -- <shoot folder> [photos] [--data <dir>] [--threads <n>]`
//!
//! Takes `photos` (default 200) from the middle of the shoot, in capture
//! order, and runs the detector over them as the app does (nvJPEG on, the
//! threads given, default 2). Prints the time a photo, then how many keep
//! their category and score and in how many bursts the best-scored photo
//! changes, with the photos and bursts that moved. A change to how photos are
//! read or measured that should not change results is checked with it (the
//! model on DirectML gives the same answer for the same pixels). Reads the
//! library and the photos; stores no result.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use anyhow::{bail, Context};
use framescout_core::analyze::subject::{analyse, model_name, model_path, Finder, Subject};
use framescout_core::library::{Library, Photo};
use rayon::prelude::*;

fn main() -> anyhow::Result<()> {
    let usage = "usage: subject_recheck <shoot folder> [photos] [--data <dir>] [--threads <n>]";
    let mut folder = None;
    let mut count = 200;
    let mut data = None;
    let mut threads = 2;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => data = Some(PathBuf::from(args.next().context(usage)?)),
            "--threads" => threads = args.next().context(usage)?.parse::<usize>()?.max(1),
            _ if folder.is_none() => folder = Some(arg),
            _ => count = arg.parse().context(usage)?,
        }
    }
    let folder = folder.context(usage)?;
    let data = match data {
        Some(data) => data,
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?)
            .join("com.framescout.app"),
    };
    let mut roots = vec![data.clone()];
    roots.extend(std::env::current_dir()?.ancestors().map(PathBuf::from));
    let model = model_path(None, &roots).context("no detector model found")?;

    let library = Library::open(&data)?;
    let wanted = folder.trim_end_matches('\\').to_lowercase();
    let Some(shoot) = library.shoots()?.into_iter().find(|shoot| {
        shoot
            .root
            .trim_start_matches(r"\\?\")
            .trim_end_matches('\\')
            .to_lowercase()
            == wanted
    }) else {
        bail!("no shoot in {} has the root {folder}", data.display());
    };
    // Stored results are only comparable when the same model made them.
    let photos: Vec<Photo> = library
        .photos(&shoot.id)?
        .into_iter()
        .filter(|photo| photo.subject.is_some())
        .collect();
    let start = photos.len().saturating_sub(count) / 2;
    let photos: Vec<Photo> = photos.into_iter().skip(start).take(count).collect();
    println!(
        "{}: {} photos with a stored result, from {start}; {threads} threads",
        shoot.name,
        photos.len()
    );

    let finder = Finder::load(&model)?;
    // The CLIP judge, when its files are beside the detector's.
    let clip = framescout_core::analyze::subject::clip_path(&roots)
        .and_then(|folder| framescout_core::analyze::clip::Clip::load(&folder).ok());
    eprintln!("CLIP judge: {}", if clip.is_some() { "on" } else { "off" });
    println!(
        "{} ({}) on {}",
        finder.name(),
        model_name(&model),
        finder.device()
    );
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .start_handler(|_| {
            #[cfg(windows)]
            framescout_core::nvjpeg::set_gpu_decoding(true);
        })
        .build()?;
    let failed = AtomicUsize::new(0);
    let started = Instant::now();
    let now: Vec<Option<Subject>> = pool.install(|| {
        photos
            .par_iter()
            .map(|photo| {
                analyse(
                    &finder,
                    clip.as_ref(),
                    Path::new(&photo.jpeg_path),
                    photo.meta.orientation,
                )
                .inspect_err(|_| {
                    failed.fetch_add(1, Ordering::Relaxed);
                })
                .ok()
            })
            .collect()
    });
    println!(
        "{:.0} ms a photo, {} failed",
        started.elapsed().as_secs_f64() * 1000.0 / photos.len().max(1) as f64,
        failed.load(Ordering::Relaxed)
    );

    let category = |subject: &Subject| serde_json::to_string(&subject.category).unwrap_or_default();
    let (mut both, mut same, mut within_5) = (0, 0, 0);
    let mut largest = 0;
    let mut best: BTreeMap<u32, [(u8, usize); 2]> = BTreeMap::new();
    for (index, photo) in photos.iter().enumerate() {
        let (Some(before), Some(after)) = (&photo.subject, &now[index]) else {
            continue;
        };
        both += 1;
        let difference = before.score.abs_diff(after.score);
        same += usize::from(category(before) == category(after) && difference == 0);
        within_5 += usize::from(difference <= 5);
        largest = largest.max(difference);
        if difference > 5 || category(before) != category(after) {
            println!(
                "  {}: {} {} -> {} {}",
                photo.file_name,
                category(before),
                before.score,
                category(after),
                after.score
            );
        }
        let entry = best
            .entry(photo.burst)
            .or_insert([(before.score, index), (after.score, index)]);
        if before.score > entry[0].0 {
            entry[0] = (before.score, index);
        }
        if after.score > entry[1].0 {
            entry[1] = (after.score, index);
        }
    }
    let share = |n: usize| 100.0 * n as f64 / both.max(1) as f64;
    println!("looked at again: {both}");
    println!(
        "same category and score: {same} ({:.1} %); score within 5: {within_5} ({:.1} %); largest difference {largest}",
        share(same),
        share(within_5)
    );
    let changed: Vec<_> = best.values().filter(|[a, b]| a.1 != b.1).collect();
    println!(
        "bursts: {}, best photo changes in {}",
        best.len(),
        changed.len()
    );
    for [before, after] in changed {
        println!(
            "  {} ({}) -> {} ({})",
            photos[before.1].file_name, before.0, photos[after.1].file_name, after.0
        );
    }
    Ok(())
}

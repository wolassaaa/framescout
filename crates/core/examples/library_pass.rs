//! Runs every pixel-maths judgement over the first share of each shoot, in
//! capture order, and leaves samples to look at instead of every frame:
//! `cargo run --release -p framescout-core --example library_pass -- <output> <share> <name>=<folder>[;<folder>] ...`
//!
//! Each `name=folders` is one shoot (one day), its folders scanned together
//! and sorted by capture time; the first `share` of it (0.3 is 30 %) is
//! measured. Photos are only read. Writes to `<output>`: `photos.csv` (one
//! row per photo: verdict, reasons, tone, exposure notes, burst, sharpest
//! in burst, near-identical run) and, under `look\`, small copies of a
//! sample of each kind of verdict: every rejected and smeared frame up to
//! 40, one in ten of the rest of the questions, one in fifty of the frames
//! kept without a remark, and a few whole bursts with the pick marked.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use framescout_core::analyze::exposure::{judge_exposure, shoot_key, ExposureNote, Style};
use framescout_core::analyze::profile::{hash_distance, profile, Profile};
use framescout_core::analyze::quality::{measure_frame, Frame};
use framescout_core::analyze::{Reason, Score, Verdict, MOTORSPORT};
use framescout_core::bursts::{capture_seconds, BURST_GAP_SECONDS};
use framescout_core::derive::{fit_long_edge, proxy_source};
use framescout_core::meta::{read_meta, PhotoMeta};
use framescout_core::scan::scan_folder;
use image::DynamicImage;
use rayon::prelude::*;

/// Hash distance (of 64 bits) under which neighbours in a burst count as
/// the same picture.
const SAME_PICTURE: u32 = 8;

struct Photo {
    shoot: String,
    jpeg: PathBuf,
    meta: PhotoMeta,
    seconds: Option<f64>,
    frame: Frame,
    profile: Profile,
    score: Score,
    notes: Vec<ExposureNote>,
    burst: usize,
    burst_size: usize,
    burst_pick: bool,
    run: usize,
}

fn shutter(seconds: Option<f64>) -> String {
    match seconds {
        Some(s) if s > 0.0 && s < 1.0 => format!("1_{:.0}", 1.0 / s),
        Some(s) => format!("{s}s"),
        None => "-".into(),
    }
}

fn note_text(note: &ExposureNote) -> String {
    match note {
        ExposureNote::NoHighlights { p99 } => format!("no-highlights {p99:.2}"),
        ExposureNote::BlownHighlights { share } => format!("blown {share:.2}"),
        ExposureNote::OffShoot { stops } => format!("off-shoot {stops:+.1}"),
    }
}

/// A 480-pixel copy, named so the sheet says what was decided.
fn keep_copy(photo: &Photo, index: usize, folder: &Path, mark: &str) -> anyhow::Result<()> {
    let image = proxy_source(&photo.jpeg, photo.meta.orientation)?;
    let small = fit_long_edge(DynamicImage::ImageRgb8(image), 480).to_rgb8();
    let name = format!(
        "{}_{index:05}_{mark}_p{:04.0}_c{:04.0}_{}_{}.jpg",
        photo.shoot,
        photo.frame.peak.min(9999.0),
        photo.frame.crisp.min(9999.0),
        shutter(photo.meta.exposure_time),
        photo.jpeg.file_stem().unwrap_or_default().to_string_lossy()
    );
    small.save(folder.join(name))?;
    Ok(())
}

/// Every `step`-th of `indices`, at most `cap` of them.
fn every(indices: &[usize], step: usize, cap: usize) -> Vec<usize> {
    indices
        .iter()
        .copied()
        .step_by(step.max(1))
        .take(cap)
        .collect()
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: library_pass <output> <share> <name>=<folder>[;<folder>] ...";
    let output = PathBuf::from(args.next().expect(usage));
    let share: f64 = args.next().expect(usage).parse()?;
    let shoots: Vec<(String, Vec<PathBuf>)> = args
        .map(|arg| {
            let (name, folders) = arg.split_once('=').expect(usage);
            (
                name.to_string(),
                folders.split(';').map(PathBuf::from).collect(),
            )
        })
        .collect();
    let look = output.join("look");
    fs::create_dir_all(&look)?;

    let started = Instant::now();
    let mut photos: Vec<Photo> = Vec::new();
    for (name, folders) in &shoots {
        // Capture order from EXIF alone, then the first share of it.
        let mut listed: Vec<(PathBuf, PhotoMeta)> = folders
            .iter()
            .flat_map(|folder| scan_folder(folder).photos)
            .collect::<Vec<_>>()
            .into_par_iter()
            .map(|scan| {
                let meta = read_meta(&scan.jpeg);
                (scan.jpeg, meta)
            })
            .collect();
        let time = |meta: &PhotoMeta| {
            meta.captured_at
                .as_deref()
                .and_then(capture_seconds)
                .unwrap_or(f64::MAX)
        };
        listed.sort_by(|a, b| time(&a.1).total_cmp(&time(&b.1)).then(a.0.cmp(&b.0)));
        let total = listed.len();
        listed.truncate((total as f64 * share).ceil() as usize);
        let measuring = Instant::now();
        let mut measured: Vec<Photo> = listed
            .into_par_iter()
            .filter_map(|(jpeg, meta)| {
                let image = match proxy_source(&jpeg, meta.orientation) {
                    Ok(image) => image,
                    Err(error) => {
                        eprintln!("{}: {error:#}", jpeg.display());
                        return None;
                    }
                };
                let frame = measure_frame(&image)?;
                Some(Photo {
                    shoot: name.clone(),
                    seconds: meta.captured_at.as_deref().and_then(capture_seconds),
                    score: Score::new(&frame, meta.exposure_time, &MOTORSPORT),
                    profile: profile(&image)?,
                    frame,
                    jpeg,
                    meta,
                    notes: Vec::new(),
                    burst: 0,
                    burst_size: 0,
                    burst_pick: false,
                    run: 0,
                })
            })
            .collect();
        println!(
            "{name}: {} of {total} photos measured in {:.1?} ({:.1} ms a photo, all cores, from {})",
            measured.len(),
            measuring.elapsed(),
            measuring.elapsed().as_secs_f64() * 1000.0 / measured.len().max(1) as f64,
            folders
                .iter()
                .map(|f| f.display().to_string())
                .collect::<Vec<_>>()
                .join(" + ")
        );

        // Exposure against this shoot's typical frame.
        let profiles: Vec<&Profile> = measured.iter().map(|p| &p.profile).collect();
        let key = shoot_key(&profiles);
        for photo in &mut measured {
            photo.notes = judge_exposure(&photo.profile, key, Style::Standard);
        }
        // Bursts as the app cuts them, their sharpest frame, and runs of
        // near-identical neighbours inside a burst.
        let first_burst = photos.last().map_or(0, |p| p.burst + 1);
        let first_run = photos.last().map_or(0, |p| p.run + 1);
        for i in 0..measured.len() {
            let (burst, run) = if i == 0 {
                (first_burst, first_run)
            } else {
                let (a, b) = (&measured[i - 1], &measured[i]);
                let gap = match (a.seconds, b.seconds) {
                    (Some(x), Some(y)) => y - x,
                    _ => f64::MAX,
                };
                let joined =
                    (0.0..=BURST_GAP_SECONDS).contains(&gap) && a.meta.camera == b.meta.camera;
                let same = joined && hash_distance(a.profile.hash, b.profile.hash) <= SAME_PICTURE;
                (a.burst + usize::from(!joined), a.run + usize::from(!same))
            };
            measured[i].burst = burst;
            measured[i].run = run;
        }
        let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, photo) in measured.iter().enumerate() {
            members.entry(photo.burst).or_default().push(i);
        }
        for list in members.values() {
            let pick = *list
                .iter()
                .max_by(|&&x, &&y| measured[x].frame.peak.total_cmp(&measured[y].frame.peak))
                .unwrap();
            for &i in list {
                measured[i].burst_size = list.len();
                measured[i].burst_pick = list.len() > 1 && i == pick;
            }
        }
        photos.extend(measured);
    }
    println!(
        "{} photos in {:.1?} in all",
        photos.len(),
        started.elapsed()
    );

    // The table.
    let mut csv = String::from(
        "shoot,index,file,shutter,iso,peak,whole,crisp,verdict,reasons,tone,key,exposure,burst,burst_size,burst_pick,run\n",
    );
    for (index, p) in photos.iter().enumerate() {
        csv.push_str(&format!(
            "{},{index},{},{},{},{:.1},{:.1},{:.1},{:?},{},{:?},{:.3},{},{},{},{},{}\n",
            p.shoot,
            p.jpeg.display(),
            shutter(p.meta.exposure_time),
            p.meta.iso.map(|i| i.to_string()).unwrap_or_default(),
            p.frame.peak,
            p.frame.whole,
            p.frame.crisp,
            p.score.verdict,
            p.score
                .reasons
                .iter()
                .map(|r| format!("{r:?}"))
                .collect::<Vec<_>>()
                .join(" "),
            p.profile.tone,
            p.profile.key,
            p.notes.iter().map(note_text).collect::<Vec<_>>().join(" "),
            p.burst,
            p.burst_size,
            p.burst_pick,
            p.run
        ));
    }
    fs::write(output.join("photos.csv"), csv)?;

    // Counts.
    let count = |test: &dyn Fn(&Photo) -> bool| photos.iter().filter(|p| test(p)).count();
    for shoot in shoots.iter().map(|(n, _)| n) {
        let of = |test: &dyn Fn(&Photo) -> bool| count(&|p: &Photo| &p.shoot == shoot && test(p));
        println!(
            "{shoot}: keep {}, review {}, reject {} | soft {}, smeared {}, panning protected {} | exposure notes {} | bursts {}, frames in a near-identical run {}",
            of(&|p| p.score.verdict == Verdict::Keep),
            of(&|p| p.score.verdict == Verdict::Review),
            of(&|p| p.score.verdict == Verdict::Reject),
            of(&|p| p.score.reasons.contains(&Reason::Soft)),
            of(&|p| p.score.reasons.contains(&Reason::Smeared)),
            of(&|p| p.score.reasons.contains(&Reason::PanningProtected)),
            of(&|p| !p.notes.is_empty()),
            photos.iter().filter(|p| &p.shoot == shoot).map(|p| p.burst).collect::<std::collections::BTreeSet<_>>().len(),
            {
                let mut runs: BTreeMap<usize, usize> = BTreeMap::new();
                for p in photos.iter().filter(|p| &p.shoot == shoot) {
                    *runs.entry(p.run).or_default() += 1;
                }
                runs.values().filter(|n| **n > 1).sum::<usize>()
            }
        );
    }
    let mut tones: BTreeMap<String, usize> = BTreeMap::new();
    for p in &photos {
        *tones.entry(format!("{:?}", p.profile.tone)).or_default() += 1;
    }
    println!("tones: {tones:?}");

    // Samples to look at.
    let indices = |test: &dyn Fn(&Photo) -> bool| -> Vec<usize> {
        (0..photos.len()).filter(|&i| test(&photos[i])).collect()
    };
    let rejected = indices(&|p| p.score.verdict == Verdict::Reject);
    let smeared = indices(&|p| p.score.reasons.contains(&Reason::Smeared));
    let soft = indices(&|p| {
        p.score.verdict == Verdict::Review && !p.score.reasons.contains(&Reason::Smeared)
    });
    let exposure = indices(&|p| !p.notes.is_empty());
    let quiet = indices(&|p| p.score.verdict == Verdict::Keep && p.notes.is_empty());
    let fit = |list: &[usize], cap: usize| list.len().div_ceil(cap);
    let mut chosen: Vec<(usize, &str, String)> = Vec::new();
    for (group, list, step) in [
        ("1-reject", &rejected, fit(&rejected, 40)),
        ("2-smeared", &smeared, fit(&smeared, 40)),
        ("3-review", &soft, 10.max(fit(&soft, 40))),
        ("4-exposure", &exposure, 10.max(fit(&exposure, 40))),
        ("5-keep", &quiet, 50.max(fit(&quiet, 60))),
    ] {
        for i in every(list, step, 60) {
            let p = &photos[i];
            let mark = match group {
                "4-exposure" => p
                    .notes
                    .iter()
                    .map(note_text)
                    .collect::<Vec<_>>()
                    .join("+")
                    .replace(' ', ""),
                _ => format!("{:?}", p.score.verdict).to_lowercase(),
            };
            chosen.push((i, group, mark));
        }
        println!(
            "{group}: {} in all, {} copied",
            list.len(),
            every(list, step, 60).len()
        );
    }
    // Whole bursts of 5 to 15 frames, spread over the pass, pick marked.
    let mut bursts: Vec<usize> = photos
        .iter()
        .filter(|p| (5..=15).contains(&p.burst_size))
        .map(|p| p.burst)
        .collect();
    bursts.dedup();
    let burst_step = bursts.len().div_ceil(8).max(1);
    for &burst in bursts.iter().step_by(burst_step) {
        for i in indices(&|p| p.burst == burst) {
            let mark = if photos[i].burst_pick { "PICK" } else { "-" };
            chosen.push((i, "6-bursts", format!("b{burst}{mark}")));
        }
    }
    chosen.par_iter().for_each(|(i, group, mark)| {
        let folder = look.join(group);
        let _ = fs::create_dir_all(&folder);
        if let Err(error) = keep_copy(&photos[*i], *i, &folder, mark) {
            eprintln!("copy {}: {error:#}", photos[*i].jpeg.display());
        }
    });
    println!("photos.csv and samples are in {}", output.display());
    Ok(())
}

//! Trains the small learned model (`analyze::learn`) on a photographer's own
//! decisions and says how well it would have predicted them, against the
//! fixed sharpness rule:
//! `cargo run --release -p framescout-core --example cull_model -- <photo folder> <output folder> [--rated N]`
//!
//! Reads (never writes) every JPEG in the folder. A photo's decision comes
//! from the XMP sidecar next to it or its RAW (`xmp:Rating`): rated `N` stars
//! or more (default 1) is kept, a Lightroom reject (-1) or fewer stars is not.
//! Photos without a sidecar are left out of training. Writes
//! `features.csv` (every photo, so a later run or another tool can reuse the
//! measures) and prints cross-validated results by burst (a burst is never
//! split between training and testing), the weights and, for the photos the
//! model doubts most, the reasons it gives.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use framescout_core::analyze::exposure::shoot_key;
use framescout_core::analyze::learn::{auc, features, Inputs, Model, FEATURES, FEATURE_COUNT};
use framescout_core::analyze::profile::{profile, Profile};
use framescout_core::analyze::quality::{measure_frame, Frame};
use framescout_core::bursts::{capture_seconds, BURST_GAP_SECONDS};
use framescout_core::derive::proxy_source;
use framescout_core::meta::{read_meta, PhotoMeta};
use framescout_core::scan::scan_folder;
use framescout_core::xmp::read_value;
use rayon::prelude::*;

const NS_XMP: &str = "http://ns.adobe.com/xap/1.0/";

struct Photo {
    jpeg: PathBuf,
    meta: PhotoMeta,
    frame: Frame,
    profile: Profile,
    rating: Option<i32>,
}

fn rating_beside(jpeg: &Path, raw: Option<&Path>) -> Option<i32> {
    [Some(jpeg), raw].into_iter().flatten().find_map(|file| {
        let text = fs::read_to_string(file.with_extension("xmp")).ok()?;
        read_value(&text, NS_XMP, "Rating")?.trim().parse().ok()
    })
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(
        args.next()
            .expect("usage: cull_model <folder> <output> [--rated N]"),
    );
    let output = PathBuf::from(args.next().expect("output folder"));
    let mut rated = 1;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--rated" => rated = args.next().expect("stars").parse()?,
            other => anyhow::bail!("unknown option {other}"),
        }
    }
    fs::create_dir_all(&output)?;

    let mut scanned = scan_folder(&folder).photos;
    scanned.sort_by(|a, b| a.jpeg.cmp(&b.jpeg));
    let started = Instant::now();
    let mut photos: Vec<Photo> = scanned
        .par_iter()
        .filter_map(|scan| {
            let meta = read_meta(&scan.jpeg);
            let image = proxy_source(&scan.jpeg, meta.orientation).ok()?;
            Some(Photo {
                frame: measure_frame(&image)?,
                profile: profile(&image)?,
                rating: rating_beside(&scan.jpeg, scan.raw.as_deref()),
                jpeg: scan.jpeg.clone(),
                meta,
            })
        })
        .collect();
    photos.sort_by(|a, b| {
        let time = |p: &Photo| {
            p.meta
                .captured_at
                .as_deref()
                .and_then(capture_seconds)
                .unwrap_or(f64::MAX)
        };
        time(a)
            .total_cmp(&time(b))
            .then_with(|| a.jpeg.cmp(&b.jpeg))
    });
    println!(
        "{} photos measured in {:.1?}",
        photos.len(),
        started.elapsed()
    );

    // Bursts as the app cuts them, then each photo's features.
    let mut burst = vec![0usize; photos.len()];
    for i in 1..photos.len() {
        let gap = match (
            photos[i - 1]
                .meta
                .captured_at
                .as_deref()
                .and_then(capture_seconds),
            photos[i]
                .meta
                .captured_at
                .as_deref()
                .and_then(capture_seconds),
        ) {
            (Some(a), Some(b)) => b - a,
            _ => f64::MAX,
        };
        let joined = (0.0..=BURST_GAP_SECONDS).contains(&gap)
            && photos[i - 1].meta.camera == photos[i].meta.camera;
        burst[i] = burst[i - 1] + usize::from(!joined);
    }
    let bursts = burst.last().map_or(0, |b| b + 1);
    let mut best = vec![0.0f64; bursts];
    let mut size = vec![0usize; bursts];
    for (photo, &b) in photos.iter().zip(&burst) {
        best[b] = best[b].max(photo.frame.peak);
        size[b] += 1;
    }
    let profiles: Vec<&Profile> = photos.iter().map(|p| &p.profile).collect();
    let key = shoot_key(&profiles);
    let rows: Vec<[f64; FEATURE_COUNT]> = photos
        .iter()
        .zip(&burst)
        .map(|(photo, &b)| {
            features(&Inputs {
                frame: &photo.frame,
                profile: &photo.profile,
                exposure_time: photo.meta.exposure_time,
                iso: photo.meta.iso,
                shoot_key: key,
                burst_best: best[b],
                burst_size: size[b],
            })
        })
        .collect();

    let mut csv = format!("file,burst,rating,{}\n", FEATURES.join(","));
    for ((photo, row), b) in photos.iter().zip(&rows).zip(&burst) {
        csv.push_str(&format!(
            "{},{b},{},{}\n",
            photo.jpeg.file_name().unwrap().to_string_lossy(),
            photo.rating.map_or(String::new(), |r| r.to_string()),
            row.iter()
                .map(|v| format!("{v:.5}"))
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    fs::write(output.join("features.csv"), csv)?;

    let labelled: Vec<usize> = (0..photos.len())
        .filter(|&i| photos[i].rating.is_some())
        .collect();
    let kept: Vec<bool> = labelled
        .iter()
        .map(|&i| photos[i].rating.unwrap() >= rated)
        .collect();
    let keeps = kept.iter().filter(|k| **k).count();
    println!(
        "{} photos have a decision in a sidecar: {keeps} kept ({rated}+ stars), {} not",
        labelled.len(),
        labelled.len() - keeps
    );
    if keeps < 5 || labelled.len() - keeps < 5 {
        println!("too few of one kind to train on; features.csv is written for later");
        return Ok(());
    }

    // Five folds by burst.
    let folds = 5;
    let mut model_scores = vec![0.0; labelled.len()];
    for fold in 0..folds {
        let train: Vec<usize> = (0..labelled.len())
            .filter(|&k| burst[labelled[k]] % folds != fold)
            .collect();
        let x: Vec<[f64; FEATURE_COUNT]> = train.iter().map(|&k| rows[labelled[k]]).collect();
        let y: Vec<bool> = train.iter().map(|&k| kept[k]).collect();
        let Some(model) = Model::train(&x, &y, 1.0) else {
            println!("fold {fold}: only one kind of decision in training; skipped");
            continue;
        };
        for k in (0..labelled.len()).filter(|&k| burst[labelled[k]] % folds == fold) {
            model_scores[k] = model.predict(&rows[labelled[k]]);
        }
    }
    let rule = |k: usize, feature: usize| rows[labelled[k]][feature];
    let column = |feature: usize| {
        (0..labelled.len())
            .map(|k| rule(k, feature))
            .collect::<Vec<f64>>()
    };
    println!("cross-validated AUC (0.5 is guessing, 1 is perfect):");
    println!(
        "  learned model                 {:.3}",
        auc(&model_scores, &kept).unwrap_or(f64::NAN)
    );
    println!(
        "  sharpest tile alone           {:.3}",
        auc(&column(0), &kept).unwrap_or(f64::NAN)
    );
    println!(
        "  share of the burst's best     {:.3}",
        auc(&column(3), &kept).unwrap_or(f64::NAN)
    );

    let x: Vec<[f64; FEATURE_COUNT]> = labelled.iter().map(|&i| rows[i]).collect();
    let model = Model::train(&x, &kept, 1.0).expect("both kinds present");
    println!("weights on all decisions (per standard deviation, log-odds):");
    let mut order: Vec<usize> = (0..FEATURE_COUNT).collect();
    order.sort_by(|&a, &b| model.weights[b].abs().total_cmp(&model.weights[a].abs()));
    for &j in &order {
        println!("  {:<22} {:+.2}", FEATURES[j], model.weights[j]);
    }
    fs::write(
        output.join("model.json"),
        serde_json::to_string_pretty(&model)?,
    )?;

    println!("kept photos the model doubts most, with its reasons:");
    let mut doubted: Vec<usize> = (0..labelled.len()).filter(|&k| kept[k]).collect();
    doubted.sort_by(|&a, &b| model_scores[a].total_cmp(&model_scores[b]));
    for &k in doubted.iter().take(8) {
        let i = labelled[k];
        let reasons: Vec<String> = model
            .explain(&rows[i], 3)
            .iter()
            .map(|push| format!("{} {:+.1}", push.feature, push.amount))
            .collect();
        println!(
            "  {} kept, model {:.2}: {}",
            photos[i].jpeg.file_name().unwrap().to_string_lossy(),
            model_scores[k],
            reasons.join(", ")
        );
    }
    Ok(())
}

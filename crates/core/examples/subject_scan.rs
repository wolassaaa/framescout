//! What the subject detector adds to the quick pass, on a contiguous run of
//! real photos (bursts kept whole):
//! `cargo run --release -p framescout-core --features detector --example subject_scan -- <model.onnx> <output> <folder> [first] [count]`
//!
//! Reads (never writes) `count` photos (default 400) from `first` in
//! capture order. Finds vehicles and people with YOLOX on the 1600-pixel
//! proxy, takes the largest confident vehicle as the subject (a person when
//! there is none), and measures sharpness inside its box the way the quick
//! pass measures the frame. Prints how often a subject is found, the time
//! per photo, how many frames look sharp only outside the subject, and in
//! how many bursts the pick changes when bursts are judged by the subject.
//! Each photo also gets a scorecard (`analyze::scorecard`): a category and a
//! weighted score out of 100 with the parts that cost points; the best score
//! of each burst is its suggested pick. `index.html` shows every photo (from
//! `all\`) to sort and filter by score and category.
//! Writes `subjects.csv` and, under `look\`, copies with the boxes drawn:
//! `1-soft-subject` (sharp somewhere, the subject soft), `2-burst-<n>` (bursts
//! whose pick changes: `T` is the old pick, `S` the new) and `3-sample`
//! (one in twenty, to see what the detector finds).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use framescout_core::analyze::clip::{Clip, Verdict};
use framescout_core::analyze::detect::{Detection, Detector};
use framescout_core::analyze::owl::Owl;
use framescout_core::analyze::quality::{measure_frame, Frame};
use framescout_core::analyze::scorecard::{scorecard, Found, Inputs, Kind, Scorecard};
use framescout_core::analyze::MOTORSPORT;
use framescout_core::bursts::{capture_seconds, BURST_GAP_SECONDS};
use framescout_core::derive::{fit_long_edge, proxy_source, zoom_source};
use framescout_core::meta::{read_meta, PhotoMeta};
use framescout_core::scan::scan_folder;
use image::{DynamicImage, Rgb, RgbImage};
use rayon::prelude::*;

/// What a racing car may be taken for (COCO has no racing cars).
const VEHICLES: [&str; 7] = [
    "car",
    "truck",
    "bus",
    "motorcycle",
    "airplane",
    "train",
    "boat",
];

struct Photo {
    jpeg: PathBuf,
    meta: PhotoMeta,
    frame: Frame,
    detections: Vec<Detection>,
    /// Index into `detections`.
    subject: Option<usize>,
    /// Measures inside the subject's box.
    inside: Option<Frame>,
    /// Measures inside the subject's box on the frame decoded at
    /// `ZOOM_EDGE`: the car looked at closely.
    zoomed: Option<Frame>,
    /// CLIP's verdict on the close look, when `FRAMESCOUT_CLIP` names the
    /// folder of its two models.
    clip: Option<Verdict>,
    burst: usize,
    detect_time: Duration,
    card: Scorecard,
}

/// The subject: the vehicle with the most confidence times size times
/// focus, else the person with the most confidence times size. Focus counts
/// because the photographer focuses on the subject while COCO, which has no
/// racing cars, is often surer of a road car in the background (`car` 0.84)
/// than of the F1 car in front (`motorcycle` 0.38): the factor runs from 0.3
/// for a box smeared or out of focus (`crisp` 600 or less) to 1.3 for one
/// sharp in every direction (3,000 or more). People cut off by the bottom
/// edge are spectators in front of the lens, never the subject. A vehicle
/// box over 40% of the frame is usually a false one spanning the barrier,
/// so it only counts when nothing else is found. (Tried and dropped: taking
/// boxes of 0.5 and up first, which picked the road car; requiring a wide
/// box clear of the frame edges, which dropped cars entering the frame.)
fn choose(
    detections: &[Detection],
    crisp: &[Option<f64>],
    width: f32,
    height: f32,
) -> Option<usize> {
    let weight = |i: usize| {
        let d = &detections[i];
        let size =
            f64::from(d.confidence * ((d.area[2] - d.area[0]) * (d.area[3] - d.area[1])).sqrt());
        let focus = crisp[i].map_or(1.0, |c| {
            0.3 + ((c.max(1.0).ln() - 600f64.ln()) / (3000f64.ln() - 600f64.ln())).clamp(0.0, 1.0)
        });
        size * focus
    };
    let shaped =
        |d: &Detection| (d.area[2] - d.area[0]) * (d.area[3] - d.area[1]) <= 0.4 * width * height;
    let best = |wanted: &dyn Fn(&Detection) -> bool| {
        (0..detections.len())
            .filter(|&i| wanted(&detections[i]))
            .max_by(|&a, &b| weight(a).total_cmp(&weight(b)))
    };
    let any_vehicle = |d: &Detection| VEHICLES.contains(&d.label);
    let vehicle = |d: &Detection| any_vehicle(d) && shaped(d);
    let person = |d: &Detection| d.label == "person" && d.area[3] < 0.97 * height;
    best(&vehicle)
        .or_else(|| best(&|d| person(d) && d.confidence >= 0.5))
        .or_else(|| best(&person))
        .or_else(|| best(&any_vehicle))
}

fn crop(image: &RgbImage, area: [f32; 4]) -> Option<RgbImage> {
    let left = area[0].max(0.0) as u32;
    let top = area[1].max(0.0) as u32;
    let right = (area[2] as u32).min(image.width());
    let bottom = (area[3] as u32).min(image.height());
    (right > left + 24 && bottom > top + 24)
        .then(|| image::imageops::crop_imm(image, left, top, right - left, bottom - top).to_image())
}

fn draw_box(image: &mut RgbImage, area: [f32; 4], scale: f32, colour: Rgb<u8>) {
    let (w, h) = image.dimensions();
    let [l, t, r, b] = area.map(|v| (v * scale).max(0.0) as u32);
    let (r, b) = (r.min(w - 1), b.min(h - 1));
    for thickness in 0..2 {
        for x in l..=r {
            for y in [t + thickness, b.saturating_sub(thickness)] {
                if y < h {
                    image.put_pixel(x, y, colour);
                }
            }
        }
        for y in t..=b {
            for x in [l + thickness, r.saturating_sub(thickness)] {
                if x < w {
                    image.put_pixel(x, y, colour);
                }
            }
        }
    }
}

/// A 480-pixel copy with every detection drawn (the subject in yellow).
fn thumbnail(photo: &Photo, path: &Path) -> anyhow::Result<()> {
    let image = proxy_source(&photo.jpeg, photo.meta.orientation)?;
    let scale = 480.0 / image.width().max(image.height()) as f32;
    let mut small = fit_long_edge(DynamicImage::ImageRgb8(image), 480).to_rgb8();
    for (index, detection) in photo.detections.iter().enumerate() {
        let colour = if Some(index) == photo.subject {
            Rgb([255, 220, 0])
        } else if VEHICLES.contains(&detection.label) {
            Rgb([0, 160, 255])
        } else {
            Rgb([255, 80, 80])
        };
        draw_box(&mut small, detection.area, scale, colour);
    }
    small.save(path)?;
    Ok(())
}

/// `thumbnail` into `folder`, named with the tile and subject sharpness and
/// the score.
fn keep_copy(photo: &Photo, folder: &Path, name: &str) -> anyhow::Result<()> {
    fs::create_dir_all(folder)?;
    thumbnail(
        photo,
        &folder.join(format!(
            "{name}_p{:04.0}_s{:04.0}_c{:03.0}_{}.jpg",
            photo.frame.peak.min(9999.0),
            photo.inside.map_or(0.0, |f| f.peak).min(9999.0),
            photo.card.score,
            photo.jpeg.file_stem().unwrap_or_default().to_string_lossy()
        )),
    )
}

/// The scorecard from the detections: vehicles and people only.
#[allow(clippy::too_many_arguments)]
fn score(
    image: &RgbImage,
    frame: &Frame,
    detections: &[Detection],
    subject: Option<usize>,
    inside: Option<&Frame>,
    zoomed: Option<&Frame>,
    clip: Option<Verdict>,
    confident: f32,
) -> Scorecard {
    let mut found = Vec::new();
    let mut subject_at = None;
    for (index, detection) in detections.iter().enumerate() {
        let kind = if VEHICLES.contains(&detection.label) {
            Kind::Vehicle
        } else if detection.label == "person" {
            Kind::Person
        } else {
            continue;
        };
        if Some(index) == subject {
            subject_at = Some(found.len());
        }
        found.push(Found {
            kind,
            confidence: detection.confidence,
            area: detection.area,
        });
    }
    scorecard(&Inputs {
        width: image.width() as f32,
        height: image.height() as f32,
        frame,
        found: &found,
        subject: subject_at,
        inside,
        zoomed,
        clip: clip.map(|verdict| verdict.sharp),
        confident,
        preset: &MOTORSPORT,
    })
}

/// The subject's box is measured again on the photo decoded this large (half
/// a 45-megapixel frame's side, 2.56 times the proxy). Full size would cost
/// 134 MB a photo on each thread.
const ZOOM_EDGE: u32 = 4096;
/// The close look is shrunk to at most this long edge before measuring.
const ZOOM_LOOK: u32 = 1024;

/// YOLOX (COCO classes) or OWLv2 (text queries), by the model's file name.
enum Finder {
    Yolo(Detector),
    Owl(Owl),
}

impl Finder {
    fn load(model: &Path) -> anyhow::Result<Self> {
        let name = model.to_string_lossy().to_lowercase();
        Ok(if name.contains("owl") {
            Finder::Owl(Owl::load(model)?)
        } else {
            Finder::Yolo(Detector::load(model)?)
        })
    }

    fn name(&self) -> &'static str {
        match self {
            Finder::Yolo(_) => "YOLOX",
            Finder::Owl(_) => "OWLv2",
        }
    }

    fn device(&self) -> &'static str {
        match self {
            Finder::Yolo(detector) => detector.device,
            Finder::Owl(owl) => owl.device,
        }
    }

    /// From this score a person counts as surely found.
    fn confident(&self) -> f32 {
        match self {
            Finder::Yolo(_) => 0.5,
            Finder::Owl(_) => 0.2,
        }
    }

    fn find(&self, image: &RgbImage) -> anyhow::Result<Vec<Detection>> {
        match self {
            Finder::Yolo(detector) if std::env::var_os("FRAMESCOUT_NO_TILES").is_some() => {
                detector.detect(image)
            }
            Finder::Yolo(detector) => detector.detect_tiled(image),
            Finder::Owl(owl) => owl.detect(image),
        }
    }
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: subject_scan <model.onnx> <output> <folder> [first] [count]";
    let model = PathBuf::from(args.next().expect(usage));
    let output = PathBuf::from(args.next().expect(usage));
    let folder = PathBuf::from(args.next().expect(usage));
    let first: usize = args.next().map_or(0, |v| v.parse().expect("first"));
    let count: usize = args.next().map_or(400, |v| v.parse().expect("count"));
    let look = output.join("look");
    fs::create_dir_all(&look)?;
    let zoom_folder = output.join("zoom");
    fs::create_dir_all(&zoom_folder)?;

    let started = Instant::now();
    let finder = Finder::load(&model)?;
    let clip = std::env::var_os("FRAMESCOUT_CLIP")
        .map(|folder| Clip::load(Path::new(&folder)))
        .transpose()?;
    if let Some(clip) = &clip {
        println!("CLIP on {}", clip.device);
    }
    println!(
        "{} on {} loaded in {:.1?}",
        finder.name(),
        finder.device(),
        started.elapsed()
    );

    let mut listed: Vec<(PathBuf, PhotoMeta)> = scan_folder(&folder)
        .photos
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
    let listed: Vec<_> = listed.into_iter().skip(first).take(count).collect();

    let started = Instant::now();
    let mut photos: Vec<Photo> = listed
        .into_par_iter()
        .filter_map(|(jpeg, meta)| {
            let image = proxy_source(&jpeg, meta.orientation).ok()?;
            let frame = measure_frame(&image)?;
            let detecting = Instant::now();
            let detections = finder.find(&image).ok()?;
            let detect_time = detecting.elapsed();
            // How sharp each vehicle is in every direction, to tell the car
            // in focus from one in the background.
            let crisp: Vec<Option<f64>> = detections
                .iter()
                .map(|d| {
                    VEHICLES
                        .contains(&d.label)
                        .then(|| crop(&image, d.area).and_then(|part| measure_frame(&part)))
                        .flatten()
                        .map(|f| f.crisp)
                })
                .collect();
            let subject = choose(
                &detections,
                &crisp,
                image.width() as f32,
                image.height() as f32,
            );
            let inside = subject
                .and_then(|index| crop(&image, detections[index].area))
                .and_then(|part| measure_frame(&part));
            // The subject's box again, on a larger decode of the photo.
            // A copy of the close look is kept to show beside the score.
            let mut verdict = None;
            let zoomed = subject.and_then(|index| {
                let zoom = zoom_source(&jpeg, meta.orientation, ZOOM_EDGE).ok()?;
                let scale = zoom.width() as f32 / image.width() as f32;
                let part = crop(&zoom, detections[index].area.map(|v| v * scale))?;
                // CLIP looks at the full-size crop, in windows of its own.
                verdict = clip
                    .as_ref()
                    .and_then(|clip| clip.judge(&part).ok().flatten());
                // No larger than ZOOM_LOOK: a small car is looked at more
                // closely than on the proxy, a car filling the frame is not
                // blown up past what its own size needs, so cars of every
                // size are judged at a like scale.
                let part = if part.width().max(part.height()) > ZOOM_LOOK {
                    fit_long_edge(DynamicImage::ImageRgb8(part), ZOOM_LOOK).to_rgb8()
                } else {
                    part
                };
                let view = fit_long_edge(DynamicImage::ImageRgb8(part.clone()), 800);
                let stem = jpeg.file_stem().unwrap_or_default().to_string_lossy();
                view.to_rgb8()
                    .save(zoom_folder.join(format!("{stem}.jpg")))
                    .ok()?;
                measure_frame(&part)
            });
            let card = score(
                &image,
                &frame,
                &detections,
                subject,
                inside.as_ref(),
                zoomed.as_ref(),
                verdict,
                finder.confident(),
            );
            Some(Photo {
                jpeg,
                meta,
                frame,
                detections,
                subject,
                inside,
                zoomed,
                clip: verdict,
                burst: 0,
                detect_time,
                card,
            })
        })
        .collect();
    let elapsed = started.elapsed();
    photos.sort_by(|a, b| {
        time(&a.meta)
            .total_cmp(&time(&b.meta))
            .then(a.jpeg.cmp(&b.jpeg))
    });
    let n = photos.len().max(1);
    let detect_total: Duration = photos.iter().map(|p| p.detect_time).sum();
    println!(
        "{} photos in {elapsed:.1?} ({:.1} ms a photo, all cores, decode and measures included); detection alone {:.1} ms a photo (calls take turns on the card)",
        photos.len(),
        elapsed.as_secs_f64() * 1000.0 / n as f64,
        detect_total.as_secs_f64() * 1000.0 / n as f64
    );

    // Bursts as the app cuts them.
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
        photos[i].burst =
            photos[i - 1].burst + usize::from(!(0.0..=BURST_GAP_SECONDS).contains(&gap));
    }

    let vehicles = photos
        .iter()
        .filter(|p| {
            p.subject
                .is_some_and(|i| VEHICLES.contains(&p.detections[i].label))
        })
        .count();
    let people = photos
        .iter()
        .filter(|p| p.subject.is_some_and(|i| p.detections[i].label == "person"))
        .count();
    println!(
        "subject found: vehicle {vehicles}, person only {people}, nothing {}",
        photos.len() - vehicles - people
    );
    let mut labels: BTreeMap<&str, usize> = BTreeMap::new();
    for detection in photos.iter().flat_map(|p| &p.detections) {
        *labels.entry(detection.label).or_default() += 1;
    }
    println!("detections by class: {labels:?}");

    // Sharp somewhere, but the subject is soft: what the tile rule misses.
    let soft: Vec<usize> = (0..photos.len())
        .filter(|&i| {
            let p = &photos[i];
            p.frame.peak >= MOTORSPORT.review_below
                && p.inside
                    .is_some_and(|inside| inside.peak < MOTORSPORT.review_below)
        })
        .collect();
    println!(
        "kept by the sharpest-tile rule but the subject under {} inside its box: {}",
        MOTORSPORT.review_below,
        soft.len()
    );
    for &i in soft.iter().take(48) {
        keep_copy(&photos[i], &look.join("1-soft-subject"), &format!("{i:05}"))?;
    }

    // Bursts judged by the subject instead of the sharpest tile.
    let mut bursts: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, p) in photos.iter().enumerate() {
        bursts.entry(p.burst).or_default().push(i);
    }
    let (mut judged, mut changed) = (0, Vec::new());
    for (burst, members) in &bursts {
        if members.len() < 3 || members.iter().any(|&i| photos[i].inside.is_none()) {
            continue;
        }
        judged += 1;
        let by = |key: &dyn Fn(&Photo) -> f64| {
            *members
                .iter()
                .max_by(|&&a, &&b| key(&photos[a]).total_cmp(&key(&photos[b])))
                .unwrap()
        };
        let tile = by(&|p| p.frame.peak);
        let subject = by(&|p| p.card.score);
        if tile != subject {
            changed.push((*burst, tile, subject));
        }
    }
    println!(
        "bursts of 3 or more with a subject in every frame: {judged}; picked by score instead of the sharpest tile, the pick changes in {}",
        changed.len()
    );
    for (burst, tile, subject) in changed.iter().take(10) {
        for &i in &bursts[burst] {
            let mark = if i == *tile && i == *subject {
                "TS"
            } else if i == *tile {
                "T"
            } else if i == *subject {
                "S"
            } else {
                "-"
            };
            keep_copy(
                &photos[i],
                &look.join(format!("2-burst-{burst:04}")),
                &format!("{i:05}{mark}"),
            )?;
        }
    }
    for i in (0..photos.len()).step_by(20) {
        keep_copy(&photos[i], &look.join("3-sample"), &format!("{i:05}"))?;
    }

    // Categories and scores.
    let mut by_category: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for p in &photos {
        by_category
            .entry(format!("{:?}", p.card.category))
            .or_default()
            .push(p.card.score);
    }
    for (category, scores) in &mut by_category {
        scores.sort_by(f64::total_cmp);
        let at = |q: f64| scores[((scores.len() - 1) as f64 * q).round() as usize];
        println!(
            "{category}: {} photos, score 10% {:.0} / median {:.0} / 90% {:.0}",
            scores.len(),
            at(0.1),
            at(0.5),
            at(0.9)
        );
    }

    // The best score in every burst of two or more: the suggested pick.
    let mut picked = vec![false; photos.len()];
    for members in bursts.values().filter(|m| m.len() >= 2) {
        let best = members
            .iter()
            .max_by(|&&a, &&b| photos[a].card.score.total_cmp(&photos[b].card.score))
            .unwrap();
        picked[*best] = true;
    }

    // Every photo as a small copy with its boxes, and a page to sort them.
    let all = output.join("all");
    fs::create_dir_all(&all)?;
    photos
        .par_iter()
        .enumerate()
        .try_for_each(|(i, p)| thumbnail(p, &all.join(format!("{i:05}.jpg"))))?;
    let rows: Vec<serde_json::Value> = photos
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let subject = p.subject.map(|s| &p.detections[s]);
            serde_json::json!({
                "i": i,
                "file": p.jpeg.file_name().unwrap_or_default().to_string_lossy(),
                "burst": p.burst,
                "burstSize": bursts[&p.burst].len(),
                "picked": picked[i],
                "category": p.card.category,
                "score": (p.card.score * 10.0).round() / 10.0,
                "parts": p.card.parts,
                "cappedBy": p.card.capped_by,
                "subject": subject.map(|d| d.label),
                "confidence": subject.map(|d| d.confidence),
                "peak": p.frame.peak.round(),
                "subjectPeak": p.inside.map(|f| f.peak.round()),
                "zoomPeak": p.zoomed.map(|f| f.peak.round()),
                "zoomCrisp": p.zoomed.map(|f| f.crisp.round()),
                "clipSharp": p.clip.map(|v| (v.sharp * 100.0).round()),
                "clipMean": p.clip.map(|v| (v.mean * 100.0).round()),
                "shutter": p.meta.exposure_time,
            })
        })
        .collect();
    fs::write(
        output.join("index.html"),
        PAGE.replace("__DATA__", &serde_json::to_string(&rows)?),
    )?;

    let mut csv = String::from("index,file,burst,category,score,picked,peak,crisp,subject,confidence,subject_peak,subject_crisp,zoom_peak,zoom_crisp,clip_sharp,clip_mean,parts,detections
");
    for (i, p) in photos.iter().enumerate() {
        let subject = p.subject.map(|s| &p.detections[s]);
        csv.push_str(&format!(
            "{i},{},{},{:?},{:.1},{},{:.1},{:.1},{},{},{},{},{},{},{},{},{},{}
",
            p.jpeg.display(),
            p.burst,
            p.card.category,
            p.card.score,
            picked[i],
            p.frame.peak,
            p.frame.crisp,
            subject.map_or("", |d| d.label),
            subject.map_or(String::new(), |d| format!("{:.2}", d.confidence)),
            p.inside.map_or(String::new(), |f| format!("{:.1}", f.peak)),
            p.inside
                .map_or(String::new(), |f| format!("{:.1}", f.crisp)),
            p.zoomed.map_or(String::new(), |f| format!("{:.1}", f.peak)),
            p.zoomed
                .map_or(String::new(), |f| format!("{:.1}", f.crisp)),
            p.clip.map_or(String::new(), |v| format!("{:.3}", v.sharp)),
            p.clip.map_or(String::new(), |v| format!("{:.3}", v.mean)),
            p.card
                .parts
                .iter()
                .map(|part| format!("{:?}:{:.2}", part.part, part.value))
                .collect::<Vec<_>>()
                .join(" "),
            p.detections
                .iter()
                .map(|d| format!("{}:{:.2}", d.label, d.confidence))
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    fs::write(output.join("subjects.csv"), csv)?;
    println!(
        "index.html, subjects.csv and copies are in {}",
        output.display()
    );
    Ok(())
}

/// A sortable page of every photo: score, category, the parts that cost
/// points, and the suggested pick of each burst.
const PAGE: &str = include_str!("subject_scan.html");

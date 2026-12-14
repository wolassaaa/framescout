//! The subject of a photo and how good the photo is of it: what the app
//! stores for each photo once the detector has looked at it.
//!
//! A detector finds vehicles and people on the 1600-pixel proxy. One of them
//! is taken as the subject, its box is looked at closely on a larger decode
//! of the photo, and the scorecard (`scorecard`) turns that into a category,
//! a score out of 100 and the parts the score is made of. The score orders
//! the frames of a burst; like every suggestion it only proposes.
//!
//! The record (`Subject`) and the choice of the subject need no model and
//! are always built. Running a detector (`Finder`, `look`, `analyse`) needs
//! the `detector` feature. The source file is only ever read.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::scorecard::{Category, Found, Kind, Scorecard, Scored};

/// Bumped whenever the detector's use, the judge's captions or the scorecard
/// changes, so stored results are worked out again.
pub const SUBJECT_VERSION: u32 = 3;

/// What the detector and the scorecard made of one photo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subject {
    pub category: Category,
    /// 0 to 100.
    pub score: u8,
    /// The subject's box as shares of the frame: left, top, width, height.
    /// `None` when nothing was found.
    #[serde(rename = "box")]
    pub area: Option<[f32; 4]>,
    /// Each part's points and what it lost: the reasons for the score.
    pub parts: Vec<Scored>,
    /// For a car, the CLIP judge's chance that it is sharp rather than
    /// blurred (`clip::Verdict::sharp`), 0 to 1: the one look a fence in
    /// front does not fool. `None` when the judge did not run.
    #[serde(default)]
    pub sharp: Option<f32>,
    /// `focus::edge_whole` of the subject's box at preview size: whether
    /// the subject itself is sharp, wherever the camera's points fell.
    #[serde(default)]
    pub edge: Option<f64>,
    /// What the subject looks like: CLIP's unit-length embedding of its box
    /// (`Clip::judge_and_embed`). Kept in the library to group photos of the
    /// same car; too large to send to the interface with every photo.
    #[serde(skip)]
    pub look: Option<Vec<f32>>,
    /// For what the detector called a car, CLIP's chance that it is a
    /// racing car (`Clip::racing`), 0 to 1. Under [`RACING_LINE`] the
    /// subject is kept as a scene and no longer as a car.
    #[serde(default)]
    pub racing: Option<f32>,
    /// Whether the CLIP judge looked: it was there, and it did not fail on
    /// this photo. A car stored without it is judged by the pixel measures
    /// alone, which a fence fools, so it waits for the judge
    /// (`Library::subjects_pending`). Kept in the library only.
    #[serde(skip)]
    pub judged: bool,
}

/// The name the library keeps for the judge that looked at a subject.
pub const JUDGE_NAME: &str = "CLIP";

/// Under this chance of being a racing car, what the detector called a car
/// is kept as a scene: a screen, the fence and kerbs, a parade truck, the
/// people along the track. It is then not judged as a car, not grouped
/// with the cars, and its burst is left for the person to look at. Nothing
/// is proposed for rejection on this alone: some of these are frames to
/// keep. At 0.5 about 3 in 100 detected cars fall under it; around 0.5
/// 2 of 24 looked at were racing cars, around 0.8 already 3 of 12.
pub const RACING_LINE: f32 = 0.5;

impl Subject {
    /// From a scorecard and the subject's box (left, top, right, bottom) in
    /// the pixels of a frame `width` by `height`.
    pub fn new(card: &Scorecard, area: Option<[f32; 4]>, width: f32, height: f32) -> Self {
        let share = |[left, top, right, bottom]: [f32; 4]| {
            let left = (left / width).clamp(0.0, 1.0);
            let top = (top / height).clamp(0.0, 1.0);
            let right = (right / width).clamp(left, 1.0);
            let bottom = (bottom / height).clamp(top, 1.0);
            [left, top, right - left, bottom - top]
        };
        Self {
            category: card.category,
            score: card.score.round().clamp(0.0, 100.0) as u8,
            area: area.map(share),
            parts: card.parts.clone(),
            sharp: None,
            edge: None,
            look: None,
            racing: None,
            judged: false,
        }
    }

    /// Keeps CLIP's chance that the detected car is a racing car and, under
    /// [`RACING_LINE`], stops calling it a car. Other subjects are left alone.
    pub fn set_racing(&mut self, racing: f32) {
        if self.category != Category::Car {
            return;
        }
        self.racing = Some(racing);
        if racing < RACING_LINE {
            self.category = Category::Scene;
        }
    }
}

/// The subject among what the detector found, as an index into `found`: the
/// vehicle with the most confidence times size times focus, else the person
/// with the most confidence times size.
///
/// Focus counts because the photographer focuses on the subject, while a
/// detector is often surer of a road car in the background than of the
/// racing car in front: `crisp` holds how sharp each vehicle's box is in
/// every direction, and the factor runs from 0.3 for a box smeared or out of
/// focus (600 or less) to 1.3 for a sharp one (3,000 or more). People cut
/// off by the bottom edge are spectators in front of the lens, never the
/// subject. A vehicle box over 40% of the frame is usually a false one
/// spanning the barrier, so it only counts when nothing else is found.
/// (Tried and dropped: taking boxes of 0.5 and up first, which picked the
/// road car; requiring a wide box clear of the frame edges, which dropped
/// cars entering the frame.)
pub fn choose(found: &[Found], crisp: &[Option<f64>], width: f32, height: f32) -> Option<usize> {
    let size = |f: &Found| (f.area[2] - f.area[0]) * (f.area[3] - f.area[1]);
    let weight = |i: usize| {
        let focus = crisp.get(i).copied().flatten().map_or(1.0, |c| {
            0.3 + ((c.max(1.0).ln() - 600f64.ln()) / (3000f64.ln() - 600f64.ln())).clamp(0.0, 1.0)
        });
        f64::from(found[i].confidence * size(&found[i]).sqrt()) * focus
    };
    let best = |wanted: &dyn Fn(&Found) -> bool| {
        (0..found.len())
            .filter(|&i| wanted(&found[i]))
            .max_by(|&a, &b| weight(a).total_cmp(&weight(b)))
    };
    let any_vehicle = |f: &Found| f.kind == Kind::Vehicle;
    let vehicle = |f: &Found| any_vehicle(f) && size(f) <= 0.4 * width * height;
    let person = |f: &Found| f.kind == Kind::Person && f.area[3] < 0.97 * height;
    best(&vehicle)
        .or_else(|| best(&|f| person(f) && f.confidence >= 0.5))
        .or_else(|| best(&person))
        .or_else(|| best(&any_vehicle))
}

/// The detector's model file: `named` (what `FRAMESCOUT_MODEL` holds) when
/// that file is there, else the first of `models\owlv2\model.onnx` and
/// `models\yolox_s.onnx` found under `roots`, asked in order. `None` when
/// there is none: the app then runs without the detector.
pub fn model_path(named: Option<&Path>, roots: &[PathBuf]) -> Option<PathBuf> {
    if let Some(named) = named.filter(|path| path.is_file()) {
        return Some(named.to_path_buf());
    }
    roots
        .iter()
        .flat_map(|root| {
            let models = root.join("models");
            [
                models.join("owlv2").join("model.onnx"),
                models.join("yolox_s.onnx"),
            ]
        })
        .find(|path| path.is_file())
}

/// The folder of the CLIP judge's two files (`models\clip-b16`) under the
/// first of `roots` that has both; `None` when there is none: cars are
/// then judged without it.
pub fn clip_path(roots: &[PathBuf]) -> Option<PathBuf> {
    roots
        .iter()
        .map(|root| root.join("models").join("clip-b16"))
        .find(|folder| {
            folder.join("vision_model.onnx").is_file() && folder.join("text_model.onnx").is_file()
        })
}

/// The detector a model file holds, as it is shown and stored: a path with
/// "owl" in it is OWLv2, anything else YOLOX.
pub fn model_name(model: &Path) -> &'static str {
    if model.to_string_lossy().to_lowercase().contains("owl") {
        "OWLv2"
    } else {
        "YOLOX"
    }
}

#[cfg(feature = "detector")]
pub use finding::{analyse, look, Finder, Look, VEHICLES};

#[cfg(feature = "detector")]
mod finding {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use anyhow::{anyhow, Result};
    use image::{DynamicImage, RgbImage};

    use super::{choose, model_name, Subject};
    use crate::analyze::clip::{Clip, Verdict};
    use crate::analyze::detect::{Detection, Detector};
    use crate::analyze::focus;
    use crate::analyze::owl::Owl;
    use crate::analyze::quality::{measure_frame, Frame};
    use crate::analyze::scorecard::{scorecard, Category, Found, Inputs, Kind, Scorecard};
    use crate::analyze::MOTORSPORT;
    use crate::derive::{fit_long_edge, proxy_of, zoom_source, DerivedKind};

    /// What a racing car may be taken for (COCO has no racing cars).
    pub const VEHICLES: [&str; 7] = [
        "car",
        "truck",
        "bus",
        "motorcycle",
        "airplane",
        "train",
        "boat",
    ];

    /// The subject's box is measured again on the photo decoded this large
    /// (half a 45-megapixel frame's side, 2.56 times the proxy). Full size
    /// would cost 134 MB a photo on each thread.
    const ZOOM_EDGE: u32 = 4096;
    /// The close look is shrunk to at most this long edge before measuring.
    const ZOOM_LOOK: u32 = 1024;

    /// YOLOX (COCO classes) or OWLv2 (text queries), by the model's path.
    pub enum Finder {
        Yolo(Detector),
        Owl(Owl),
    }

    impl Finder {
        /// OWLv2 or YOLOX, as [`model_name`] reads the path.
        pub fn load(model: &Path) -> Result<Self> {
            Ok(if model_name(model) == "OWLv2" {
                Finder::Owl(Owl::load(model)?)
            } else {
                Finder::Yolo(Detector::load(model)?)
            })
        }

        /// The same name [`model_name`] gives the file it was loaded from.
        pub fn name(&self) -> &'static str {
            match self {
                Finder::Yolo(_) => "YOLOX",
                Finder::Owl(_) => "OWLv2",
            }
        }

        /// What runs the model: "DirectML" or "CPU".
        pub fn device(&self) -> &'static str {
            match self {
                Finder::Yolo(detector) => detector.device,
                Finder::Owl(owl) => owl.device,
            }
        }

        /// From this score a person counts as surely found.
        pub fn confident(&self) -> f32 {
            match self {
                Finder::Yolo(_) => 0.5,
                Finder::Owl(_) => 0.2,
            }
        }

        pub fn find(&self, image: &RgbImage) -> Result<Vec<Detection>> {
            match self {
                Finder::Yolo(detector) if std::env::var_os("FRAMESCOUT_NO_TILES").is_some() => {
                    detector.detect(image)
                }
                Finder::Yolo(detector) => detector.detect_tiled(image),
                Finder::Owl(owl) => owl.detect(image),
            }
        }
    }

    /// Everything worked out for one photo, for research tools that print
    /// and page it. The app keeps only [`Subject`].
    pub struct Look {
        /// The proxy's size: boxes are in its pixels.
        pub width: u32,
        pub height: u32,
        /// Measures of the whole frame.
        pub frame: Frame,
        pub detections: Vec<Detection>,
        /// Index into `detections`.
        pub subject: Option<usize>,
        /// Measures inside the subject's box.
        pub inside: Option<Frame>,
        /// Measures inside the subject's box on the larger decode.
        pub zoomed: Option<Frame>,
        /// CLIP's verdict on the close look, when a CLIP judge was given.
        pub clip: Option<Verdict>,
        /// `focus::edge_whole` of the subject's box at preview size.
        pub edge: Option<f64>,
        /// CLIP's embedding of the subject's box, with the verdict.
        pub embedding: Option<Vec<f32>>,
        /// Whether a CLIP judge was given and did not fail on this photo
        /// (it may have had nothing to judge: no subject, or one too small).
        pub judged: bool,
        pub detect_time: Duration,
        pub card: Scorecard,
    }

    fn crop(image: &RgbImage, area: [f32; 4]) -> Option<RgbImage> {
        let left = area[0].max(0.0) as u32;
        let top = area[1].max(0.0) as u32;
        let right = (area[2] as u32).min(image.width());
        let bottom = (area[3] as u32).min(image.height());
        (right > left + 24 && bottom > top + 24).then(|| {
            image::imageops::crop_imm(image, left, top, right - left, bottom - top).to_image()
        })
    }

    fn kind(label: &str) -> Option<Kind> {
        if VEHICLES.contains(&label) {
            Some(Kind::Vehicle)
        } else if label == "person" {
            Some(Kind::Person)
        } else {
            None
        }
    }

    /// Reads the photo (never writes): detects on the 1600-pixel proxy,
    /// chooses the subject, looks at its box on a 4096-pixel decode and
    /// works out the scorecard. `close` is handed the close look (at most
    /// 1024 pixels long) when there is a subject.
    ///
    /// The camera JPEG is decoded once, at the close look's size, and the
    /// proxy made from that: decoding was most of the time a photo took.
    pub fn look(
        finder: &Finder,
        clip: Option<&Clip>,
        jpeg: &Path,
        orientation: u16,
        close: &dyn Fn(&RgbImage),
    ) -> Result<Look> {
        let zoom = zoom_source(jpeg, orientation, ZOOM_EDGE)?;
        let image = proxy_of(&zoom);
        let frame = measure_frame(&image)
            .ok_or_else(|| anyhow!("{} is too small to measure", jpeg.display()))?;
        let detecting = Instant::now();
        let detections = finder.find(&image)?;
        let detect_time = detecting.elapsed();

        // Vehicles and people only, each with its place in `detections`.
        let (places, found): (Vec<usize>, Vec<Found>) = detections
            .iter()
            .enumerate()
            .filter_map(|(index, detection)| {
                Some((
                    index,
                    Found {
                        kind: kind(detection.label)?,
                        confidence: detection.confidence,
                        area: detection.area,
                    },
                ))
            })
            .unzip();
        // How sharp each vehicle is in every direction, to tell the car in
        // focus from one in the background.
        let crisp: Vec<Option<f64>> = found
            .iter()
            .map(|f| {
                (f.kind == Kind::Vehicle)
                    .then(|| crop(&image, f.area).and_then(|part| measure_frame(&part)))
                    .flatten()
                    .map(|frame| frame.crisp)
            })
            .collect();
        let (width, height) = image.dimensions();
        let subject = choose(&found, &crisp, width as f32, height as f32);
        let inside = subject
            .and_then(|at| crop(&image, found[at].area))
            .and_then(|part| measure_frame(&part));

        // The subject's box again, on the larger decode of the photo.
        let mut verdict = None;
        let mut embedding = None;
        let mut edge = None;
        let mut judged = clip.is_some();
        let zoomed = subject.and_then(|at| {
            let scale = zoom.width() as f32 / width as f32;
            let part = crop(&zoom, found[at].area.map(|v| v * scale))?;
            // CLIP looks at the full-size crop, in windows of its own. A
            // failure is not the end of the photo: it is kept without the
            // judge's reading, and `judged` says so, so it is judged again.
            match clip.map(|clip| clip.judge_and_embed(&part)) {
                Some(Ok(Some((judgement, looks)))) => {
                    verdict = Some(judgement);
                    embedding = Some(looks);
                }
                Some(Err(_)) => judged = false,
                Some(Ok(None)) | None => {}
            }
            // The edge measure is tuned at preview size.
            let preview = DerivedKind::Preview.long_edge() as f32;
            let shrink = (preview / zoom.width().max(zoom.height()) as f32).min(1.0);
            let long = (part.width().max(part.height()) as f32 * shrink).round() as u32;
            edge = focus::edge_whole(
                &fit_long_edge(DynamicImage::ImageRgb8(part.clone()), long.max(1)).to_rgb8(),
            );
            // No larger than ZOOM_LOOK: a small car is looked at more
            // closely than on the proxy, a car filling the frame is not
            // blown up past what its own size needs, so cars of every size
            // are judged at a like scale.
            let part = if part.width().max(part.height()) > ZOOM_LOOK {
                fit_long_edge(DynamicImage::ImageRgb8(part), ZOOM_LOOK).to_rgb8()
            } else {
                part
            };
            close(&part);
            measure_frame(&part)
        });

        let card = scorecard(&Inputs {
            width: width as f32,
            height: height as f32,
            frame: &frame,
            found: &found,
            subject,
            inside: inside.as_ref(),
            zoomed: zoomed.as_ref(),
            clip: verdict.map(|verdict| verdict.sharp),
            confident: finder.confident(),
            preset: &MOTORSPORT,
        });
        Ok(Look {
            width,
            height,
            frame,
            subject: subject.map(|at| places[at]),
            detections,
            inside,
            zoomed,
            clip: verdict,
            edge,
            embedding,
            judged,
            detect_time,
            card,
        })
    }

    /// What the app stores for a photo: its category, score, the subject's
    /// box and the parts of the score. Reads and decodes the source JPEG once.
    ///
    /// With a CLIP judge the car's sharpness is judged by it as well: it
    /// goes into the score's sharpness part and is kept in `Subject::sharp`.
    pub fn analyse(
        finder: &Finder,
        clip: Option<&Clip>,
        jpeg: &Path,
        orientation: u16,
    ) -> Result<Subject> {
        let look = look(finder, clip, jpeg, orientation, &|_| {})?;
        let area = look.subject.map(|at| look.detections[at].area);
        let mut subject = Subject::new(&look.card, area, look.width as f32, look.height as f32);
        // The captions the judge compares are about racing cars.
        subject.sharp = look
            .clip
            .filter(|_| look.card.category == Category::Car)
            .map(|verdict| verdict.sharp);
        subject.edge = look.edge;
        if let Some((clip, embedding)) = clip.zip(look.embedding.as_deref()) {
            subject.set_racing(clip.racing(embedding));
        }
        subject.look = look.embedding;
        subject.judged = look.judged;
        Ok(subject)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyze::scorecard::Part;

    #[test]
    fn the_model_is_the_named_one_then_owl_then_yolox_in_the_first_folder_that_has_one() {
        let dir = tempfile::tempdir().unwrap();
        let (data, repo) = (dir.path().join("data"), dir.path().join("repo"));
        let file = |path: PathBuf| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"onnx").unwrap();
            path
        };
        let roots = [data.clone(), repo.clone()];
        // No model anywhere: the app runs without the detector.
        assert_eq!(model_path(None, &roots), None);

        let yolo = file(repo.join("models").join("yolox_s.onnx"));
        assert_eq!(model_path(None, &roots), Some(yolo.clone()));
        let owl = file(repo.join("models").join("owlv2").join("model.onnx"));
        assert_eq!(model_path(None, &roots), Some(owl.clone()));
        // The folder asked first wins, whatever it holds.
        let near = file(data.join("models").join("yolox_s.onnx"));
        assert_eq!(model_path(None, &roots), Some(near));
        // A named model wins when it is there; a wrong name is ignored.
        assert_eq!(model_path(Some(&yolo), &roots), Some(yolo));
        assert_eq!(
            model_path(
                Some(&repo.join("nothing.onnx")),
                std::slice::from_ref(&repo)
            ),
            Some(owl.clone())
        );
        assert_eq!(model_name(&owl), "OWLv2");
        assert_eq!(
            model_name(&repo.join("models").join("yolox_s.onnx")),
            "YOLOX"
        );
    }

    fn found(kind: Kind, confidence: f32, area: [f32; 4]) -> Found {
        Found {
            kind,
            confidence,
            area,
        }
    }

    #[test]
    fn the_box_is_stored_as_shares_of_the_frame() {
        let card = Scorecard {
            category: Category::Car,
            score: 87.6,
            parts: vec![Scored {
                part: Part::Crisp,
                value: 0.9,
                points: 27.0,
                lost: 3.0,
            }],
            capped_by: None,
        };

        let subject = Subject::new(&card, Some([400.0, 250.0, 1200.0, 750.0]), 1600.0, 1000.0);

        assert_eq!(subject.category, Category::Car);
        assert_eq!(subject.score, 88);
        assert_eq!(subject.area, Some([0.25, 0.25, 0.5, 0.5]));
        assert_eq!(subject.parts, card.parts);
        // A box running past the frame is cut to it; no subject, no box.
        let past = Subject::new(&card, Some([-50.0, 750.0, 1700.0, 1100.0]), 1600.0, 1000.0);
        assert_eq!(past.area, Some([0.0, 0.75, 1.0, 0.25]));
        assert_eq!(Subject::new(&card, None, 1600.0, 1000.0).area, None);
    }

    #[test]
    fn a_car_that_is_not_a_racing_car_is_kept_as_a_scene() {
        let card = Scorecard {
            category: Category::Car,
            score: 80.0,
            parts: Vec::new(),
            capped_by: None,
        };
        let mut car = Subject::new(&card, None, 1600.0, 1000.0);
        car.set_racing(0.8);
        assert_eq!((car.category, car.racing), (Category::Car, Some(0.8)));
        car.set_racing(0.2);
        assert_eq!((car.category, car.racing), (Category::Scene, Some(0.2)));
        // People are not asked.
        let mut people = Subject::new(
            &Scorecard {
                category: Category::People,
                ..card
            },
            None,
            1600.0,
            1000.0,
        );
        people.set_racing(0.1);
        assert_eq!((people.category, people.racing), (Category::People, None));
    }

    #[test]
    fn a_stored_subject_reads_back_as_it_was() {
        let subject = Subject {
            category: Category::Crowd,
            score: 41,
            area: Some([0.1, 0.2, 0.3, 0.4]),
            parts: vec![Scored {
                part: Part::Sharpness,
                value: 0.5,
                points: 12.5,
                lost: 12.5,
            }],
            look: None,
            sharp: Some(0.5),
            edge: Some(3.5),
            racing: None,
            judged: false,
        };

        let text = serde_json::to_string(&subject).unwrap();

        assert!(text.contains(r#""category":"crowd""#), "{text}");
        assert!(text.contains(r#""box":[0.1,0.2,0.3,0.4]"#), "{text}");
        assert_eq!(serde_json::from_str::<Subject>(&text).unwrap(), subject);
    }

    #[test]
    fn the_sharp_car_in_front_wins_over_a_surer_car_in_the_background() {
        let racing = found(Kind::Vehicle, 0.38, [300.0, 400.0, 900.0, 700.0]);
        let road = found(Kind::Vehicle, 0.84, [1000.0, 100.0, 1400.0, 300.0]);

        // In focus against out of focus: the racing car.
        assert_eq!(
            choose(
                &[road, racing],
                &[Some(400.0), Some(3500.0)],
                1600.0,
                1067.0
            ),
            Some(1)
        );
        // Nothing known about focus: confidence times size decides.
        assert_eq!(
            choose(&[road, racing], &[None, None], 1600.0, 1067.0),
            Some(0)
        );
    }

    #[test]
    fn a_person_is_the_subject_only_without_a_vehicle_and_never_a_spectator_in_front() {
        let car = found(Kind::Vehicle, 0.3, [100.0, 100.0, 300.0, 200.0]);
        let marshal = found(Kind::Person, 0.9, [800.0, 300.0, 900.0, 600.0]);
        let head = found(Kind::Person, 0.95, [500.0, 700.0, 900.0, 1067.0]);

        assert_eq!(
            choose(&[marshal, car], &[None, None], 1600.0, 1067.0),
            Some(1)
        );
        assert_eq!(
            choose(&[head, marshal], &[None, None], 1600.0, 1067.0),
            Some(1)
        );
        assert_eq!(choose(&[head], &[None], 1600.0, 1067.0), None);
        assert_eq!(choose(&[], &[], 1600.0, 1067.0), None);
    }

    #[test]
    fn a_vehicle_box_over_two_fifths_of_the_frame_counts_only_when_alone() {
        let barrier = found(Kind::Vehicle, 0.9, [0.0, 0.0, 1600.0, 800.0]);
        let marshal = found(Kind::Person, 0.4, [800.0, 300.0, 900.0, 600.0]);

        assert_eq!(
            choose(&[barrier, marshal], &[None, None], 1600.0, 1067.0),
            Some(1)
        );
        assert_eq!(choose(&[barrier], &[None], 1600.0, 1067.0), Some(0));
    }
}

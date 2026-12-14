//! One weighted score per photo, out of 100, with the parts it is made of.
//!
//! The photo is first put in a category by what the subject detector found
//! (a car, people, a crowd, or no subject at all), because what makes a good
//! frame differs: a car should be sharp, big, whole and not hidden behind a
//! spectator's head; a stand full of people or an empty scene can only be
//! judged on the whole frame. Each part is a value from 0 to 1 with a weight
//! for the category, and the score is their weighted mean. Every part's
//! points (and the points it lost) are kept, so the score always says why,
//! and the weights can later be fitted to the photographer's own picks
//! (`learn`). Like every suggestion, the score only proposes.
//!
//! Experimental: `examples/subject_scan.rs` prints and pages it; the app does
//! not use it yet. The detector itself sits behind the `detector` feature, so
//! this module takes plain boxes.

use serde::{Deserialize, Serialize};

use super::policy::Preset;
use super::quality::Frame;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Vehicle,
    Person,
}

/// Something the detector found, in proxy pixels (left, top, right, bottom).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Found {
    pub kind: Kind,
    pub confidence: f32,
    pub area: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    /// A vehicle is the subject.
    Car,
    /// One or a few people are the subject.
    People,
    /// Many people and no vehicle that outweighs them: stands, paddock.
    Crowd,
    /// Nothing found: empty track, landscape, a screen.
    Scene,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Part {
    /// Sharpest tile inside the subject's box (the whole frame without one).
    Sharpness,
    /// Sharp in every direction, not smeared along a pan or by shake.
    Crisp,
    /// How much of the frame the subject fills.
    Size,
    /// The subject is not cut by the frame's edges.
    Whole,
    /// No spectator in front of the lens covers the subject.
    Clear,
    /// Neither shadows nor highlights clipped beyond the preset's limits.
    Exposure,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scored {
    pub part: Part,
    /// 0 (worst) to 1 (best).
    pub value: f64,
    /// Points out of 100 this part gives; `lost` is what it could have added.
    pub points: f64,
    pub lost: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scorecard {
    pub category: Category,
    /// 0 to 100: the sum of the parts' points, unless `capped_by`.
    pub score: f64,
    pub parts: Vec<Scored>,
    /// A critical part (sharpness, smear, a head in the way) so poor that
    /// good marks elsewhere must not make up for it: the score is held to
    /// `CAP_BASE + 100 × its value`.
    pub capped_by: Option<Part>,
}

impl Scorecard {
    /// The parts that cost the most, largest loss first, at most `count`
    /// and only those that lost at least 3 points: the reasons to show.
    pub fn reasons(&self, count: usize) -> Vec<&Scored> {
        let mut parts: Vec<&Scored> = self.parts.iter().filter(|p| p.lost >= 3.0).collect();
        parts.sort_by(|a, b| b.lost.total_cmp(&a.lost));
        parts.truncate(count);
        parts
    }
}

/// Everything a scorecard is worked out from.
pub struct Inputs<'a> {
    pub width: f32,
    pub height: f32,
    pub frame: &'a Frame,
    pub found: &'a [Found],
    /// Index into `found`.
    pub subject: Option<usize>,
    /// Measures inside the subject's box.
    pub inside: Option<&'a Frame>,
    /// Measures inside the subject's box on a larger decode of the photo
    /// (4096 pixels, 2.56 times the proxy, then at most 1024 long): the
    /// subject looked at closely. Used for the smear part when present.
    pub zoomed: Option<&'a Frame>,
    /// CLIP's chance that the close look is sharp rather than blurred
    /// (`clip::Verdict::sharp`), when the CLIP judge ran. Used for the
    /// smear part in place of the pixel measure, which a sharp fence in
    /// front of a blurred car fools.
    pub clip: Option<f32>,
    /// The detector's score from which a person counts towards a crowd:
    /// 0.5 for YOLOX; OWLv2 scores run lower.
    pub confident: f32,
    pub preset: &'a Preset,
}

/// Weights per category, in the order of `Part`. Starting values, set by
/// eye on 600 frames of the F1 library (2026-12-06): for a car, being sharp
/// in every direction (`Crisp`) and a clear view count most, since the
/// Laplacian peak alone is fooled by the streaks of a smeared pan.
fn weights(category: Category) -> [(Part, f64); 6] {
    use Part::*;
    let w = match category {
        Category::Car => [25.0, 30.0, 10.0, 5.0, 20.0, 10.0],
        Category::People => [35.0, 15.0, 10.0, 10.0, 15.0, 15.0],
        Category::Crowd | Category::Scene => [45.0, 25.0, 0.0, 0.0, 0.0, 30.0],
    };
    [
        (Sharpness, w[0]),
        (Crisp, w[1]),
        (Size, w[2]),
        (Whole, w[3]),
        (Clear, w[4]),
        (Exposure, w[5]),
    ]
}

/// At least this many confident people (not counting spectators in front of
/// the lens) make a crowd.
const CROWD: usize = 6;
/// People shorter than this share of the frame's height are marshals or
/// spectators far off in a wide shot of the track, not a crowd photo.
const CROWD_TALL: f32 = 0.1;

/// See `Scorecard::capped_by`.
const CAP_BASE: f64 = 30.0;
const CRITICAL: [Part; 3] = [Part::Sharpness, Part::Crisp, Part::Clear];
/// Under this value a critical part caps the score.
const CRITICAL_BELOW: f64 = 0.35;

/// `value` placed between `low` (0) and `high` (1) on a log scale.
fn log_ramp(value: f64, low: f64, high: f64) -> f64 {
    ((value.max(1e-6).ln() - low.ln()) / (high.ln() - low.ln())).clamp(0.0, 1.0)
}

fn ramp(value: f64, low: f64, high: f64) -> f64 {
    ((value - low) / (high - low)).clamp(0.0, 1.0)
}

fn box_area(area: [f32; 4]) -> f64 {
    f64::from((area[2] - area[0]).max(0.0) * (area[3] - area[1]).max(0.0))
}

/// People cut off by the bottom edge stand in front of the lens.
fn in_front(found: &Found, height: f32) -> bool {
    found.kind == Kind::Person && found.area[3] >= 0.97 * height
}

pub fn categorise(inputs: &Inputs) -> Category {
    let Some(subject) = inputs.subject.map(|i| &inputs.found[i]) else {
        return Category::Scene;
    };
    let people: Vec<&Found> = inputs
        .found
        .iter()
        .filter(|f| {
            f.kind == Kind::Person
                && f.confidence >= inputs.confident
                && !in_front(f, inputs.height)
                && f.area[3] - f.area[1] >= CROWD_TALL * inputs.height
        })
        .collect();
    let people_area: f64 = people.iter().map(|f| box_area(f.area)).sum();
    let crowd = people.len() >= CROWD
        && (subject.kind == Kind::Person || people_area > 3.0 * box_area(subject.area));
    match (crowd, subject.kind) {
        (true, _) => Category::Crowd,
        (false, Kind::Vehicle) => Category::Car,
        (false, Kind::Person) => Category::People,
    }
}

/// Share of `inner` that lies inside `outer`.
fn inside_share(inner: [f32; 4], outer: [f32; 4]) -> f64 {
    let width = (inner[2].min(outer[2]) - inner[0].max(outer[0])).max(0.0);
    let height = (inner[3].min(outer[3]) - inner[1].max(outer[1])).max(0.0);
    f64::from(width * height) / box_area(inner).max(1.0)
}

/// Share of the subject's box covered by people in front of the lens,
/// sampled on a 24 × 24 grid. A person almost wholly inside the subject's
/// box is its driver (OWLv2 finds them in the cockpit), not a spectator,
/// even when a close-up car reaches the bottom edge.
fn covered(inputs: &Inputs, subject: usize) -> f64 {
    let area = inputs.found[subject].area;
    let blockers: Vec<[f32; 4]> = inputs
        .found
        .iter()
        .enumerate()
        .filter(|(i, f)| {
            *i != subject && in_front(f, inputs.height) && inside_share(f.area, area) < 0.9
        })
        .map(|(_, f)| f.area)
        .collect();
    if blockers.is_empty() {
        return 0.0;
    }
    const STEPS: usize = 24;
    let mut hidden = 0;
    for row in 0..STEPS {
        for column in 0..STEPS {
            let x = area[0] + (area[2] - area[0]) * (column as f32 + 0.5) / STEPS as f32;
            let y = area[1] + (area[3] - area[1]) * (row as f32 + 0.5) / STEPS as f32;
            if blockers
                .iter()
                .any(|b| x >= b[0] && x <= b[2] && y >= b[1] && y <= b[3])
            {
                hidden += 1;
            }
        }
    }
    hidden as f64 / (STEPS * STEPS) as f64
}

/// How many of the frame's edges cut the subject. People may be cut at the
/// bottom (a half-length portrait) without counting.
fn edges_cut(inputs: &Inputs, found: &Found) -> usize {
    let margin = 0.01 * inputs.width.max(inputs.height);
    let [left, top, right, bottom] = found.area;
    let mut cut = [
        left <= margin,
        top <= margin,
        right >= inputs.width - margin,
        bottom >= inputs.height - margin,
    ];
    if found.kind == Kind::Person {
        cut[3] = false;
    }
    cut.iter().filter(|c| **c).count()
}

pub fn scorecard(inputs: &Inputs) -> Scorecard {
    let category = categorise(inputs);
    let preset = inputs.preset;
    let frame = inputs.frame;
    // The subject's own measures for a car or people; the frame otherwise.
    let subject = matches!(category, Category::Car | Category::People);
    let judged = if subject {
        inputs.inside.unwrap_or(frame)
    } else {
        frame
    };
    let zoomed = inputs.zoomed.filter(|_| subject);
    // The judge compares captions about racing cars: on a person its
    // reading says nothing, so people are scored by the pixel measures.
    let clip = inputs
        .clip
        .filter(|_| category == Category::Car)
        .map(f64::from);
    let value = |part: Part| -> f64 {
        match (part, zoomed) {
            // CLIP on the close look, against the eye on 1,800 cars of the
            // F1 library (2026-12-06): under 0.25 the car was smeared or out
            // of focus, fence or not, where the pixel measure had called many
            // of them sharp from the wire; 0.25 to 0.35 the borderline, from
            // smeared lettering to usable, mostly in hard sun; 0.4 to 0.6
            // usable, a little soft or behind heavy fence; above 0.6 sharp.
            // So the ramp puts the borderline between 45 and 65 points, to be
            // looked at. CLIP missed one car blurred far out of focus (0.51),
            // which the pixel measure holds at 170, so a pixel measure under
            // 600 still pulls the part down.
            (Part::Crisp, _) if clip.is_some() => {
                let pixels = zoomed.map_or(judged.crisp, |z| z.crisp);
                ramp(clip.unwrap_or_default(), 0.2, 0.5).min(log_ramp(pixels, 150.0, 600.0))
            }
            // Looked at closely, on 1,800 cars of the F1 library
            // (2026-12-06): under 500 in every direction the car was smeared
            // or out of focus, 1,500 to 3,000 mostly usable, above 3,000
            // sharp. Smooth liveries (a silver car, the safety car) and dark
            // cars in shade run lower, sharp ones down to 900; a car seen
            // through the fence runs higher, since the wire is sharp. So the
            // ramp starts low and a smooth sharp car stays above the cap.
            (Part::Crisp, Some(zoomed)) => log_ramp(zoomed.crisp, 300.0, 2000.0),
            // The Laplacian peak stays on the proxy: on the close look a
            // sharp close-up with large smooth panels fell to 40.
            // Under the preset's rejection line nothing is sharp; 400 is a
            // clearly sharp subject on the 1600-pixel proxy.
            (Part::Sharpness, _) => log_ramp(judged.peak, preset.reject_below, 400.0),
            // Inside the car's box, smeared cars held 600 to 1,100 and sharp
            // ones 1,400 to 9,600.
            (Part::Crisp, None) => log_ramp(judged.crisp, 600.0, 3000.0),
            // The square root of the share of the frame: a twentieth of the
            // frame's side is a dot, a fifth fills a telephoto frame well.
            (Part::Size, _) => inputs.subject.map_or(0.0, |i| {
                let share = box_area(inputs.found[i].area)
                    / f64::from(inputs.width * inputs.height).max(1.0);
                ramp(share.sqrt(), 0.03, 0.2)
            }),
            (Part::Whole, _) => {
                inputs
                    .subject
                    .map_or(1.0, |i| match edges_cut(inputs, &inputs.found[i]) {
                        0 => 1.0,
                        1 => 0.5,
                        _ => 0.2,
                    })
            }
            (Part::Clear, _) => inputs
                .subject
                .map_or(1.0, |i| 1.0 - ramp(covered(inputs, i), 0.0, 0.5)),
            (Part::Exposure, _) => {
                let worst = (frame.shadow_clip / preset.shadow_clip_above)
                    .max(frame.highlight_clip / preset.highlight_clip_above);
                1.0 - ramp(worst, 0.5, 1.0)
            }
        }
    };
    let weights = weights(category);
    let total: f64 = weights.iter().map(|(_, w)| w).sum();
    let parts: Vec<Scored> = weights
        .iter()
        .filter(|(_, weight)| *weight > 0.0)
        .map(|&(part, weight)| {
            let value = value(part);
            let share = 100.0 * weight / total;
            Scored {
                part,
                value,
                points: share * value,
                lost: share * (1.0 - value),
            }
        })
        .collect();
    let sum: f64 = parts.iter().map(|p| p.points).sum();
    let capped_by = parts
        .iter()
        .filter(|p| CRITICAL.contains(&p.part) && p.value < CRITICAL_BELOW)
        .min_by(|a, b| a.value.total_cmp(&b.value))
        .filter(|p| CAP_BASE + 100.0 * p.value < sum)
        .map(|p| p.part);
    let score = capped_by
        .and_then(|part| parts.iter().find(|p| p.part == part))
        .map_or(sum, |p| CAP_BASE + 100.0 * p.value);
    Scorecard {
        category,
        score,
        parts,
        capped_by,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyze::policy::MOTORSPORT;

    fn frame(peak: f64, crisp: f64) -> Frame {
        Frame {
            whole: peak / 4.0,
            peak,
            shadow_clip: 0.0,
            highlight_clip: 0.0,
            crisp,
            focus: None,
            focus_box: None,
            focus_edge: None,
        }
    }

    fn car(area: [f32; 4]) -> Found {
        Found {
            kind: Kind::Vehicle,
            confidence: 0.9,
            area,
        }
    }

    fn person(area: [f32; 4]) -> Found {
        Found {
            kind: Kind::Person,
            confidence: 0.9,
            area,
        }
    }

    fn card(found: &[Found], subject: Option<usize>, inside: Frame) -> Scorecard {
        judged(found, subject, inside, None)
    }

    fn judged(
        found: &[Found],
        subject: Option<usize>,
        inside: Frame,
        clip: Option<f32>,
    ) -> Scorecard {
        let whole = frame(500.0, 3000.0);
        scorecard(&Inputs {
            width: 1600.0,
            height: 1067.0,
            frame: &whole,
            found,
            subject,
            inside: Some(&inside),
            zoomed: None,
            clip,
            confident: 0.5,
            preset: &MOTORSPORT,
        })
    }

    #[test]
    fn the_judge_about_racing_cars_counts_for_a_car_and_not_for_people() {
        let portrait = [person([500.0, 200.0, 1000.0, 1000.0])];
        let without = judged(&portrait, Some(0), frame(800.0, 5000.0), None);
        let with = judged(&portrait, Some(0), frame(800.0, 5000.0), Some(0.05));
        assert_eq!(with.category, Category::People);
        assert_eq!(with, without);

        let found = [car([400.0, 400.0, 1200.0, 700.0])];
        let blurred = judged(&found, Some(0), frame(800.0, 5000.0), Some(0.05));
        let unjudged = judged(&found, Some(0), frame(800.0, 5000.0), None);
        assert!(blurred.score < unjudged.score, "{blurred:?}");
    }

    #[test]
    fn a_sharp_big_clear_car_scores_near_full() {
        let found = [car([400.0, 400.0, 1200.0, 700.0])];
        let card = card(&found, Some(0), frame(800.0, 5000.0));
        assert_eq!(card.category, Category::Car);
        assert!(card.score > 95.0, "{card:?}");
        assert!(card.reasons(2).is_empty());
    }

    #[test]
    fn a_soft_car_or_a_head_in_front_costs_points_and_says_so() {
        let found = [car([400.0, 400.0, 1200.0, 700.0])];
        let soft = card(&found, Some(0), frame(40.0, 5000.0));
        assert!(soft.score < 85.0);
        assert_eq!(soft.reasons(1)[0].part, Part::Sharpness);

        let blocked = [
            car([400.0, 400.0, 1200.0, 700.0]),
            person([300.0, 350.0, 1000.0, 1067.0]),
        ];
        let blocked = card(&blocked, Some(0), frame(800.0, 5000.0));
        assert_eq!(blocked.reasons(1)[0].part, Part::Clear);
        assert_eq!(blocked.capped_by, Some(Part::Clear));
        assert!(blocked.score <= 50.0, "{blocked:?}");

        // A close-up reaching the bottom edge, its driver found as a person.
        let close = [
            car([100.0, 300.0, 1500.0, 1067.0]),
            person([700.0, 400.0, 900.0, 1067.0]),
        ];
        let close = card(&close, Some(0), frame(800.0, 5000.0));
        assert_eq!(close.capped_by, None, "{close:?}");
    }

    #[test]
    fn a_smeared_car_is_capped_however_big_and_clear() {
        let found = [car([400.0, 400.0, 1200.0, 700.0])];
        let smeared = card(&found, Some(0), frame(300.0, 700.0));
        assert_eq!(smeared.capped_by, Some(Part::Crisp));
        assert!(smeared.score < 45.0, "{smeared:?}");
    }

    #[test]
    fn clip_judges_the_smear_and_the_pixels_catch_what_it_misses() {
        let found = [car([400.0, 400.0, 1200.0, 700.0])];
        let crisp = |card: &Scorecard| {
            card.parts
                .iter()
                .find(|p| p.part == Part::Crisp)
                .unwrap()
                .value
        };
        // Blurred behind a sharp fence: the wire makes the pixels look crisp.
        let fenced = judged(&found, Some(0), frame(300.0, 3000.0), Some(0.2));
        assert_eq!(fenced.capped_by, Some(Part::Crisp), "{fenced:?}");
        // A sharp silver car: few edges, but CLIP sees it sharp.
        let smooth = judged(&found, Some(0), frame(300.0, 900.0), Some(0.7));
        assert_eq!(crisp(&smooth), 1.0);
        assert_eq!(smooth.capped_by, None);
        // Far out of focus, which CLIP half believed.
        let defocused = judged(&found, Some(0), frame(300.0, 170.0), Some(0.51));
        assert_eq!(defocused.capped_by, Some(Part::Crisp), "{defocused:?}");
    }

    #[test]
    fn a_car_entering_the_frame_loses_a_little_for_being_cut() {
        let found = [car([0.0, 400.0, 600.0, 700.0])];
        let card = card(&found, Some(0), frame(800.0, 5000.0));
        let whole = card.parts.iter().find(|p| p.part == Part::Whole).unwrap();
        assert_eq!(whole.value, 0.5);
    }

    #[test]
    fn categories_follow_what_was_found() {
        let none = card(&[], None, frame(800.0, 5000.0));
        assert_eq!(none.category, Category::Scene);
        assert_eq!(none.parts.len(), 3);

        let crowd: Vec<Found> = (0..8)
            .map(|i| person([i as f32 * 150.0, 300.0, i as f32 * 150.0 + 140.0, 700.0]))
            .collect();
        assert_eq!(
            card(&crowd, Some(0), frame(800.0, 5000.0)).category,
            Category::Crowd
        );
        let far: Vec<Found> = (0..8)
            .map(|i| person([i as f32 * 150.0, 300.0, i as f32 * 150.0 + 40.0, 380.0]))
            .chain([car([600.0, 500.0, 700.0, 540.0])])
            .collect();
        assert_eq!(
            card(&far, Some(8), frame(800.0, 5000.0)).category,
            Category::Car
        );
        // A small road car among them does not make it a car photo, and
        // spectators in front of the lens do not make a car photo a crowd.
        let mut with_car = crowd.clone();
        with_car.push(car([1300.0, 100.0, 1500.0, 200.0]));
        assert_eq!(
            card(&with_car, Some(8), frame(800.0, 5000.0)).category,
            Category::Crowd
        );
        assert_eq!(
            card(&crowd[..2], Some(0), frame(800.0, 5000.0)).category,
            Category::People
        );
        let heads: Vec<Found> = (0..8)
            .map(|i| person([i as f32 * 200.0, 700.0, i as f32 * 200.0 + 190.0, 1067.0]))
            .chain([car([600.0, 300.0, 1000.0, 450.0])])
            .collect();
        assert_eq!(
            card(&heads, Some(8), frame(800.0, 5000.0)).category,
            Category::Car
        );
    }
}

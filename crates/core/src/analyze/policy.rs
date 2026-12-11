//! What the quick pass suggests for one photo. The idea comes from v1's
//! motorsport strategy (`reference/strategies/motorsport.strategy.json`):
//! keep by default, ask for a look when unsure, and protect panning.
//!
//! Without a subject detector the focus judgement rests on the sharpest part
//! of the frame: if nothing anywhere is sharp, the photo is out of focus or
//! shaken. Slow-shutter frames (possible panning) are never suggested for
//! rejection; one whose sharpest part is sharp in one direction only (the
//! car smeared along the pan) is asked about.

use serde::{Deserialize, Serialize};

use super::quality::Frame;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Keep,
    Review,
    Reject,
}

/// Why. Problems first, then notes that explain a milder verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    /// Nothing in the frame is sharp.
    Blurry,
    /// The sharpest part is only moderately sharp.
    Soft,
    /// Slow shutter, and nothing is sharp in every direction: the pan
    /// probably did not hold the subject.
    Smeared,
    Underexposed,
    Overexposed,
    /// Slow shutter: softness may be intended (panning), so not rejected.
    PanningProtected,
}

/// Thresholds for one kind of shoot. Sharpness is the Laplacian variance of
/// the sharpest tile on the 1600-pixel proxy (see `quality::PROXY_LONG_EDGE`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: &'static str,
    /// Below this the focus needs a look.
    pub review_below: f64,
    /// Below this nothing in the frame is sharp.
    pub reject_below: f64,
    pub shadow_clip_above: f64,
    pub highlight_clip_above: f64,
    /// Exposures longer than this (seconds) count as possible panning.
    pub panning_slower_than: f64,
    /// A possible pan whose `crisp` is below this needs a look.
    pub pan_crisp_below: f64,
}

/// Starting values, checked by eye on 480 frames of a Canon R5 Mark II F1
/// shoot (`examples/sharpness_scan.rs`, 2026-12-05): every frame under 20 was
/// out of focus everywhere; a sharp-haired spectator with a blurred car
/// scored 21, so the rejection line stays low and the band up to 60 only
/// asks for a look. To be re-tuned on shoots A and B.
pub const MOTORSPORT: Preset = Preset {
    id: "motorsport",
    review_below: 60.0,
    reject_below: 20.0,
    shadow_clip_above: 0.5,
    highlight_clip_above: 0.38,
    panning_slower_than: 1.0 / 250.0,
    // On 461 frames slower than 1/250 from the 800 GB F1 library
    // (`examples/profile_scan.rs`, 2026-12-06): 14 fell under 400, and 12 of
    // them were smeared pans, empty track, a fence or a head in the way;
    // good pans held 2,000 to 10,000. Between 400 and 1,000 good and bad
    // mix (dark cars score low), so the line stays at 400 and only asks.
    pan_crisp_below: 400.0,
};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Judgement {
    pub verdict: Verdict,
    pub reasons: Vec<Reason>,
}

pub fn judge(frame: &Frame, exposure_time: Option<f64>, preset: &Preset) -> Judgement {
    let mut verdict = Verdict::Keep;
    let mut reasons = Vec::new();
    let raise = |verdict: &mut Verdict, to: Verdict| *verdict = (*verdict).max(to);
    let panning = exposure_time.is_some_and(|seconds| seconds > preset.panning_slower_than + 1e-9);

    if frame.peak < preset.reject_below {
        reasons.push(Reason::Blurry);
        raise(
            &mut verdict,
            if panning {
                Verdict::Review
            } else {
                Verdict::Reject
            },
        );
    } else if frame.peak < preset.review_below && !panning {
        reasons.push(Reason::Soft);
        raise(&mut verdict, Verdict::Review);
    }
    if panning && frame.crisp < preset.pan_crisp_below && !reasons.contains(&Reason::Blurry) {
        reasons.push(Reason::Smeared);
        raise(&mut verdict, Verdict::Review);
    }
    if panning && frame.peak < preset.review_below {
        reasons.push(Reason::PanningProtected);
    }
    if frame.shadow_clip > preset.shadow_clip_above {
        reasons.push(Reason::Underexposed);
        raise(&mut verdict, Verdict::Review);
    }
    if frame.highlight_clip > preset.highlight_clip_above {
        reasons.push(Reason::Overexposed);
        raise(&mut verdict, Verdict::Review);
    }
    Judgement { verdict, reasons }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(peak: f64) -> Frame {
        Frame {
            whole: peak / 3.0,
            peak,
            shadow_clip: 0.01,
            highlight_clip: 0.01,
            crisp: 5000.0,
            focus: None,
            focus_box: None,
            focus_edge: None,
        }
    }

    fn judged(frame: Frame, shutter: f64) -> (Verdict, Vec<Reason>) {
        let judgement = judge(&frame, Some(shutter), &MOTORSPORT);
        (judgement.verdict, judgement.reasons)
    }

    const FAST: f64 = 1.0 / 2000.0;

    #[test]
    fn a_sharp_frame_is_kept() {
        assert_eq!(judged(frame(300.0), FAST), (Verdict::Keep, vec![]));
    }

    #[test]
    fn a_frame_with_nothing_sharp_is_suggested_for_rejection() {
        assert_eq!(
            judged(frame(5.0), FAST),
            (Verdict::Reject, vec![Reason::Blurry])
        );
        assert_eq!(
            judged(frame(40.0), FAST),
            (Verdict::Review, vec![Reason::Soft])
        );
    }

    #[test]
    fn a_slow_shutter_frame_is_never_suggested_for_rejection() {
        assert_eq!(
            judged(frame(5.0), 1.0 / 60.0),
            (
                Verdict::Review,
                vec![Reason::Blurry, Reason::PanningProtected]
            )
        );
        // A moderately soft pan is kept: the softness is the point.
        assert_eq!(
            judged(frame(40.0), 1.0 / 125.0),
            (Verdict::Keep, vec![Reason::PanningProtected])
        );
        // Exactly 1/250 s is not slow.
        assert_eq!(judged(frame(5.0), 1.0 / 250.0).0, Verdict::Reject);
        // No shutter speed recorded: no protection.
        assert_eq!(
            judge(&frame(5.0), None, &MOTORSPORT).verdict,
            Verdict::Reject
        );
    }

    #[test]
    fn clipped_exposure_asks_for_a_look_but_never_rejects_on_its_own() {
        let mut dark = frame(300.0);
        dark.shadow_clip = 0.7;
        dark.highlight_clip = 0.4;
        assert_eq!(
            judged(dark, FAST),
            (
                Verdict::Review,
                vec![Reason::Underexposed, Reason::Overexposed]
            )
        );
    }

    #[test]
    fn a_pan_that_smeared_the_car_is_asked_about_never_rejected() {
        let smeared = Frame {
            crisp: 150.0,
            focus: None,
            focus_box: None,
            focus_edge: None,
            ..frame(300.0)
        };
        assert_eq!(
            judged(smeared, 1.0 / 80.0),
            (Verdict::Review, vec![Reason::Smeared])
        );
        // A good pan: sharp every way at the car.
        assert_eq!(judged(frame(300.0), 1.0 / 80.0), (Verdict::Keep, vec![]));
        // At a fast shutter streaks are not a pan's: `crisp` is not used.
        assert_eq!(judged(smeared, FAST), (Verdict::Keep, vec![]));
        // Nothing sharp at all already says it.
        let blurred = Frame {
            crisp: 10.0,
            focus: None,
            focus_box: None,
            focus_edge: None,
            ..frame(5.0)
        };
        assert_eq!(
            judged(blurred, 1.0 / 80.0),
            (
                Verdict::Review,
                vec![Reason::Blurry, Reason::PanningProtected]
            )
        );
    }
}

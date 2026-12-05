//! Exposure judged two ways: against the photo's own histogram (no bright
//! tones at all, most highlights blown) and against the rest of the shoot
//! (a frame much darker or brighter than its neighbours usually means the
//! light or the settings changed). The shooting style moves both: a low-key
//! shoot is meant to be dark, a high-key one bright.

use serde::{Deserialize, Serialize};

use super::profile::{Profile, Tone};

/// How the photographer meant the shoot to look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    /// Ordinary daylight or evenly lit scenes.
    #[default]
    Standard,
    /// Dark on purpose: stage, night, a lit subject on black.
    LowKey,
    /// Bright on purpose: snow, white backdrops, airy portraits.
    HighKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ExposureNote {
    /// Nothing in the frame is bright: the brightest 1 % stays below `p99`.
    NoHighlights { p99: f64 },
    /// Much of the frame is blown to white.
    BlownHighlights { share: f64 },
    /// Darker (negative) or brighter than the shoot's typical frame, in stops.
    OffShoot { stops: f64 },
}

/// The limits for one style.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Limits {
    /// Below this the brightest tones count as missing.
    p99_below: f64,
    /// Above this share of blown pixels, highlights count as lost.
    blown_above: f64,
    /// Stops darker than the shoot that still pass.
    darker: f64,
    /// Stops brighter than the shoot that still pass.
    brighter: f64,
}

impl Style {
    fn limits(self) -> Limits {
        match self {
            Style::Standard => Limits {
                p99_below: 0.6,
                blown_above: 0.15,
                darker: 1.0,
                brighter: 1.0,
            },
            Style::LowKey => Limits {
                p99_below: 0.35,
                blown_above: 0.15,
                darker: 2.5,
                brighter: 1.0,
            },
            Style::HighKey => Limits {
                p99_below: 0.75,
                blown_above: 0.4,
                darker: 1.0,
                brighter: 2.5,
            },
        }
    }
}

/// The typical brightness of a shoot: the median of its frames' keys.
/// `None` for fewer than five frames, too few to call anything typical.
pub fn shoot_key(profiles: &[&Profile]) -> Option<f64> {
    if profiles.len() < 5 {
        return None;
    }
    let mut keys: Vec<f64> = profiles.iter().map(|profile| profile.key).collect();
    keys.sort_by(f64::total_cmp);
    Some(keys[keys.len() / 2])
}

/// What to say about a frame's exposure; empty when nothing stands out.
pub fn judge_exposure(
    profile: &Profile,
    shoot_key: Option<f64>,
    style: Style,
) -> Vec<ExposureNote> {
    let limits = style.limits();
    let mut notes = Vec::new();
    // A flat frame (fog, flare, one surface) has no range to judge.
    if profile.tone != Tone::Flat && profile.p99 < limits.p99_below {
        notes.push(ExposureNote::NoHighlights { p99: profile.p99 });
    }
    if profile.highlight_clip > limits.blown_above {
        notes.push(ExposureNote::BlownHighlights {
            share: profile.highlight_clip,
        });
    }
    if let Some(typical) = shoot_key.filter(|key| *key > 0.0) {
        let stops = (profile.key / typical).log2();
        if stops < -limits.darker || stops > limits.brighter {
            notes.push(ExposureNote::OffShoot { stops });
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(key: f64, p99: f64, highlight_clip: f64, tone: Tone) -> Profile {
        Profile {
            p01: 0.02,
            p05: 0.05,
            p50: key,
            p95: p99 * 0.9,
            p99,
            mean: key,
            key,
            shadow_clip: 0.0,
            highlight_clip,
            tone,
            contrast: 0.2,
            noise: 0.3,
            colorfulness: 30.0,
            saturation: 0.3,
            cast: 0.05,
            cast_hue: 0.0,
            streak: 0.5,
            streak_angle: 0.0,
            peak_streak: 0.5,
            crisp: 100.0,
            peak_x: 0.5,
            peak_y: 0.5,
            sharp_area: 0.2,
            tilt: None,
            hash: 0,
        }
    }

    #[test]
    fn the_shoot_key_is_the_median_and_needs_a_few_frames() {
        let frames: Vec<Profile> = [0.2, 0.4, 0.35, 0.9, 0.38]
            .iter()
            .map(|&key| frame(key, 0.9, 0.0, Tone::Normal))
            .collect();
        let refs: Vec<&Profile> = frames.iter().collect();
        assert_eq!(shoot_key(&refs), Some(0.38));
        assert_eq!(shoot_key(&refs[..4]), None);
    }

    #[test]
    fn a_dark_frame_without_highlights_is_noted_unless_the_shoot_is_low_key() {
        let dark = frame(0.08, 0.45, 0.0, Tone::Underexposed);
        assert_eq!(
            judge_exposure(&dark, Some(0.4), Style::Standard),
            vec![
                ExposureNote::NoHighlights { p99: 0.45 },
                ExposureNote::OffShoot {
                    stops: (0.08f64 / 0.4).log2()
                }
            ]
        );
        // Low key: 2.3 stops under is within its 2.5, and some brights remain.
        assert_eq!(judge_exposure(&dark, Some(0.4), Style::LowKey), vec![]);
    }

    #[test]
    fn blown_highlights_are_tolerated_further_in_a_high_key_shoot() {
        // 1.2 stops over the shoot, a quarter blown.
        let bright = frame(0.9, 1.0, 0.25, Tone::Overexposed);
        let standard = judge_exposure(&bright, Some(0.4), Style::Standard);
        assert_eq!(standard.len(), 2);
        assert!(matches!(standard[0], ExposureNote::BlownHighlights { .. }));
        assert_eq!(judge_exposure(&bright, Some(0.4), Style::HighKey), vec![]);
    }

    #[test]
    fn a_frame_like_its_shoot_passes_and_a_flat_one_is_not_judged_on_range() {
        assert_eq!(
            judge_exposure(
                &frame(0.42, 0.95, 0.01, Tone::Normal),
                Some(0.4),
                Style::Standard
            ),
            vec![]
        );
        assert_eq!(
            judge_exposure(&frame(0.4, 0.5, 0.0, Tone::Flat), None, Style::Standard),
            vec![]
        );
    }
}

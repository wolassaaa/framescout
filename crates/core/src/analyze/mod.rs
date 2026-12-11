//! On-device analysis. The quick pass measures sharpness and exposure on
//! every photo while its preview is made, and turns them into a suggestion
//! with its reasons. It works on images in the app's cache, never on the
//! photo file itself, and only ever proposes: decisions stay with the
//! person culling.
//!
//! The subject detector (`detect`, YOLOX through ONNX Runtime) is built only
//! with the `detector` feature; the quick pass does not need it.

#[cfg(feature = "detector")]
pub mod clip;
pub mod collect;
#[cfg(feature = "detector")]
pub mod detect;
pub mod exposure;
pub mod focus;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod learn;
#[cfg(feature = "detector")]
pub mod owl;
pub mod policy;
pub mod profile;
pub mod quality;
pub mod scorecard;
pub mod subject;

use std::path::Path;

use anyhow::{Context, Result};
use image::{DynamicImage, RgbImage};
use serde::Serialize;

use crate::afpoints::Area;
pub use policy::{judge, Judgement, Preset, Reason, Verdict, MOTORSPORT};
pub use quality::{Frame, PROXY_LONG_EDGE};
pub use subject::{Subject, SUBJECT_VERSION};

/// Bumped whenever the measures change, so stored ones are taken again.
/// Thresholds can change freely: verdicts are worked out when photos load.
/// 2: `crisp` added, and the proxy made with the SIMD resize.
/// 3: `focus`, the sharpness at the camera's AF points.
/// 4: `focus_box`, where those points are.
/// 5: `focus_edge`, whether it is sharp there at preview size.
pub const MEASURE_VERSION: u32 = 5;

/// One photo's quick-pass result, as the interface shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    /// Sharpness of the sharpest part of the frame.
    pub sharpness: f64,
    /// Sharpness of the frame as a whole.
    pub whole: f64,
    /// Sharpness where the camera focused; `None` when the photo names no AF point.
    pub focus: Option<f64>,
    /// The box around the AF points in focus, as upright shares of the frame.
    pub focus_box: Option<[f32; 4]>,
    /// Sharp or blurred where the camera focused, whatever the texture: see `focus::edge`.
    pub focus_edge: Option<f64>,
    pub verdict: Verdict,
    pub reasons: Vec<Reason>,
}

impl Score {
    pub fn new(frame: &Frame, exposure_time: Option<f64>, preset: &Preset) -> Self {
        let judgement = judge(frame, exposure_time, preset);
        Self {
            sharpness: frame.peak,
            whole: frame.whole,
            focus: frame.focus,
            focus_box: frame.focus_box,
            focus_edge: frame.focus_edge,
            verdict: judgement.verdict,
            reasons: judgement.reasons,
        }
    }
}

/// Brings an oriented image to proxy size (never up) and measures it.
pub fn measure(image: DynamicImage) -> Option<Frame> {
    measure_at(image, &[])
}

/// Like [`measure`], and measures the sharpness at `focused`, the AF points
/// in focus as upright shares of the image.
/// `image` is the preview, so `focus_edge` is measured on it first.
pub fn measure_at(image: DynamicImage, focused: &[Area]) -> Option<Frame> {
    let edge = edge_at(&image, focused);
    let mut frame = measure_proxy(&proxy(image).to_rgb8(), focused)?;
    frame.focus_edge = frame.focus.and(edge);
    Some(frame)
}

/// `focus::edge` on a preview-sized image; `None` without AF points.
pub fn edge_at(image: &DynamicImage, focused: &[Area]) -> Option<f64> {
    if focused.is_empty() {
        return None;
    }
    match image {
        DynamicImage::ImageRgb8(rgb) => focus::edge(rgb, focused),
        other => focus::edge(&other.to_rgb8(), focused),
    }
}

/// Measures an image already at proxy size.
pub fn measure_proxy(image: &RgbImage, focused: &[Area]) -> Option<Frame> {
    let mut frame = quality::measure_frame(image)?;
    frame.focus = focus::measure(image, focused);
    frame.focus_box = frame.focus.and(focus::bounds(focused));
    Some(frame)
}

/// Measures the review preview at `preview` (an oriented JPEG in the cache).
pub fn measure_preview(preview: &Path) -> Result<Frame> {
    measure_preview_at(preview, &[])
}

/// Like [`measure_preview`], with the AF points in focus (see [`measure_at`]).
pub fn measure_preview_at(preview: &Path, focused: &[Area]) -> Result<Frame> {
    let image = image::open(preview).with_context(|| format!("open {}", preview.display()))?;
    measure_at(image, focused).context("preview too small to measure")
}

/// Fits an image into the proxy size the thresholds are tuned on, with the
/// same resize the preview chain uses.
pub fn proxy(image: DynamicImage) -> DynamicImage {
    crate::derive::fit_long_edge(image, PROXY_LONG_EDGE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbImage;

    #[test]
    fn previews_are_brought_to_proxy_size_before_measuring() {
        let shrunk = proxy(DynamicImage::ImageRgb8(RgbImage::new(2560, 1707)));
        assert_eq!((shrunk.width(), shrunk.height()), (1600, 1067));
        let small = proxy(DynamicImage::ImageRgb8(RgbImage::new(800, 600)));
        assert_eq!((small.width(), small.height()), (800, 600));
    }

    #[test]
    fn a_score_carries_the_suggestion_and_its_reasons() {
        let frame = Frame {
            whole: 2.0,
            peak: 4.0,
            shadow_clip: 0.0,
            highlight_clip: 0.0,
            crisp: 0.0,
            focus: None,
            focus_box: None,
            focus_edge: None,
        };
        let score = Score::new(&frame, Some(0.001), &MOTORSPORT);
        assert_eq!(score.verdict, Verdict::Reject);
        assert_eq!(score.reasons, vec![Reason::Blurry]);
        assert_eq!(score.sharpness, 4.0);
    }
}

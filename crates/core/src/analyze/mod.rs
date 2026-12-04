//! On-device analysis. The quick pass measures sharpness and exposure on
//! every photo while its preview is made, and turns them into a suggestion
//! with its reasons. It works on images in the app's cache, never on the
//! photo file itself, and only ever proposes: decisions stay with the
//! person culling.
//!
//! The subject detector (`detect`, YOLOX through ONNX Runtime) is built only
//! with the `detector` feature; the quick pass does not need it.

#[cfg(feature = "detector")]
pub mod detect;
pub mod policy;
pub mod quality;

use std::path::Path;

use anyhow::{Context, Result};
use image::imageops::FilterType;
use image::DynamicImage;
use serde::Serialize;

pub use policy::{judge, Judgement, Preset, Reason, Verdict, MOTORSPORT};
pub use quality::{Frame, PROXY_LONG_EDGE};

/// Bumped whenever the measures change, so stored ones are taken again.
/// Thresholds can change freely: verdicts are worked out when photos load.
pub const MEASURE_VERSION: u32 = 1;

/// One photo's quick-pass result, as the interface shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    /// Sharpness of the sharpest part of the frame.
    pub sharpness: f64,
    /// Sharpness of the frame as a whole.
    pub whole: f64,
    pub verdict: Verdict,
    pub reasons: Vec<Reason>,
}

impl Score {
    pub fn new(frame: &Frame, exposure_time: Option<f64>, preset: &Preset) -> Self {
        let judgement = judge(frame, exposure_time, preset);
        Self {
            sharpness: frame.peak,
            whole: frame.whole,
            verdict: judgement.verdict,
            reasons: judgement.reasons,
        }
    }
}

/// Brings an oriented image to proxy size (never up) and measures it.
pub fn measure(image: DynamicImage) -> Option<Frame> {
    quality::measure_frame(&proxy(image).to_rgb8())
}

/// Measures the review preview at `preview` (an oriented JPEG in the cache).
pub fn measure_preview(preview: &Path) -> Result<Frame> {
    let image = image::open(preview).with_context(|| format!("open {}", preview.display()))?;
    measure(image).context("preview too small to measure")
}

/// Fits an image into the proxy size the thresholds are tuned on, with the
/// same filter the preview chain uses.
pub fn proxy(image: DynamicImage) -> DynamicImage {
    if image.width().max(image.height()) <= PROXY_LONG_EDGE {
        return image;
    }
    image.resize(PROXY_LONG_EDGE, PROXY_LONG_EDGE, FilterType::Triangle)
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
        };
        let score = Score::new(&frame, Some(0.001), &MOTORSPORT);
        assert_eq!(score.verdict, Verdict::Reject);
        assert_eq!(score.reasons, vec![Reason::Blurry]);
        assert_eq!(score.sharpness, 4.0);
    }
}

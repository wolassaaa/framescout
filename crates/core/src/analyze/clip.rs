//! A learned judgement of whether the subject is sharp, from CLIP: the
//! close look at the subject is compared with pairs of opposite captions
//! ("a sharp photo of a racing car" against "a blurry photo of a racing
//! car"), as CLIP-IQA (Wang et al., 2023) judges image quality without
//! training. Unlike the pixel measures it is not fooled by a sharp fence in
//! front of a blurred car (one pair of captions asks just that), nor by a
//! smooth livery with few edges.
//!
//! The model is OpenAI's CLIP ViT-B/16 (MIT-licensed code and weights) in
//! Xenova's ONNX export, as two files: `vision_model.onnx` and
//! `text_model.onnx`. The captions are fixed, so their CLIP token ids are
//! written out here; the text model runs once, when the judge is loaded.
//!
//! CLIP sees 224 × 224 pixels, too few for a whole car to show its blur, so
//! the close look is cut into square windows across the car (about 448
//! pixels of a 4096-pixel decode each, halved), and the sharpest window
//! counts: a car in focus is sharp somewhere, even if its wheels are not.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{anyhow, Context, Result};
use image::imageops::FilterType;
use image::RgbImage;
use ort::session::Session;
use ort::value::Tensor;

use super::detect::{environment, open_session};

const SIDE: u32 = 224;
const MEAN: [f32; 3] = [0.481_454_7, 0.457_827_5, 0.408_210_7];
const STD: [f32; 3] = [0.268_629_5, 0.261_302_6, 0.275_777_1];
/// CLIP's learned temperature: cosine similarities are multiplied by 100.
const SCALE: f32 = 100.0;
/// Longest caption, in tokens, start and end included.
const TOKENS: usize = 12;
/// Window side on the close look before it is shrunk to `SIDE`.
const WINDOW: u32 = 448;
const MAX_WINDOWS: usize = 6;

/// Pairs of (good, bad) captions as CLIP token ids.
///
/// The last pair is for the car behind a fence the camera focused on: the
/// car is only slightly soft, and the first three read it as they read a
/// sharp car. On frames of two shoots labelled by eye (2026-12-12; 70 sharp
/// and 73 blurred, a random sharp one ranked above a random blurred one)
/// the four pairs are right 0.93 of the time where the three are 0.89, and
/// of eleven fence-focused cars none reads surely sharp where two did.
const PAIRS: [(&[i64], &[i64]); 4] = [
    (
        // "a sharp photo of a racing car"
        &[49406, 320, 8157, 1125, 539, 320, 3699, 1615, 49407],
        // "a blurry photo of a racing car"
        &[49406, 320, 21977, 1125, 539, 320, 3699, 1615, 49407],
    ),
    (
        // "a photo of a racing car in focus"
        &[49406, 320, 1125, 539, 320, 3699, 1615, 530, 4353, 49407],
        // "a photo of a racing car out of focus"
        &[
            49406, 320, 1125, 539, 320, 3699, 1615, 620, 539, 4353, 49407,
        ],
    ),
    (
        // "a clear photo of a racing car"
        &[49406, 320, 3143, 1125, 539, 320, 3699, 1615, 49407],
        // "a photo of a racing car with motion blur"
        &[
            49406, 320, 1125, 539, 320, 3699, 1615, 593, 7860, 27976, 49407,
        ],
    ),
    (
        // "a racing car in focus"
        &[49406, 320, 3699, 1615, 530, 4353, 49407],
        // "a blurry racing car behind a wire fence in focus"
        &[
            49406, 320, 21977, 3699, 1615, 2403, 320, 7794, 12679, 530, 4353, 49407,
        ],
    ),
];

/// Captions for a racing car, then for what a detector takes for a car at
/// a circuit: a screen, the fence and the kerbs behind it, a parade truck,
/// the people along the track. Read against the whole look
/// (`Clip::racing`). On two shoots (2026-12-12; 5,620 and 6,325 detected
/// cars) 165 and 189 read under 0.5; of the 24 lowest in each, 45 of 48
/// were not racing cars and 3 were racing cars behind a fence.
const RACING: [&[i64]; 3] = [
    // "a photo of a racing car"
    &[49406, 320, 1125, 539, 320, 3699, 1615, 49407],
    // "a photo of a car on a race track"
    &[
        49406, 320, 1125, 539, 320, 1615, 525, 320, 2471, 2700, 49407,
    ],
    // "a photo of a formula one car"
    &[49406, 320, 1125, 539, 320, 10776, 637, 1615, 49407],
];
const OTHERS: [&[i64]; 8] = [
    // "a photo of a fence"
    &[49406, 320, 1125, 539, 320, 12679, 49407],
    // "a photo of an empty race track"
    &[49406, 320, 1125, 539, 550, 7893, 2471, 2700, 49407],
    // "a photo of a sign"
    &[49406, 320, 1125, 539, 320, 2292, 49407],
    // "a photo of a truck"
    &[49406, 320, 1125, 539, 320, 4629, 49407],
    // "a photo of people"
    &[49406, 320, 1125, 539, 1047, 49407],
    // "a photo of a wall"
    &[49406, 320, 1125, 539, 320, 2569, 49407],
    // "a photo of a screen"
    &[49406, 320, 1125, 539, 320, 3750, 49407],
    // "a blurry photo of nothing"
    &[49406, 320, 21977, 1125, 539, 2586, 49407],
];

/// What CLIP made of a close look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Verdict {
    /// Chance the sharpest window is sharp rather than blurred, 0 to 1,
    /// averaged over the caption pairs.
    pub sharp: f32,
    /// The same, averaged over all windows: how much of the car is sharp.
    pub mean: f32,
    pub windows: usize,
}

/// CLIP's unit-length embeddings of a close look.
#[derive(Debug, Clone)]
pub struct Looks {
    /// Of each window across the look.
    pub windows: Vec<Vec<f32>>,
    /// Of the whole look, shrunk to fit one window.
    pub whole: Vec<f32>,
}

pub struct Clip {
    vision: Mutex<Session>,
    /// Unit-length text embeddings, good then bad, per pair.
    captions: Vec<(Vec<f32>, Vec<f32>)>,
    /// Unit-length text embeddings of `RACING`, then of `OTHERS`.
    kinds: Vec<Vec<f32>>,
    pub device: &'static str,
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The share of CLIP's belief that falls on the first `racing` of `kinds`
/// for a unit-length look.
fn racing_share(kinds: &[Vec<f32>], racing: usize, look: &[f32]) -> f32 {
    let logits: Vec<f32> = kinds.iter().map(|kind| SCALE * dot(look, kind)).collect();
    let top = logits.iter().copied().fold(f32::MIN, f32::max);
    let weights: Vec<f32> = logits.iter().map(|logit| (logit - top).exp()).collect();
    let all: f32 = weights.iter().sum();
    if all > 0.0 {
        weights.iter().take(racing).sum::<f32>() / all
    } else {
        0.0
    }
}

fn unit(mut v: Vec<f32>) -> Vec<f32> {
    let length = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.iter_mut().for_each(|x| *x /= length);
    v
}

impl Clip {
    /// Loads `vision_model.onnx` and `text_model.onnx` from `folder` and
    /// embeds the captions.
    pub fn load(folder: &Path) -> Result<Self> {
        let environment = environment()?;
        let (mut text, _) = open_session(&environment, &folder.join("text_model.onnx"))?;
        let (vision, device) = open_session(&environment, &folder.join("vision_model.onnx"))?;

        // Padded with the end token, as CLIP's tokenizer does; the text
        // model reads the first end token.
        let captions: Vec<&[i64]> = PAIRS
            .iter()
            .flat_map(|(a, b)| [*a, *b])
            .chain(RACING)
            .chain(OTHERS)
            .collect();
        let mut ids = vec![49407i64; captions.len() * TOKENS];
        let mut mask = vec![0i64; captions.len() * TOKENS];
        for (row, caption) in captions.iter().enumerate() {
            for (position, token) in caption.iter().enumerate() {
                ids[row * TOKENS + position] = *token;
                mask[row * TOKENS + position] = 1;
            }
        }
        let wants_mask = text.inputs().iter().any(|i| i.name() == "attention_mask");
        let ids = Tensor::from_array(([captions.len(), TOKENS], ids))?;
        let outputs = if wants_mask {
            let mask = Tensor::from_array(([captions.len(), TOKENS], mask))?;
            text.run(ort::inputs!["input_ids" => ids, "attention_mask" => mask])?
        } else {
            text.run(ort::inputs!["input_ids" => ids])?
        };
        let (shape, values) = outputs["text_embeds"].try_extract_tensor::<f32>()?;
        let width = *shape.last().context("text embeddings have no shape")? as usize;
        if values.len() != captions.len() * width {
            return Err(anyhow!("unexpected CLIP text output shape {shape:?}"));
        }
        let embeds: Vec<Vec<f32>> = values.chunks(width).map(|c| unit(c.to_vec())).collect();
        let (pairs, kinds) = embeds.split_at(PAIRS.len() * 2);
        let captions = pairs
            .chunks(2)
            .map(|pair| (pair[0].clone(), pair[1].clone()))
            .collect();
        Ok(Self {
            vision: Mutex::new(vision),
            captions,
            kinds: kinds.to_vec(),
            device,
        })
    }

    /// The chance that a look (`Looks::whole`, what `judge_and_embed`
    /// returns with its verdict) is a racing car and not one of the things
    /// a detector takes for a car at a circuit, 0 to 1.
    pub fn racing(&self, look: &[f32]) -> f32 {
        racing_share(&self.kinds, RACING.len(), look)
    }

    /// Judges a close look at the subject (pixels of a large decode, before
    /// any shrinking). `None` when it is under 32 pixels on a side.
    pub fn judge(&self, close: &RgbImage) -> Result<Option<Verdict>> {
        Ok(self.judge_and_embed(close)?.map(|(verdict, _)| verdict))
    }

    /// `judge`, and with it what the subject looks like as a whole: CLIP's
    /// unit-length embedding of the close look shrunk to fit one window
    /// (padded to a square), for grouping photos of the same car. It rides
    /// along in the judge's batch, so it costs one more window.
    pub fn judge_and_embed(&self, close: &RgbImage) -> Result<Option<(Verdict, Vec<f32>)>> {
        let Some(Looks {
            windows: images,
            whole: embedding,
        }) = self.embed(close)?
        else {
            return Ok(None);
        };
        let count = images.len();

        let per_window: Vec<f32> = images
            .iter()
            .map(|image| {
                let sum: f32 = self
                    .captions
                    .iter()
                    .map(|(good, bad)| {
                        let (g, b) = (SCALE * dot(image, good), SCALE * dot(image, bad));
                        1.0 / (1.0 + (b - g).exp())
                    })
                    .sum();
                sum / self.captions.len() as f32
            })
            .collect();
        Ok(Some((
            Verdict {
                sharp: per_window.iter().copied().fold(0.0, f32::max),
                mean: per_window.iter().sum::<f32>() / count as f32,
                windows: count,
            },
            embedding,
        )))
    }

    /// CLIP's unit-length embeddings of a close look: of each window across
    /// it, and of the whole look shrunk to fit one window. `None` when the
    /// look is under 32 pixels on a side.
    pub fn embed(&self, close: &RgbImage) -> Result<Option<Looks>> {
        self.embed_with(close, WINDOW, MAX_WINDOWS)
    }

    /// [`Clip::embed`] with windows of another size and number, for trying
    /// them out.
    pub fn embed_with(&self, close: &RgbImage, window: u32, most: usize) -> Result<Option<Looks>> {
        let (width, height) = close.dimensions();
        if width < 32 || height < 32 {
            return Ok(None);
        }
        let side = window.min(width).min(height);
        // Windows along the long side, spread evenly, overlapping.
        let starts = |length: u32| -> Vec<u32> {
            let count = (length.div_ceil(side) as usize).clamp(1, most);
            if count == 1 {
                return vec![(length - side) / 2];
            }
            (0..count)
                .map(|i| ((length - side) as usize * i / (count - 1)) as u32)
                .collect()
        };
        let mut corners = Vec::new();
        if width >= height {
            let top = (height - side) / 2;
            corners.extend(starts(width).into_iter().map(|left| (left, top)));
        } else {
            let left = (width - side) / 2;
            corners.extend(starts(height).into_iter().map(|top| (left, top)));
        }

        let plane = (SIDE * SIDE) as usize;
        // The windows, then the whole look. Zero is CLIP's mean colour, so
        // the padding around the whole look says nothing.
        let mut pixels = vec![0.0f32; (corners.len() + 1) * 3 * plane];
        let mut fill = |n: usize, image: &RgbImage, left: u32, top: u32| {
            let base = n * 3 * plane;
            for (x, y, pixel) in image.enumerate_pixels() {
                let index = ((y + top) * SIDE + x + left) as usize;
                for channel in 0..3 {
                    pixels[base + channel * plane + index] =
                        (f32::from(pixel[channel]) / 255.0 - MEAN[channel]) / STD[channel];
                }
            }
        };
        for (n, (left, top)) in corners.iter().enumerate() {
            let window = image::imageops::crop_imm(close, *left, *top, side, side).to_image();
            let window = image::imageops::resize(&window, SIDE, SIDE, FilterType::CatmullRom);
            fill(n, &window, 0, 0);
        }
        let long = width.max(height) as f32;
        let fit =
            |length: u32| ((length as f32 * SIDE as f32 / long).round() as u32).clamp(1, SIDE);
        let whole = image::imageops::resize(close, fit(width), fit(height), FilterType::Triangle);
        fill(
            corners.len(),
            &whole,
            (SIDE - whole.width()) / 2,
            (SIDE - whole.height()) / 2,
        );
        let count = corners.len() + 1;
        let input = Tensor::from_array(([count, 3, SIDE as usize, SIDE as usize], pixels))?;
        let mut vision = self
            .vision
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let outputs = vision.run(ort::inputs!["pixel_values" => input])?;
        let (shape, values) = outputs["image_embeds"].try_extract_tensor::<f32>()?;
        let dims = *shape.last().context("image embeddings have no shape")? as usize;
        if values.len() != count * dims {
            return Err(anyhow!("unexpected CLIP image output shape {shape:?}"));
        }
        let mut images: Vec<Vec<f32>> = values.chunks(dims).map(|c| unit(c.to_vec())).collect();
        drop(outputs);
        drop(vision);
        let whole = images.pop().unwrap_or_default();
        Ok(Some(Looks {
            windows: images,
            whole,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_is_a_racing_car_by_the_captions_it_is_nearest() {
        // Four captions on four axes: the first two say racing car.
        let kinds: Vec<Vec<f32>> = (0..4)
            .map(|axis| (0..4).map(|at| f32::from(u8::from(at == axis))).collect())
            .collect();
        assert!(racing_share(&kinds, 2, &kinds[1]) > 0.99);
        assert!(racing_share(&kinds, 2, &kinds[3]) < 0.01);
        // Between a racing caption and another one it is a coin toss.
        let between = unit(vec![1.0, 0.0, 1.0, 0.0]);
        assert!((racing_share(&kinds, 2, &between) - 0.5).abs() < 1e-3);
    }
}

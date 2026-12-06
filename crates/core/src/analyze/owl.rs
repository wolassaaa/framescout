//! Racing cars and people found with OWLv2, an open-vocabulary detector:
//! instead of a fixed list of classes it scores every part of the image
//! against short text queries, so it can look for "a racing car" where
//! COCO-trained models only know cars, motorcycles and aeroplanes.
//!
//! The model is Google's `owlv2-base-patch16-ensemble` (Apache-2.0) as
//! exported to ONNX for Transformers.js (`Xenova/owlv2-base-patch16-ensemble`,
//! `onnx/model.onnx`, which holds the text and image encoders together). The
//! queries are fixed, so their CLIP token ids are written out here and no
//! tokenizer is needed. Pre- and post-processing follow `Owlv2ImageProcessor`:
//! pad to a square with grey at the bottom and right, resize to 960, CLIP's
//! mean and deviation; boxes come as centre and size relative to the square,
//! scores as a sigmoid of the logits.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{anyhow, Context, Result};
use image::imageops::FilterType;
use image::RgbImage;
use ort::session::Session;
use ort::value::Tensor;

use super::detect::{environment, open_session, suppress, Detection};

const SIDE: usize = 960;
/// Tokens per query, as the processor pads them.
const TOKENS: usize = 16;
const MEAN: [f32; 3] = [0.481_454_7, 0.457_827_5, 0.408_210_7];
const STD: [f32; 3] = [0.268_629_5, 0.261_302_6, 0.275_777_1];

/// Each query: the label it reports, and its CLIP token ids (start, words,
/// end). Two wordings for the car; the better of them counts.
const QUERIES: [(&str, &[i64]); 3] = [
    // "a photo of a racing car"
    ("car", &[49406, 320, 1125, 539, 320, 3699, 1615, 49407]),
    // "a photo of a formula one car"
    (
        "car",
        &[49406, 320, 1125, 539, 320, 10776, 637, 1615, 49407],
    ),
    // "a photo of a person"
    ("person", &[49406, 320, 1125, 539, 320, 2533, 49407]),
];

/// OWLv2 scores run lower than a closed-set detector's: 0.1 is the usual
/// line in its own examples.
const CONFIDENCE: f32 = 0.1;
const OVERLAP: f32 = 0.3;

pub struct Owl {
    session: Mutex<Session>,
    pub device: &'static str,
}

impl Owl {
    pub fn load(model: &Path) -> Result<Self> {
        if !model.is_file() {
            return Err(anyhow!("model not found: {}", model.display()));
        }
        let environment = environment()?;
        let (session, device) = open_session(&environment, model)?;
        for name in ["input_ids", "pixel_values", "attention_mask"] {
            if !session.inputs().iter().any(|input| input.name() == name) {
                return Err(anyhow!("{} has no input {name}", model.display()));
            }
        }
        Ok(Self {
            session: Mutex::new(session),
            device,
        })
    }

    /// Finds racing cars and people in `image`, most confident first. Boxes
    /// are in `image`'s pixels.
    pub fn detect(&self, image: &RgbImage) -> Result<Vec<Detection>> {
        let (width, height) = image.dimensions();
        if width == 0 || height == 0 {
            return Ok(Vec::new());
        }
        // The square the boxes are relative to: the long edge, padded with
        // grey at the bottom or right, then scaled to 960.
        let square = width.max(height) as f32;
        let ratio = SIDE as f32 / square;
        let fitted = image::imageops::resize(
            image,
            ((width as f32 * ratio).round() as u32).clamp(1, SIDE as u32),
            ((height as f32 * ratio).round() as u32).clamp(1, SIDE as u32),
            FilterType::Triangle,
        );
        let plane = SIDE * SIDE;
        let mut pixels = vec![0.0f32; plane * 3];
        for channel in 0..3 {
            let grey = (0.5 - MEAN[channel]) / STD[channel];
            pixels[channel * plane..(channel + 1) * plane].fill(grey);
        }
        for (x, y, pixel) in fitted.enumerate_pixels() {
            let index = y as usize * SIDE + x as usize;
            for channel in 0..3 {
                pixels[channel * plane + index] =
                    (f32::from(pixel[channel]) / 255.0 - MEAN[channel]) / STD[channel];
            }
        }
        let mut ids = vec![0i64; QUERIES.len() * TOKENS];
        let mut mask = vec![0i64; QUERIES.len() * TOKENS];
        for (query, (_, tokens)) in QUERIES.iter().enumerate() {
            for (position, token) in tokens.iter().enumerate() {
                ids[query * TOKENS + position] = *token;
                mask[query * TOKENS + position] = 1;
            }
        }
        let inputs = ort::inputs![
            "input_ids" => Tensor::from_array(([QUERIES.len(), TOKENS], ids))?,
            "pixel_values" => Tensor::from_array(([1usize, 3, SIDE, SIDE], pixels))?,
            "attention_mask" => Tensor::from_array(([QUERIES.len(), TOKENS], mask))?,
        ];

        let mut session = self
            .session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let outputs = session.run(inputs)?;
        let (logit_shape, logits) = outputs["logits"].try_extract_tensor::<f32>()?;
        let (_, boxes) = outputs["pred_boxes"].try_extract_tensor::<f32>()?;
        let queries = *logit_shape.last().context("logits have no shape")? as usize;
        if queries != QUERIES.len() || logits.len() / queries != boxes.len() / 4 {
            return Err(anyhow!("unexpected OWLv2 output shape {logit_shape:?}"));
        }
        let logits = logits.to_vec();
        let boxes = boxes.to_vec();
        drop(outputs);
        drop(session);

        // Per patch, the best query of each label.
        let mut found: Vec<(&'static str, f32, [f32; 4])> = Vec::new();
        for (patch, scores) in logits.chunks_exact(queries).enumerate() {
            for label in ["car", "person"] {
                let score = QUERIES
                    .iter()
                    .zip(scores)
                    .filter(|((query_label, _), _)| *query_label == label)
                    .map(|(_, logit)| 1.0 / (1.0 + (-logit).exp()))
                    .fold(0.0f32, f32::max);
                if score < CONFIDENCE {
                    continue;
                }
                let [cx, cy, w, h] = [0, 1, 2, 3].map(|i| boxes[patch * 4 + i] * square);
                found.push((
                    label,
                    score,
                    [
                        (cx - w / 2.0).clamp(0.0, width as f32),
                        (cy - h / 2.0).clamp(0.0, height as f32),
                        (cx + w / 2.0).clamp(0.0, width as f32),
                        (cy + h / 2.0).clamp(0.0, height as f32),
                    ],
                ));
            }
        }
        let mut detections = Vec::new();
        for label in ["car", "person"] {
            let of_label: Vec<_> = found.iter().filter(|f| f.0 == label).collect();
            let areas: Vec<[f32; 4]> = of_label.iter().map(|f| f.2).collect();
            let scores: Vec<f32> = of_label.iter().map(|f| f.1).collect();
            for index in suppress(&areas, &scores, OVERLAP) {
                detections.push(Detection {
                    label,
                    confidence: scores[index],
                    area: areas[index],
                });
            }
        }
        detections.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        Ok(detections)
    }
}

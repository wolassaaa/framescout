//! People and vehicles, found with a YOLOX model (COCO classes) run through
//! ONNX Runtime. On Windows the graphics card is used through DirectML when
//! one is there; otherwise the processor runs it. The pre- and
//! post-processing follow v1's `detector.py`.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{anyhow, Context, Result};
use image::imageops::FilterType;
use image::RgbImage;
use ort::session::Session;
use ort::value::Tensor;
use serde::Serialize;

/// COCO classes that matter for culling, by class index. COCO has no
/// open-wheel racing cars: YOLOX takes them for cars, motorcycles,
/// aeroplanes and now and then trains or boats (600 frames of an F1 race,
/// 2026-12-06), so those count as vehicles too.
const CLASSES: &[(usize, &str)] = &[
    (0, "person"),
    (1, "bicycle"),
    (2, "car"),
    (3, "motorcycle"),
    (4, "airplane"),
    (5, "bus"),
    (6, "train"),
    (7, "truck"),
    (8, "boat"),
];

/// All 80 COCO class names, by index, for looking at what a model sees.
const COCO: [&str; 80] = [
    "person",
    "bicycle",
    "car",
    "motorcycle",
    "airplane",
    "bus",
    "train",
    "truck",
    "boat",
    "traffic light",
    "fire hydrant",
    "stop sign",
    "parking meter",
    "bench",
    "bird",
    "cat",
    "dog",
    "horse",
    "sheep",
    "cow",
    "elephant",
    "bear",
    "zebra",
    "giraffe",
    "backpack",
    "umbrella",
    "handbag",
    "tie",
    "suitcase",
    "frisbee",
    "skis",
    "snowboard",
    "sports ball",
    "kite",
    "baseball bat",
    "baseball glove",
    "skateboard",
    "surfboard",
    "tennis racket",
    "bottle",
    "wine glass",
    "cup",
    "fork",
    "knife",
    "spoon",
    "bowl",
    "banana",
    "apple",
    "sandwich",
    "orange",
    "broccoli",
    "carrot",
    "hot dog",
    "pizza",
    "donut",
    "cake",
    "chair",
    "couch",
    "potted plant",
    "bed",
    "dining table",
    "toilet",
    "tv",
    "laptop",
    "mouse",
    "remote",
    "keyboard",
    "cell phone",
    "microwave",
    "oven",
    "toaster",
    "sink",
    "refrigerator",
    "book",
    "clock",
    "vase",
    "scissors",
    "teddy bear",
    "hair drier",
    "toothbrush",
];

const CONFIDENCE: f32 = 0.30;
/// Without a vehicle at least this confident (and a twelfth of the frame
/// wide), `detect_tiled` looks again in tiles.
const TILE_AFTER_BELOW: f32 = 0.5;
const OVERLAP: f32 = 0.45;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detection {
    pub label: &'static str,
    pub confidence: f32,
    /// Left, top, right, bottom in the pixels of the image given to `detect`.
    #[serde(rename = "box")]
    pub area: [f32; 4],
}

pub struct Detector {
    session: Mutex<Session>,
    /// Square input side: 416 for the nano and tiny models, 640 otherwise.
    side: u32,
    /// What runs the model: "DirectML" or "CPU".
    pub device: &'static str,
    /// Every COCO class, not only people and vehicles
    /// (`FRAMESCOUT_DETECT_ALL=1`), to see what a model makes of a subject.
    all_classes: bool,
}

impl Detector {
    pub fn load(model: &Path) -> Result<Self> {
        if !model.is_file() {
            return Err(anyhow!("model not found: {}", model.display()));
        }
        let name = model
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let side = if name.contains("nano") || name.contains("tiny") {
            416
        } else {
            640
        };
        let environment = environment()?;
        let (session, device) = open_session(&environment, model)?;
        Ok(Self {
            session: Mutex::new(session),
            side,
            device,
            all_classes: std::env::var_os("FRAMESCOUT_DETECT_ALL").is_some(),
        })
    }

    /// Finds people and vehicles in `image`, most confident first.
    pub fn detect(&self, image: &RgbImage) -> Result<Vec<Detection>> {
        let (width, height) = image.dimensions();
        if width == 0 || height == 0 {
            return Ok(Vec::new());
        }
        let side = self.side;
        let ratio = (side as f32 / width as f32).min(side as f32 / height as f32);
        let fitted = image::imageops::resize(
            image,
            ((width as f32 * ratio).round() as u32).clamp(1, side),
            ((height as f32 * ratio).round() as u32).clamp(1, side),
            FilterType::Triangle,
        );
        // Letterboxed into grey (114), blue-green-red planes, 0–255 values.
        let plane = (side * side) as usize;
        let mut input = vec![114.0f32; plane * 3];
        for (x, y, pixel) in fitted.enumerate_pixels() {
            let index = (y * side + x) as usize;
            input[index] = f32::from(pixel[2]);
            input[plane + index] = f32::from(pixel[1]);
            input[2 * plane + index] = f32::from(pixel[0]);
        }
        let tensor = Tensor::from_array(([1usize, 3, side as usize, side as usize], input))?;

        let mut session = self
            .session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let outputs = session.run(ort::inputs![tensor])?;
        let (shape, values) = outputs[0].try_extract_tensor::<f32>()?;
        let columns = *shape.last().context("model output has no shape")? as usize;
        if columns < 6 || values.len() % columns != 0 {
            return Err(anyhow!("unexpected model output shape {shape:?}"));
        }
        let rows = decode(values, columns, side)?;
        drop(outputs);
        drop(session);

        let mut candidates: Vec<(usize, f32, [f32; 4])> = Vec::new();
        for row in rows.chunks_exact(columns) {
            let (class, class_score) =
                row[5..]
                    .iter()
                    .copied()
                    .enumerate()
                    .fold((0, f32::MIN), |best, (index, score)| {
                        if score > best.1 {
                            (index, score)
                        } else {
                            best
                        }
                    });
            let score = row[4] * class_score;
            let wanted = self.all_classes || CLASSES.iter().any(|(id, _)| *id == class);
            if score < CONFIDENCE || !wanted || class >= COCO.len() {
                continue;
            }
            let (cx, cy, w, h) = (row[0], row[1], row[2], row[3]);
            let area = [
                ((cx - w / 2.0) / ratio).clamp(0.0, width as f32),
                ((cy - h / 2.0) / ratio).clamp(0.0, height as f32),
                ((cx + w / 2.0) / ratio).clamp(0.0, width as f32),
                ((cy + h / 2.0) / ratio).clamp(0.0, height as f32),
            ];
            candidates.push((class, score, area));
        }

        let mut detections = Vec::new();
        let classes: Vec<(usize, &'static str)> = if self.all_classes {
            COCO.iter().copied().enumerate().collect()
        } else {
            CLASSES.to_vec()
        };
        for (class, label) in classes {
            let of_class: Vec<_> = candidates.iter().filter(|c| c.0 == class).collect();
            let boxes: Vec<[f32; 4]> = of_class.iter().map(|c| c.2).collect();
            let scores: Vec<f32> = of_class.iter().map(|c| c.1).collect();
            for index in suppress(&boxes, &scores, OVERLAP) {
                detections.push(Detection {
                    label,
                    confidence: scores[index],
                    area: boxes[index],
                });
            }
        }
        detections.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        Ok(detections)
    }
}

impl Detector {
    /// Like `detect`, and when the whole frame shows no confident vehicle,
    /// looks again in tiles of the model's own input size at full
    /// resolution, where a distant car is two and a half times larger than
    /// in the shrunk frame (1600-pixel proxy, 640 input). Up to seven runs
    /// of the model on a wide shot, one on a close one.
    pub fn detect_tiled(&self, image: &RgbImage) -> Result<Vec<Detection>> {
        let whole = self.detect(image)?;
        let (width, height) = image.dimensions();
        let side = self.side;
        let found = whole.iter().any(|d| {
            d.label != "person"
                && d.confidence >= TILE_AFTER_BELOW
                && d.area[2] - d.area[0] >= 0.08 * width as f32
        });
        if found || (width <= side && height <= side) {
            return Ok(whole);
        }
        let starts = |length: u32| -> Vec<u32> {
            if length <= side {
                vec![0]
            } else {
                let count = length.div_ceil(side) + 1;
                (0..count)
                    .map(|i| {
                        (u64::from(length - side) * u64::from(i) / u64::from(count - 1)) as u32
                    })
                    .collect()
            }
        };
        let mut all = whole;
        for top in starts(height) {
            for left in starts(width) {
                let tile = image::imageops::crop_imm(
                    image,
                    left,
                    top,
                    side.min(width - left),
                    side.min(height - top),
                )
                .to_image();
                for mut detection in self.detect(&tile)? {
                    detection.area[0] += left as f32;
                    detection.area[2] += left as f32;
                    detection.area[1] += top as f32;
                    detection.area[3] += top as f32;
                    all.push(detection);
                }
            }
        }
        // One box per object: overlaps across tiles and with the whole frame.
        let mut merged = Vec::new();
        let labels: Vec<&'static str> = {
            let mut labels: Vec<_> = all.iter().map(|d| d.label).collect();
            labels.sort_unstable();
            labels.dedup();
            labels
        };
        for label in labels {
            let of_label: Vec<&Detection> = all.iter().filter(|d| d.label == label).collect();
            let boxes: Vec<[f32; 4]> = of_label.iter().map(|d| d.area).collect();
            let scores: Vec<f32> = of_label.iter().map(|d| d.confidence).collect();
            for index in suppress(&boxes, &scores, OVERLAP) {
                merged.push(of_label[index].clone());
            }
        }
        merged.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        Ok(merged)
    }
}

/// DirectML first (any DirectX 12 graphics card), the processor otherwise.
/// ONNX Runtime allows one environment a process; every model shares it.
pub(crate) fn environment() -> Result<ort::environment::Environment> {
    static SHARED: Mutex<Option<ort::environment::Environment>> = Mutex::new(None);
    let mut shared = SHARED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(environment) = shared.as_ref() {
        return Ok(environment.clone());
    }
    let built = ort::init()
        .with_name("framescout")
        .build()
        .context("start ONNX Runtime")?;
    Ok(shared.insert(built).clone())
}

pub(crate) fn open_session(
    environment: &ort::environment::Environment,
    model: &Path,
) -> Result<(Session, &'static str)> {
    #[cfg(windows)]
    {
        let gpu = || -> Result<Session> {
            let mut builder = Session::builder(environment)?
                .with_execution_providers([ort::ep::DirectML::default().build().error_on_failure()])
                .map_err(|error| anyhow!("{error}"))?;
            Ok(builder.commit_from_file(model)?)
        };
        if let Ok(session) = gpu() {
            return Ok((session, "DirectML"));
        }
    }
    let session = Session::builder(environment)?
        .commit_from_file(model)
        .with_context(|| format!("load {}", model.display()))?;
    Ok((session, "CPU"))
}

/// Turns grid-relative outputs into input-pixel centres and sizes, as
/// YOLOX's demo code does for exports without the decoding built in.
fn decode(values: &[f32], columns: usize, side: u32) -> Result<Vec<f32>> {
    let mut cells = Vec::new();
    for stride in [8u32, 16, 32] {
        let count = side / stride;
        for y in 0..count {
            for x in 0..count {
                cells.push((x as f32, y as f32, stride as f32));
            }
        }
    }
    if values.len() / columns != cells.len() {
        return Err(anyhow!(
            "model output has {} rows, a {side} input needs {}",
            values.len() / columns,
            cells.len()
        ));
    }
    let mut rows = values.to_vec();
    for (row, (x, y, stride)) in rows.chunks_exact_mut(columns).zip(cells) {
        row[0] = (row[0] + x) * stride;
        row[1] = (row[1] + y) * stride;
        row[2] = row[2].clamp(-12.0, 12.0).exp() * stride;
        row[3] = row[3].clamp(-12.0, 12.0).exp() * stride;
    }
    Ok(rows)
}

/// Non-maximum suppression: indices of the boxes kept, best first.
pub(crate) fn suppress(boxes: &[[f32; 4]], scores: &[f32], threshold: f32) -> Vec<usize> {
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    let area = |b: &[f32; 4]| (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
    let mut keep = Vec::new();
    while let Some((&first, rest)) = order.split_first() {
        keep.push(first);
        let a = boxes[first];
        order = rest
            .iter()
            .copied()
            .filter(|&other| {
                let b = boxes[other];
                let width = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
                let height = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
                let overlap = width * height;
                let union = area(&a) + area(&b) - overlap;
                union <= 0.0 || overlap / union <= threshold
            })
            .collect();
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_outputs_become_input_pixels_as_in_v1() {
        // v1's test: a zero prediction for a 416 input decodes the second
        // cell's centre to x = 8 and every width to 8 (exp(0) × stride 8).
        let rows = (416 / 8) * (416 / 8) + (416 / 16) * (416 / 16) + (416 / 32) * (416 / 32);
        assert_eq!(rows, 3549);
        let decoded = decode(&vec![0.0; rows * 85], 85, 416).unwrap();
        assert_eq!(decoded[85], 8.0);
        assert_eq!(decoded[2], 8.0);
        assert!(decode(&vec![0.0; 10 * 85], 85, 416).is_err());
    }

    #[test]
    fn overlapping_boxes_keep_only_the_most_confident() {
        let boxes = [
            [0.0, 0.0, 10.0, 10.0],
            [1.0, 1.0, 11.0, 11.0],
            [50.0, 50.0, 60.0, 60.0],
        ];
        assert_eq!(suppress(&boxes, &[0.6, 0.9, 0.5], 0.45), vec![1, 2]);
    }
}

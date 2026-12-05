//! A very small learned model over the pixel measures: logistic regression
//! on a fixed list of numbers per photo, trained on the photographer's own
//! keep and reject decisions. Every prediction comes with the measures that
//! pushed it most, so a suggestion can always say why; the model only
//! proposes, like the fixed rules it may later refine.
//!
//! Experimental: nothing in the app uses it yet. `examples/cull_model.rs`
//! trains and cross-validates it on labelled photos.

use serde::{Deserialize, Serialize};

use super::profile::Profile;
use super::quality::Frame;

/// What the model sees, in order. Each name is also its reason text key.
pub const FEATURES: [&str; 16] = [
    "sharpest_tile",       // ln peak Laplacian variance
    "whole_frame",         // ln whole-frame Laplacian variance
    "crisp",               // ln(1 + weakest-direction sharpness)
    "share_of_burst_best", // peak / sharpest peak in the burst
    "sharp_area",
    "peak_streak",
    "streak",
    "stops_from_shoot", // log2(key / shoot's median key)
    "shadow_clip",
    "highlight_clip",
    "contrast",
    "colorfulness", // / 100
    "noise",        // ln(1 + noise)
    "shutter",      // log2 of exposure time in seconds
    "iso",          // log2(ISO / 100)
    "burst_size",   // ln burst size
];

pub const FEATURE_COUNT: usize = FEATURES.len();

/// Everything one photo's features are worked out from.
pub struct Inputs<'a> {
    pub frame: &'a Frame,
    pub profile: &'a Profile,
    pub exposure_time: Option<f64>,
    pub iso: Option<u32>,
    /// Median `Profile::key` of the shoot (`exposure::shoot_key`).
    pub shoot_key: Option<f64>,
    /// Sharpest `Frame::peak` among the photo's burst, itself included.
    pub burst_best: f64,
    pub burst_size: usize,
}

pub fn features(inputs: &Inputs) -> [f64; FEATURE_COUNT] {
    let Inputs { frame, profile, .. } = inputs;
    let ln = |value: f64| value.max(1e-6).ln();
    [
        ln(frame.peak),
        ln(frame.whole),
        (1.0 + profile.crisp.max(0.0)).ln(),
        if inputs.burst_best > 0.0 {
            (frame.peak / inputs.burst_best).min(1.0)
        } else {
            1.0
        },
        profile.sharp_area,
        profile.peak_streak,
        profile.streak,
        inputs
            .shoot_key
            .map_or(0.0, |key| (profile.key.max(1e-6) / key.max(1e-6)).log2()),
        profile.shadow_clip,
        profile.highlight_clip,
        profile.contrast,
        profile.colorfulness / 100.0,
        (1.0 + profile.noise.max(0.0)).ln(),
        inputs
            .exposure_time
            .filter(|t| *t > 0.0)
            .map_or(-8.0, f64::log2),
        inputs
            .iso
            .map_or(0.0, |iso| (f64::from(iso.max(1)) / 100.0).log2()),
        (inputs.burst_size.max(1) as f64).ln(),
    ]
}

/// Logistic regression on standardised features. `predict` gives the
/// probability that the photographer keeps the photo.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Model {
    pub mean: Vec<f64>,
    pub scale: Vec<f64>,
    pub weights: Vec<f64>,
    pub bias: f64,
}

/// One measure's push on a prediction, in log-odds: negative pushes towards
/// reject.
#[derive(Debug, Clone, PartialEq)]
pub struct Push {
    pub feature: &'static str,
    pub amount: f64,
}

fn sigmoid(z: f64) -> f64 {
    1.0 / (1.0 + (-z).exp())
}

impl Model {
    /// Fits on `rows` (features) and `kept` (the decision for each row).
    /// Keeps and rejects are weighted to count equally, since rejects are
    /// usually few; `l2` holds weights towards zero (1.0 is a fair start).
    // Matrix code reads better with indices.
    #[allow(clippy::needless_range_loop)]
    pub fn train(rows: &[[f64; FEATURE_COUNT]], kept: &[bool], l2: f64) -> Option<Model> {
        let n = rows.len();
        let positives = kept.iter().filter(|k| **k).count();
        if n != kept.len() || positives == 0 || positives == n {
            return None;
        }
        let mut mean = vec![0.0; FEATURE_COUNT];
        let mut scale = vec![0.0; FEATURE_COUNT];
        for row in rows {
            for (m, v) in mean.iter_mut().zip(row) {
                *m += v / n as f64;
            }
        }
        for row in rows {
            for ((s, v), m) in scale.iter_mut().zip(row).zip(&mean) {
                *s += (v - m).powi(2) / n as f64;
            }
        }
        for s in &mut scale {
            *s = if *s > 1e-12 { s.sqrt() } else { 1.0 };
        }
        let z: Vec<[f64; FEATURE_COUNT]> = rows
            .iter()
            .map(|row| std::array::from_fn(|j| (row[j] - mean[j]) / scale[j]))
            .collect();
        let weight_kept = n as f64 / (2.0 * positives as f64);
        let weight_rejected = n as f64 / (2.0 * (n - positives) as f64);

        // Newton's method (iteratively reweighted least squares): a handful
        // of steps on a 17 × 17 system.
        const D: usize = FEATURE_COUNT + 1;
        let mut beta = [0.0f64; D];
        for _ in 0..50 {
            let mut gradient = [0.0f64; D];
            let mut hessian = [[0.0f64; D]; D];
            for (row, &k) in z.iter().zip(kept) {
                let x: [f64; D] =
                    std::array::from_fn(|j| if j < FEATURE_COUNT { row[j] } else { 1.0 });
                let p = sigmoid(x.iter().zip(&beta).map(|(a, b)| a * b).sum());
                let w = if k { weight_kept } else { weight_rejected };
                let error = w * (p - f64::from(u8::from(k)));
                let curvature = w * p * (1.0 - p);
                for i in 0..D {
                    gradient[i] += error * x[i];
                    for j in 0..=i {
                        hessian[i][j] += curvature * x[i] * x[j];
                    }
                }
            }
            for i in 0..D {
                for j in 0..i {
                    hessian[j][i] = hessian[i][j];
                }
            }
            // The bias is not held back.
            for i in 0..FEATURE_COUNT {
                gradient[i] += l2 * beta[i];
                hessian[i][i] += l2;
            }
            let step = solve(hessian, gradient)?;
            let mut largest = 0.0f64;
            for i in 0..D {
                beta[i] -= step[i];
                largest = largest.max(step[i].abs());
            }
            if largest < 1e-8 {
                break;
            }
        }
        Some(Model {
            mean,
            scale,
            weights: beta[..FEATURE_COUNT].to_vec(),
            bias: beta[FEATURE_COUNT],
        })
    }

    fn standard(&self, row: &[f64; FEATURE_COUNT]) -> [f64; FEATURE_COUNT] {
        std::array::from_fn(|j| (row[j] - self.mean[j]) / self.scale[j])
    }

    /// Probability, 0 to 1, that the photo is kept.
    pub fn predict(&self, row: &[f64; FEATURE_COUNT]) -> f64 {
        let z = self.standard(row);
        sigmoid(self.bias + z.iter().zip(&self.weights).map(|(a, b)| a * b).sum::<f64>())
    }

    /// The measures that moved this prediction most, strongest first.
    pub fn explain(&self, row: &[f64; FEATURE_COUNT], count: usize) -> Vec<Push> {
        let z = self.standard(row);
        let mut pushes: Vec<Push> = FEATURES
            .iter()
            .zip(z.iter().zip(&self.weights))
            .map(|(feature, (value, weight))| Push {
                feature,
                amount: value * weight,
            })
            .collect();
        pushes.sort_by(|a, b| b.amount.abs().total_cmp(&a.amount.abs()));
        pushes.truncate(count);
        pushes
    }
}

/// Solves `a x = b` by Gaussian elimination with partial pivoting.
// Matrix code reads better with indices.
#[allow(clippy::needless_range_loop)]
fn solve<const D: usize>(mut a: [[f64; D]; D], mut b: [f64; D]) -> Option<[f64; D]> {
    for column in 0..D {
        let pivot =
            (column..D).max_by(|&x, &y| a[x][column].abs().total_cmp(&a[y][column].abs()))?;
        if a[pivot][column].abs() < 1e-12 {
            return None;
        }
        a.swap(column, pivot);
        b.swap(column, pivot);
        for row in column + 1..D {
            let factor = a[row][column] / a[column][column];
            for k in column..D {
                a[row][k] -= factor * a[column][k];
            }
            b[row] -= factor * b[column];
        }
    }
    let mut x = [0.0; D];
    for row in (0..D).rev() {
        let rest: f64 = (row + 1..D).map(|k| a[row][k] * x[k]).sum();
        x[row] = (b[row] - rest) / a[row][row];
    }
    Some(x)
}

/// Area under the ROC curve: the chance that a random kept photo scores
/// above a random rejected one (ties count half). 0.5 is guessing.
pub fn auc(scores: &[f64], kept: &[bool]) -> Option<f64> {
    let mut order: Vec<usize> = (0..scores.len()).collect();
    order.sort_by(|&a, &b| scores[a].total_cmp(&scores[b]));
    let positives = kept.iter().filter(|k| **k).count() as f64;
    let negatives = kept.len() as f64 - positives;
    if positives == 0.0 || negatives == 0.0 {
        return None;
    }
    // Mann–Whitney U with average ranks for ties.
    let mut rank_sum = 0.0;
    let mut i = 0;
    while i < order.len() {
        let mut j = i;
        while j + 1 < order.len() && scores[order[j + 1]] == scores[order[i]] {
            j += 1;
        }
        let rank = (i + j) as f64 / 2.0 + 1.0;
        for &index in &order[i..=j] {
            if kept[index] {
                rank_sum += rank;
            }
        }
        i = j + 1;
    }
    Some((rank_sum - positives * (positives + 1.0) / 2.0) / (positives * negatives))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small deterministic generator, so tests need no crate.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
        }
        fn normal(&mut self) -> f64 {
            let (u, v) = (self.next().max(1e-12), self.next());
            (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
        }
    }

    /// Photos where only sharpness (feature 0) and share of the burst's best
    /// (feature 3) decide; everything else is noise. One in ten is rejected.
    fn shoot(count: usize, seed: u64) -> (Vec<[f64; FEATURE_COUNT]>, Vec<bool>) {
        let mut random = Lcg(seed);
        let mut rows = Vec::new();
        let mut kept = Vec::new();
        for _ in 0..count {
            let row: [f64; FEATURE_COUNT] = std::array::from_fn(|_| random.normal());
            let odds = 2.5 * row[0] + 1.5 * row[3] + 2.5 + 0.5 * random.normal();
            rows.push(row);
            kept.push(odds > 0.0);
        }
        (rows, kept)
    }

    #[test]
    fn it_learns_which_measures_matter() {
        let (rows, kept) = shoot(2000, 7);
        assert!(kept.iter().filter(|k| !**k).count() > 50, "some rejects");
        let model = Model::train(&rows, &kept, 1.0).unwrap();
        let strongest: Vec<&str> = {
            let mut order: Vec<usize> = (0..FEATURE_COUNT).collect();
            order.sort_by(|&a, &b| model.weights[b].abs().total_cmp(&model.weights[a].abs()));
            order[..2].iter().map(|&i| FEATURES[i]).collect()
        };
        assert_eq!(strongest, ["sharpest_tile", "share_of_burst_best"]);
        assert!(model.weights[0] > 0.0 && model.weights[3] > 0.0);

        // Fresh photos from the same shoot.
        let (test, truth) = shoot(1000, 99);
        let scores: Vec<f64> = test.iter().map(|row| model.predict(row)).collect();
        assert!(auc(&scores, &truth).unwrap() > 0.95);
    }

    #[test]
    fn a_reject_is_explained_by_what_caused_it() {
        let (rows, kept) = shoot(2000, 3);
        let model = Model::train(&rows, &kept, 1.0).unwrap();
        let mut soft = [0.0; FEATURE_COUNT];
        soft[0] = -3.0; // very soft
        assert!(model.predict(&soft) < 0.2);
        let reasons = model.explain(&soft, 2);
        assert_eq!(reasons[0].feature, "sharpest_tile");
        assert!(reasons[0].amount < 0.0);
    }

    #[test]
    fn it_needs_both_decisions() {
        let (rows, _) = shoot(20, 1);
        assert!(Model::train(&rows, &[true; 20], 1.0).is_none());
    }

    #[test]
    fn auc_counts_ties_as_half() {
        assert_eq!(auc(&[0.1, 0.9], &[false, true]), Some(1.0));
        assert_eq!(auc(&[0.9, 0.1], &[false, true]), Some(0.0));
        assert_eq!(auc(&[0.5, 0.5], &[false, true]), Some(0.5));
        assert_eq!(auc(&[0.5], &[true]), None);
    }
}

//! PP-OCRv4 text recognition preprocessing, character dictionary (`ppocr_keys_v1.txt`), and CTC decoding.

use std::path::Path;

use image::{RgbImage, imageops};
use ndarray::{Array4, ArrayView2};

use crate::error::OcrError;

/// Maximum dynamic recognition width to prevent pathological memory allocations on extreme aspect ratios.
const MAX_REC_WIDTH: u32 = 2048;

/// Character lookup table loaded from `ppocr_keys_v1.txt`.
///
/// Index `0` is reserved for the CTC blank token; dictionary entries map to indices `1..=chars.len()`.
#[derive(Debug, Clone)]
pub struct CharDict {
    /// Index 0 is empty (`""`, CTC blank); `1..` hold dictionary tokens.
    tokens: Vec<String>,
}

impl CharDict {
    /// Loads a PP-OCR dictionary file from disk.
    pub fn from_file(path: &Path) -> Result<Self, OcrError> {
        let content = std::fs::read_to_string(path).map_err(|err| OcrError::InvalidDictionary {
            path: path.to_path_buf(),
            reason: err.to_string(),
        })?;
        Self::from_str_content(&content, path)
    }

    /// Parses dictionary text (one token per line) and appends the space character per PP-OCRv4
    /// (`use_space_char = true`) when not already present.
    pub fn from_str_content(content: &str, source_path: &Path) -> Result<Self, OcrError> {
        let mut tokens = Vec::with_capacity(6700);
        // Index 0 = CTC blank.
        tokens.push(String::new());

        for line in content.lines() {
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if !trimmed.is_empty() {
                tokens.push(trimmed.to_string());
            }
        }

        if tokens.len() <= 1 {
            return Err(OcrError::InvalidDictionary {
                path: source_path.to_path_buf(),
                reason: "dictionary contains no character entries".to_string(),
            });
        }

        // Standard PP-OCRv4 `ppocr_keys_v1.txt` appends a trailing space token (`use_space_char=True`).
        if !tokens.iter().skip(1).any(|t| t == " ") {
            tokens.push(" ".to_string());
        }

        Ok(Self { tokens })
    }

    /// Total number of classes including CTC blank at index 0.
    pub fn vocab_size(&self) -> usize {
        self.tokens.len()
    }

    /// Looks up the token at class `index` (returns `None` for blank `0` or out-of-range).
    pub fn get(&self, index: usize) -> Option<&str> {
        if index == 0 {
            return None;
        }
        self.tokens.get(index).map(String::as_str)
    }
}

/// Output of CTC greedy decoding for a single cropped text line.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedLine {
    pub text: String,
    pub confidence: f32,
}

/// Pre-processes a rectified text line crop into an NCHW `[1, 3, img_h, padded_w]` tensor for
/// `ch_PP-OCRv4_rec_infer.onnx`.
pub fn preprocess_rec(crop: &RgbImage, img_h: u32, min_img_w: u32) -> Array4<f32> {
    let target_h = img_h.max(8);
    let (w, h) = crop.dimensions();
    let ratio = w.max(1) as f32 / h.max(1) as f32;
    let dynamic_w = ((target_h as f32 * ratio).ceil() as u32).clamp(1, MAX_REC_WIDTH);
    let padded_w = dynamic_w.max(min_img_w.max(32)).min(MAX_REC_WIDTH);
    let resized_w = dynamic_w.min(padded_w);

    let resized = imageops::resize(crop, resized_w, target_h, imageops::FilterType::Triangle);
    let mut tensor = Array4::<f32>::zeros((1, 3, target_h as usize, padded_w as usize));

    for (x, y, pixel) in resized.enumerate_pixels() {
        let [r, g, b] = pixel.0;
        let xi = x as usize;
        let yi = y as usize;
        // BGR ordering normalized to [-1, 1] matching PP-OCRv4 rec ONNX.
        tensor[[0, 0, yi, xi]] = (f32::from(b) / 255.0 - 0.5) / 0.5;
        tensor[[0, 1, yi, xi]] = (f32::from(g) / 255.0 - 0.5) / 0.5;
        tensor[[0, 2, yi, xi]] = (f32::from(r) / 255.0 - 0.5) / 0.5;
    }

    tensor
}

/// Performs greedy CTC decoding on a `[T, C]` probability or logit matrix.
///
/// Collapses consecutive duplicate class indices and removes blank index `0`. If the input row does
/// not look like normalized probabilities (`[0, 1]` summing near 1), automatically applies softmax
/// to compute accurate per-character confidences.
pub fn ctc_decode(seq: ArrayView2<'_, f32>, dict: &CharDict) -> DecodedLine {
    let (steps, num_classes) = seq.dim();
    if steps == 0 || num_classes == 0 {
        return DecodedLine {
            text: String::new(),
            confidence: 0.0,
        };
    }

    let mut text = String::new();
    let mut conf_sum = 0.0f64;
    let mut char_count = 0u64;
    let mut prev_idx: usize = 0;

    for t in 0..steps {
        let row = seq.row(t);
        let mut best_idx = 0usize;
        let mut best_val = f32::NEG_INFINITY;
        let mut row_sum = 0.0f32;
        let mut all_unit_range = true;

        for (c, &val) in row.iter().enumerate() {
            if !val.is_finite() {
                continue;
            }
            if !(0.0..=1.001).contains(&val) {
                all_unit_range = false;
            }
            row_sum += val;
            if val > best_val {
                best_val = val;
                best_idx = c;
            }
        }

        let is_duplicate = best_idx == prev_idx;
        prev_idx = best_idx;

        if best_idx == 0 || is_duplicate {
            continue;
        }

        if let Some(tok) = dict.get(best_idx) {
            let prob = if all_unit_range && (0.95..=1.05).contains(&row_sum) {
                best_val.clamp(0.0, 1.0)
            } else {
                // Numerically stable softmax probability for `best_idx`.
                let mut denom = 0.0f64;
                for &v in row.iter() {
                    if v.is_finite() {
                        denom += f64::from(v - best_val).exp();
                    }
                }
                if denom > 0.0 {
                    (1.0 / denom) as f32
                } else {
                    0.0
                }
            };

            text.push_str(tok);
            conf_sum += f64::from(prob);
            char_count += 1;
        }
    }

    let confidence = if char_count > 0 {
        (conf_sum / char_count as f64) as f32
    } else {
        0.0
    };

    DecodedLine {
        text: text.trim().to_string(),
        confidence,
    }
}

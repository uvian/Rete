//! Optional PP-OCR text orientation classifier (0° vs 180°) preprocessing and decision logic.

use image::{RgbImage, imageops};
use ndarray::Array4;

/// Standard input dimensions for `ch_ppocr_mobile_v2.0_cls_infer.onnx`.
pub const CLS_IMG_H: u32 = 48;
pub const CLS_IMG_W: u32 = 192;

/// Pre-processes a cropped text line image into a `[1, 3, 48, 192]` NCHW tensor for `cls`.
pub fn preprocess_cls(crop: &RgbImage) -> Array4<f32> {
    let (w, h) = crop.dimensions();
    let ratio = w.max(1) as f32 / h.max(1) as f32;
    let resized_w = ((CLS_IMG_H as f32 * ratio).ceil() as u32).clamp(1, CLS_IMG_W);

    let resized = imageops::resize(crop, resized_w, CLS_IMG_H, imageops::FilterType::Triangle);
    let mut tensor = Array4::<f32>::zeros((1, 3, CLS_IMG_H as usize, CLS_IMG_W as usize));

    for (x, y, pixel) in resized.enumerate_pixels() {
        let [r, g, b] = pixel.0;
        let xi = x as usize;
        let yi = y as usize;
        // BGR ordering normalized to [-1, 1] matching PaddleOCR cls ONNX.
        tensor[[0, 0, yi, xi]] = (f32::from(b) / 255.0 - 0.5) / 0.5;
        tensor[[0, 1, yi, xi]] = (f32::from(g) / 255.0 - 0.5) / 0.5;
        tensor[[0, 2, yi, xi]] = (f32::from(r) / 255.0 - 0.5) / 0.5;
    }

    tensor
}

/// Returns `true` if the orientation classifier indicates the crop is upside-down (180°) with
/// confidence at least `cls_thresh`.
pub fn should_rotate_180(probs: &[f32], cls_thresh: f32) -> bool {
    if probs.len() < 2 {
        return false;
    }
    let p0 = probs[0];
    let p180 = probs[1];
    p180 > p0 && p180 >= cls_thresh
}

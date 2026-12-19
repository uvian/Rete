//! PP-OCRv4 DBNet text detection pre-processing, post-processing, and perspective crop.

use std::cmp::Ordering;

use image::{GrayImage, Luma, Rgb, RgbImage, imageops};
use imageproc::contours::{BorderType, find_contours};
use imageproc::geometric_transformations::{Interpolation, Projection, warp_into};
use imageproc::geometry::convex_hull;
use imageproc::point::Point;
use ndarray::{Array4, ArrayView2};

/// ImageNet mean/std used by PP-OCRv4 DBNet detection preprocessing.
const DET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const DET_STD: [f32; 3] = [0.229, 0.224, 0.225];
const MIN_BOX_SIDE: f32 = 3.0;
const MAX_CANDIDATES: usize = 1000;

/// Output of DBNet detection pre-processing.
#[derive(Debug, Clone)]
pub struct DetPreprocess {
    /// NCHW tensor `[1, 3, resized_h, resized_w]` ready for `ch_PP-OCRv4_det_infer.onnx`.
    pub tensor: Array4<f32>,
    pub orig_w: u32,
    pub orig_h: u32,
    pub resized_w: u32,
    pub resized_h: u32,
}

/// A detected text region quadrilateral ordered clockwise starting from top-left (`tl, tr, br, bl`).
#[derive(Debug, Clone, PartialEq)]
pub struct TextBox {
    pub points: [[f32; 2]; 4],
    pub score: f32,
}

/// Rounds a positive dimension to the nearest multiple of 32 (minimum 32).
pub fn round_to_multiple_of_32(dim: f32) -> u32 {
    let rounded = ((dim / 32.0).round() as u32).saturating_mul(32);
    rounded.max(32)
}

/// Pre-processes an RGB image for PP-OCRv4 DBNet text detection.
///
/// Resizes the image so its longest side is at most `limit_side_len` (when larger), rounds both
/// dimensions to multiples of 32, and normalizes into `[1, 3, H, W]` (BGR order matching RapidOCR /
/// PaddleOCR ONNX weights).
pub fn preprocess_det(img: &RgbImage, limit_side_len: u32) -> DetPreprocess {
    let (orig_w, orig_h) = img.dimensions();
    let max_side = orig_w.max(orig_h).max(1);
    let limit = limit_side_len.max(32);

    let ratio = if max_side > limit {
        limit as f32 / max_side as f32
    } else {
        1.0
    };

    let resized_w = round_to_multiple_of_32(orig_w as f32 * ratio);
    let resized_h = round_to_multiple_of_32(orig_h as f32 * ratio);

    let resized = if resized_w == orig_w && resized_h == orig_h {
        img.clone()
    } else {
        imageops::resize(img, resized_w, resized_h, imageops::FilterType::Triangle)
    };

    let h = resized_h as usize;
    let w = resized_w as usize;
    let mut tensor = Array4::<f32>::zeros((1, 3, h, w));

    for (x, y, pixel) in resized.enumerate_pixels() {
        let [r, g, b] = pixel.0;
        let xi = x as usize;
        let yi = y as usize;
        // RapidOCR / PaddleOCR DBNet ONNX models expect BGR channel ordering with ImageNet stats.
        tensor[[0, 0, yi, xi]] = (f32::from(b) / 255.0 - DET_MEAN[0]) / DET_STD[0];
        tensor[[0, 1, yi, xi]] = (f32::from(g) / 255.0 - DET_MEAN[1]) / DET_STD[1];
        tensor[[0, 2, yi, xi]] = (f32::from(r) / 255.0 - DET_MEAN[2]) / DET_STD[2];
    }

    DetPreprocess {
        tensor,
        orig_w,
        orig_h,
        resized_w,
        resized_h,
    }
}

/// Post-processes a DBNet probability map `[H, W]` into reading-order text boxes in original image
/// coordinates.
pub fn postprocess_det(
    prob_map: ArrayView2<'_, f32>,
    orig_w: u32,
    orig_h: u32,
    det_thresh: f32,
    box_thresh: f32,
    unclip_ratio: f32,
) -> Vec<TextBox> {
    let (map_h, map_w) = prob_map.dim();
    if map_h == 0 || map_w == 0 || orig_w == 0 || orig_h == 0 {
        return Vec::new();
    }

    let mut binary = GrayImage::new(map_w as u32, map_h as u32);
    for y in 0..map_h {
        for x in 0..map_w {
            let v = if prob_map[[y, x]] > det_thresh {
                255u8
            } else {
                0u8
            };
            binary.put_pixel(x as u32, y as u32, Luma([v]));
        }
    }

    let contours = find_contours::<i32>(&binary);
    let scale_x = orig_w as f32 / map_w as f32;
    let scale_y = orig_h as f32 / map_h as f32;

    let mut boxes = Vec::new();
    for contour in contours.iter().take(MAX_CANDIDATES) {
        if contour.border_type != BorderType::Outer || contour.points.len() < 4 {
            continue;
        }

        let Some((rect_pts, short_side)) = min_area_rect(&contour.points) else {
            continue;
        };
        if short_side < MIN_BOX_SIDE {
            continue;
        }

        let score = box_score_fast(prob_map, &rect_pts);
        if score < box_thresh {
            continue;
        }

        let unclipped = unclip_quad(&rect_pts, unclip_ratio);
        let ordered = order_quad_clockwise(unclipped);

        let mut scaled = [[0.0f32; 2]; 4];
        for (i, pt) in ordered.iter().enumerate() {
            scaled[i] = [
                (pt[0] * scale_x).clamp(0.0, orig_w as f32),
                (pt[1] * scale_y).clamp(0.0, orig_h as f32),
            ];
        }

        let w1 = dist(scaled[0], scaled[1]);
        let w2 = dist(scaled[2], scaled[3]);
        let h1 = dist(scaled[0], scaled[3]);
        let h2 = dist(scaled[1], scaled[2]);
        if w1.max(w2) < MIN_BOX_SIDE || h1.max(h2) < MIN_BOX_SIDE {
            continue;
        }

        boxes.push(TextBox {
            points: scaled,
            score,
        });
    }

    sort_boxes_reading_order(&mut boxes);
    boxes
}

/// Computes the minimum-area oriented bounding rectangle for a 2D integer contour using its convex
/// hull and rotating calipers. Returns `(quad_points, min_side_length)`.
fn min_area_rect(points: &[Point<i32>]) -> Option<([[f32; 2]; 4], f32)> {
    if points.is_empty() {
        return None;
    }

    let hull = convex_hull(points);
    if hull.is_empty() {
        return None;
    }
    if hull.len() < 3 {
        // Fallback to axis-aligned bounding box for degenerate contours.
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for p in points {
            let x = p.x as f32;
            let y = p.y as f32;
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        let w = max_x - min_x;
        let h = max_y - min_y;
        return Some((
            [
                [min_x, min_y],
                [max_x, min_y],
                [max_x, max_y],
                [min_x, max_y],
            ],
            w.min(h),
        ));
    }

    let hull_f: Vec<[f32; 2]> = hull.iter().map(|p| [p.x as f32, p.y as f32]).collect();
    let n = hull_f.len();

    let mut best_area = f32::INFINITY;
    let mut best_quad = [[0.0f32; 2]; 4];
    let mut best_min_side = 0.0f32;

    for i in 0..n {
        let p0 = hull_f[i];
        let p1 = hull_f[(i + 1) % n];
        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let edge_len = (dx * dx + dy * dy).sqrt();
        if edge_len <= 1e-6 {
            continue;
        }
        let ux = dx / edge_len;
        let uy = dy / edge_len;
        let vx = -uy;
        let vy = ux;

        let mut min_u = f32::INFINITY;
        let mut max_u = f32::NEG_INFINITY;
        let mut min_v = f32::INFINITY;
        let mut max_v = f32::NEG_INFINITY;

        for p in &hull_f {
            let proj_u = p[0] * ux + p[1] * uy;
            let proj_v = p[0] * vx + p[1] * vy;
            min_u = min_u.min(proj_u);
            max_u = max_u.max(proj_u);
            min_v = min_v.min(proj_v);
            max_v = max_v.max(proj_v);
        }

        let w = max_u - min_u;
        let h = max_v - min_v;
        let area = w * h;
        if area < best_area {
            best_area = area;
            best_min_side = w.min(h);
            best_quad = [
                [ux * min_u + vx * min_v, uy * min_u + vy * min_v],
                [ux * max_u + vx * min_v, uy * max_u + vy * min_v],
                [ux * max_u + vx * max_v, uy * max_u + vy * max_v],
                [ux * min_u + vx * max_v, uy * min_u + vy * max_v],
            ];
        }
    }

    if !best_area.is_finite() {
        return None;
    }

    Some((order_quad_clockwise(best_quad), best_min_side))
}

/// Computes the mean probability inside a convex quad on `prob_map`.
fn box_score_fast(prob_map: ArrayView2<'_, f32>, quad: &[[f32; 2]; 4]) -> f32 {
    let (h, w) = prob_map.dim();
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in quad {
        min_x = min_x.min(p[0]);
        max_x = max_x.max(p[0]);
        min_y = min_y.min(p[1]);
        max_y = max_y.max(p[1]);
    }

    let x0 = (min_x.floor() as isize).clamp(0, w.saturating_sub(1) as isize) as usize;
    let x1 = (max_x.ceil() as isize).clamp(0, w.saturating_sub(1) as isize) as usize;
    let y0 = (min_y.floor() as isize).clamp(0, h.saturating_sub(1) as isize) as usize;
    let y1 = (max_y.ceil() as isize).clamp(0, h.saturating_sub(1) as isize) as usize;

    let mut sum = 0.0f64;
    let mut count = 0u64;
    for y in y0..=y1 {
        let py = y as f32 + 0.5;
        for x in x0..=x1 {
            let px = x as f32 + 0.5;
            if point_in_convex_quad(px, py, quad) {
                sum += f64::from(prob_map[[y, x]]);
                count += 1;
            }
        }
    }

    if count == 0 {
        // Fallback: evaluate at quad vertices and center.
        let mut fallback_sum = 0.0f64;
        for p in quad {
            let xi = (p[0].round() as isize).clamp(0, w.saturating_sub(1) as isize) as usize;
            let yi = (p[1].round() as isize).clamp(0, h.saturating_sub(1) as isize) as usize;
            fallback_sum += f64::from(prob_map[[yi, xi]]);
        }
        return (fallback_sum / 4.0) as f32;
    }

    (sum / count as f64) as f32
}

fn point_in_convex_quad(px: f32, py: f32, q: &[[f32; 2]; 4]) -> bool {
    let mut pos = false;
    let mut neg = false;
    for i in 0..4 {
        let a = q[i];
        let b = q[(i + 1) % 4];
        let cross = (b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0]);
        if cross > 1e-5 {
            pos = true;
        } else if cross < -1e-5 {
            neg = true;
        }
        if pos && neg {
            return false;
        }
    }
    true
}

/// Expands a clockwise rectangle/quad outward by DBNet Vatti offset `d = area * unclip_ratio / perimeter`.
fn unclip_quad(quad: &[[f32; 2]; 4], unclip_ratio: f32) -> [[f32; 2]; 4] {
    let area = polygon_area(quad);
    let perimeter = polygon_perimeter(quad);
    if area <= 1e-4 || perimeter <= 1e-4 || unclip_ratio <= 0.0 {
        return *quad;
    }
    let distance = area * unclip_ratio / perimeter;

    // For an oriented rectangle, moving each corner along the two adjacent outward edge normals
    // yields an exact offset rectangle without self-intersections.
    let cx = (quad[0][0] + quad[1][0] + quad[2][0] + quad[3][0]) * 0.25;
    let cy = (quad[0][1] + quad[1][1] + quad[2][1] + quad[3][1]) * 0.25;

    let mut edge_normals = [[0.0f32; 2]; 4];
    for i in 0..4 {
        let a = quad[i];
        let b = quad[(i + 1) % 4];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        let mut nx = dy / len;
        let mut ny = -dx / len;
        // Orient normal outward from the quad center.
        let mx = (a[0] + b[0]) * 0.5 - cx;
        let my = (a[1] + b[1]) * 0.5 - cy;
        if nx * mx + ny * my < 0.0 {
            nx = -nx;
            ny = -ny;
        }
        edge_normals[i] = [nx, ny];
    }

    let mut out = [[0.0f32; 2]; 4];
    for i in 0..4 {
        let prev_n = edge_normals[(i + 3) % 4];
        let curr_n = edge_normals[i];
        out[i] = [
            quad[i][0] + (prev_n[0] + curr_n[0]) * distance,
            quad[i][1] + (prev_n[1] + curr_n[1]) * distance,
        ];
    }
    out
}

fn polygon_area(q: &[[f32; 2]; 4]) -> f32 {
    let mut s = 0.0f32;
    for i in 0..4 {
        let a = q[i];
        let b = q[(i + 1) % 4];
        s += a[0] * b[1] - b[0] * a[1];
    }
    (s * 0.5).abs()
}

fn polygon_perimeter(q: &[[f32; 2]; 4]) -> f32 {
    let mut p = 0.0f32;
    for i in 0..4 {
        p += dist(q[i], q[(i + 1) % 4]);
    }
    p
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Orders 4 corner points clockwise starting from top-left: `[tl, tr, br, bl]`.
pub fn order_quad_clockwise(mut pts: [[f32; 2]; 4]) -> [[f32; 2]; 4] {
    pts.sort_by(|a, b| {
        a[0].partial_cmp(&b[0])
            .unwrap_or(Ordering::Equal)
            .then_with(|| a[1].partial_cmp(&b[1]).unwrap_or(Ordering::Equal))
    });

    let (tl, bl) = if pts[0][1] <= pts[1][1] {
        (pts[0], pts[1])
    } else {
        (pts[1], pts[0])
    };
    let (tr, br) = if pts[2][1] <= pts[3][1] {
        (pts[2], pts[3])
    } else {
        (pts[3], pts[2])
    };

    [tl, tr, br, bl]
}

/// Sorts detected text boxes in natural top-to-bottom, left-to-right reading order.
pub fn sort_boxes_reading_order(boxes: &mut [TextBox]) {
    boxes.sort_by(|a, b| {
        a.points[0][1]
            .partial_cmp(&b.points[0][1])
            .unwrap_or(Ordering::Equal)
            .then_with(|| {
                a.points[0][0]
                    .partial_cmp(&b.points[0][0])
                    .unwrap_or(Ordering::Equal)
            })
    });

    // Standard PaddleOCR line-band pass: swap adjacent boxes that share nearly identical `y`.
    for i in 0..boxes.len().saturating_sub(1) {
        let mut j = i;
        loop {
            let dy = (boxes[j + 1].points[0][1] - boxes[j].points[0][1]).abs();
            if dy < 10.0 && boxes[j + 1].points[0][0] < boxes[j].points[0][0] {
                boxes.swap(j, j + 1);
                if j == 0 {
                    break;
                }
                j -= 1;
            } else {
                break;
            }
        }
    }
}

/// Extracts and perspective-rectifies a text box crop from `img`.
///
/// If the rectified crop is predominantly vertical (`height / width >= 1.5`), rotates it 90°
/// counterclockwise to match PP-OCRv4's horizontal text expectation.
pub fn crop_text_box(img: &RgbImage, pts: &[[f32; 2]; 4]) -> Option<RgbImage> {
    let crop_w = dist(pts[0], pts[1]).max(dist(pts[3], pts[2])).round() as u32;
    let crop_h = dist(pts[0], pts[3]).max(dist(pts[1], pts[2])).round() as u32;

    if crop_w < 2 || crop_h < 2 {
        return None;
    }

    let from = [
        (pts[0][0], pts[0][1]),
        (pts[1][0], pts[1][1]),
        (pts[2][0], pts[2][1]),
        (pts[3][0], pts[3][1]),
    ];
    let to = [
        (0.0f32, 0.0f32),
        (crop_w as f32, 0.0f32),
        (crop_w as f32, crop_h as f32),
        (0.0f32, crop_h as f32),
    ];

    let cropped = if let Some(proj) = Projection::from_control_points(from, to) {
        let mut out = RgbImage::new(crop_w, crop_h);
        warp_into(
            img,
            &proj,
            Interpolation::Bilinear,
            Rgb([255, 255, 255]),
            &mut out,
        );
        out
    } else {
        // Fallback to clamped axis-aligned crop when projection is numerically singular.
        let (img_w, img_h) = img.dimensions();
        let min_x = pts
            .iter()
            .map(|p| p[0])
            .fold(f32::INFINITY, f32::min)
            .clamp(0.0, img_w.saturating_sub(1) as f32) as u32;
        let max_x = pts
            .iter()
            .map(|p| p[0])
            .fold(0.0f32, f32::max)
            .ceil()
            .clamp(1.0, img_w as f32) as u32;
        let min_y = pts
            .iter()
            .map(|p| p[1])
            .fold(f32::INFINITY, f32::min)
            .clamp(0.0, img_h.saturating_sub(1) as f32) as u32;
        let max_y = pts
            .iter()
            .map(|p| p[1])
            .fold(0.0f32, f32::max)
            .ceil()
            .clamp(1.0, img_h as f32) as u32;
        let w = max_x.saturating_sub(min_x);
        let h = max_y.saturating_sub(min_y);
        if w < 2 || h < 2 {
            return None;
        }
        imageops::crop_imm(img, min_x, min_y, w, h).to_image()
    };

    if cropped.height() as f32 / cropped.width().max(1) as f32 >= 1.5 {
        Some(imageops::rotate270(&cropped))
    } else {
        Some(cropped)
    }
}

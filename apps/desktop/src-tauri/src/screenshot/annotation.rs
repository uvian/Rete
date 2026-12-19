//! Annotation data model, Undo/Redo stack (`Ctrl+Z` / `Ctrl+Y`), and `tiny-skia` + GDI renderer
//! for all 5 office screenshot tools:
//! 1. Rectangle (`Rect`)
//! 2. Tapered Arrow (`Arrow`)
//! 3. Auto-incrementing Number Badge (`NumberBadge`: 1, 2, 3...)
//! 4. Text Annotation (`Text`: GDI ClearType/AA Chinese font + selectable size & color)
//! 5. Mosaic (`Mosaic`: Pixelate blocks OR Box Blur brush)

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform,
};

use super::geometry::ScreenRect;
use super::text_gdi::{TextColor, draw_text_onto_pixmap};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotationTool {
    Rect,
    Arrow,
    Number,
    Text,
    Mosaic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MosaicMode {
    Pixelate,
    Blur,
}

pub const STROKE_WIDTH_MIN_DP: f32 = 1.0;
pub const STROKE_WIDTH_MAX_DP: f32 = 20.0;
pub const MOSAIC_RADIUS_MIN_DP: f32 = 6.0;
pub const MOSAIC_RADIUS_MAX_DP: f32 = 80.0;
pub const MOSAIC_BLOCK_MIN_DP: u32 = 4;
pub const MOSAIC_BLOCK_MAX_DP: u32 = 44;
pub const BADGE_RADIUS_MIN_DP: f32 = 8.0;
pub const BADGE_RADIUS_MAX_DP: f32 = 36.0;
pub const FONT_SIZE_MIN_DP: f32 = 12.0;
pub const FONT_SIZE_MAX_DP: f32 = 72.0;
pub const WHEEL_DELTA_STEP: i32 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizePreset {
    Small,
    Medium,
    Large,
}

impl SizePreset {
    pub const fn stroke_width_dp(self) -> f32 {
        match self {
            SizePreset::Small => 2.2,
            SizePreset::Medium => 3.6,
            SizePreset::Large => 5.6,
        }
    }

    pub const fn badge_radius_dp(self) -> f32 {
        match self {
            SizePreset::Small => 11.0,
            SizePreset::Medium => 14.0,
            SizePreset::Large => 18.0,
        }
    }

    pub const fn font_size_dp(self) -> f32 {
        match self {
            SizePreset::Small => 16.0,
            SizePreset::Medium => 22.0,
            SizePreset::Large => 32.0,
        }
    }

    pub const fn mosaic_brush_radius_dp(self) -> f32 {
        match self {
            SizePreset::Small => 10.0,
            SizePreset::Medium => 18.0,
            SizePreset::Large => 28.0,
        }
    }
}

fn round_tenth(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

fn format_dp_number(v: f32) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{}", v.round() as i32)
    } else {
        format!("{v:.1}")
    }
}

/// Computes the proportional mosaic block / blur granularity in logical pixels (`4 ..= 44`)
/// from a continuous mosaic brush radius (`6.0 ..= 80.0`).
pub fn mosaic_block_size_dp_for_radius(radius_dp: f32) -> u32 {
    let clamped = radius_dp.clamp(MOSAIC_RADIUS_MIN_DP, MOSAIC_RADIUS_MAX_DP);
    let t = (clamped - MOSAIC_RADIUS_MIN_DP) / (MOSAIC_RADIUS_MAX_DP - MOSAIC_RADIUS_MIN_DP);
    let mapped =
        MOSAIC_BLOCK_MIN_DP as f32 + t * (MOSAIC_BLOCK_MAX_DP - MOSAIC_BLOCK_MIN_DP) as f32;
    (mapped.round() as u32).clamp(MOSAIC_BLOCK_MIN_DP, MOSAIC_BLOCK_MAX_DP)
}

/// Continuous per-tool logical-pixel (`dp`) sizing state for Snipaste-style wheel adjustment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolSizeState {
    pub stroke_width_dp: f32,
    pub mosaic_brush_radius_dp: f32,
    pub badge_radius_dp: f32,
    pub font_size_dp: f32,
}

impl Default for ToolSizeState {
    fn default() -> Self {
        Self {
            stroke_width_dp: SizePreset::Medium.stroke_width_dp(),
            mosaic_brush_radius_dp: SizePreset::Medium.mosaic_brush_radius_dp(),
            badge_radius_dp: SizePreset::Medium.badge_radius_dp(),
            font_size_dp: SizePreset::Medium.font_size_dp(),
        }
    }
}

impl ToolSizeState {
    pub fn stroke_width(&self, dpi_scale: f32) -> f32 {
        self.stroke_width_dp * dpi_scale
    }

    pub fn mosaic_brush_radius(&self, dpi_scale: f32) -> f32 {
        self.mosaic_brush_radius_dp * dpi_scale
    }

    pub fn mosaic_block_size_dp(&self) -> u32 {
        mosaic_block_size_dp_for_radius(self.mosaic_brush_radius_dp)
    }

    pub fn mosaic_block_size(&self, dpi_scale: f32) -> u32 {
        let max_px = (MOSAIC_BLOCK_MAX_DP as f32 * dpi_scale.max(1.0)).round();
        ((self.mosaic_block_size_dp() as f32) * dpi_scale)
            .round()
            .clamp(4.0, max_px) as u32
    }

    pub fn badge_radius(&self, dpi_scale: f32) -> f32 {
        self.badge_radius_dp * dpi_scale
    }

    pub fn font_size(&self, dpi_scale: f32) -> f32 {
        self.font_size_dp * dpi_scale
    }

    /// Snaps the given tool's size to the recommended logical pixel value for `preset`.
    pub fn apply_preset(&mut self, tool: AnnotationTool, preset: SizePreset) {
        match tool {
            AnnotationTool::Rect | AnnotationTool::Arrow => {
                self.stroke_width_dp = preset.stroke_width_dp();
            }
            AnnotationTool::Mosaic => {
                self.mosaic_brush_radius_dp = preset.mosaic_brush_radius_dp();
            }
            AnnotationTool::Number => {
                self.badge_radius_dp = preset.badge_radius_dp();
            }
            AnnotationTool::Text => {
                self.font_size_dp = preset.font_size_dp();
            }
        }
    }

    /// Returns the quick-preset (`S / M / L`) closest to the active tool's current continuous value,
    /// ensuring one sub-bar dot is always highlighted cleanly without dead states.
    pub fn nearest_preset(&self, tool: AnnotationTool) -> SizePreset {
        let (val, s, m, l) = match tool {
            AnnotationTool::Rect | AnnotationTool::Arrow => (
                self.stroke_width_dp,
                SizePreset::Small.stroke_width_dp(),
                SizePreset::Medium.stroke_width_dp(),
                SizePreset::Large.stroke_width_dp(),
            ),
            AnnotationTool::Mosaic => (
                self.mosaic_brush_radius_dp,
                SizePreset::Small.mosaic_brush_radius_dp(),
                SizePreset::Medium.mosaic_brush_radius_dp(),
                SizePreset::Large.mosaic_brush_radius_dp(),
            ),
            AnnotationTool::Number => (
                self.badge_radius_dp,
                SizePreset::Small.badge_radius_dp(),
                SizePreset::Medium.badge_radius_dp(),
                SizePreset::Large.badge_radius_dp(),
            ),
            AnnotationTool::Text => (
                self.font_size_dp,
                SizePreset::Small.font_size_dp(),
                SizePreset::Medium.font_size_dp(),
                SizePreset::Large.font_size_dp(),
            ),
        };
        let ds = (val - s).abs();
        let dm = (val - m).abs();
        let dl = (val - l).abs();
        if ds <= dm && ds <= dl {
            SizePreset::Small
        } else if dm <= dl {
            SizePreset::Medium
        } else {
            SizePreset::Large
        }
    }

    /// Smoothly steps the active tool's continuous size by `steps` wheel detents (positive = larger,
    /// negative = smaller), clamping strictly inside each tool's ergonomic range.
    /// Returns `true` if the stored size changed.
    pub fn step_by(&mut self, tool: AnnotationTool, steps: i32) -> bool {
        if steps == 0 {
            return false;
        }
        match tool {
            AnnotationTool::Rect | AnnotationTool::Arrow => {
                let prev = self.stroke_width_dp;
                let mut cur = prev;
                let count = steps.unsigned_abs();
                if steps > 0 {
                    for _ in 0..count {
                        let inc = if cur >= 8.0 { 1.0 } else { 0.5 };
                        cur = round_tenth(
                            (cur + inc).clamp(STROKE_WIDTH_MIN_DP, STROKE_WIDTH_MAX_DP),
                        );
                    }
                } else {
                    for _ in 0..count {
                        let dec = if cur > 8.0 { 1.0 } else { 0.5 };
                        cur = round_tenth(
                            (cur - dec).clamp(STROKE_WIDTH_MIN_DP, STROKE_WIDTH_MAX_DP),
                        );
                    }
                }
                self.stroke_width_dp = cur;
                (cur - prev).abs() > 1e-4
            }
            AnnotationTool::Mosaic => {
                let prev = self.mosaic_brush_radius_dp;
                let next = round_tenth(
                    (prev + (steps as f32) * 3.0).clamp(MOSAIC_RADIUS_MIN_DP, MOSAIC_RADIUS_MAX_DP),
                );
                self.mosaic_brush_radius_dp = next;
                (next - prev).abs() > 1e-4
            }
            AnnotationTool::Number => {
                let prev = self.badge_radius_dp;
                let next = round_tenth(
                    (prev + (steps as f32) * 1.5).clamp(BADGE_RADIUS_MIN_DP, BADGE_RADIUS_MAX_DP),
                );
                self.badge_radius_dp = next;
                (next - prev).abs() > 1e-4
            }
            AnnotationTool::Text => {
                let prev = self.font_size_dp;
                let next = round_tenth(
                    (prev + (steps as f32) * 2.0).clamp(FONT_SIZE_MIN_DP, FONT_SIZE_MAX_DP),
                );
                self.font_size_dp = next;
                (next - prev).abs() > 1e-4
            }
        }
    }

    /// Compact numeric badge label shown next to `S / M / L` dots in the style sub-bar.
    pub fn compact_value_label(&self, tool: AnnotationTool) -> String {
        match tool {
            AnnotationTool::Rect | AnnotationTool::Arrow => {
                format!("{}px", format_dp_number(self.stroke_width_dp))
            }
            AnnotationTool::Mosaic => {
                format!("{}px", format_dp_number(self.mosaic_brush_radius_dp))
            }
            AnnotationTool::Number => {
                format!("{}px", format_dp_number(self.badge_radius_dp))
            }
            AnnotationTool::Text => {
                format!("{}px", format_dp_number(self.font_size_dp))
            }
        }
    }

    /// Floating HUD capsule text shown near the cursor while scrolling the wheel.
    pub fn hud_label(&self, tool: AnnotationTool) -> String {
        match tool {
            AnnotationTool::Rect | AnnotationTool::Arrow => {
                format!("线宽 {} px", format_dp_number(self.stroke_width_dp))
            }
            AnnotationTool::Mosaic => {
                format!(
                    "马赛克 {} px",
                    format_dp_number(self.mosaic_brush_radius_dp)
                )
            }
            AnnotationTool::Number => {
                format!("序号 {} px", format_dp_number(self.badge_radius_dp))
            }
            AnnotationTool::Text => {
                format!("字号 {} px", format_dp_number(self.font_size_dp))
            }
        }
    }
}

/// Accumulates fractional Win32 `WM_MOUSEWHEEL` deltas from high-precision touchpads (`< 120`)
/// while emitting immediate integer detents for standard mouse wheels (`±120`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WheelAccumulator {
    remainder: i32,
}

impl WheelAccumulator {
    pub const fn new() -> Self {
        Self { remainder: 0 }
    }

    pub fn reset(&mut self) {
        self.remainder = 0;
    }

    pub fn push_delta(&mut self, delta: i16) -> i32 {
        if delta == 0 {
            return 0;
        }
        let d = i32::from(delta);
        if (self.remainder > 0 && d < 0) || (self.remainder < 0 && d > 0) {
            self.remainder = 0;
        }
        self.remainder = self.remainder.saturating_add(d);
        let steps = self.remainder / WHEEL_DELTA_STEP;
        self.remainder %= WHEEL_DELTA_STEP;
        steps
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbaColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl RgbaColor {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub fn to_skia(self) -> Color {
        Color::from_rgba8(self.r, self.g, self.b, self.a)
    }

    pub fn to_text_color(self) -> TextColor {
        TextColor {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a,
        }
    }

    /// Returns Win32 `COLORREF` (`0x00BBGGRR`) for styling native Win32 inline text EDIT controls.
    #[cfg(target_os = "windows")]
    pub fn to_win32_colorref(self) -> u32 {
        u32::from(self.r) | (u32::from(self.g) << 8) | (u32::from(self.b) << 16)
    }

    pub fn is_very_light(self) -> bool {
        let luma =
            0.299 * f32::from(self.r) + 0.587 * f32::from(self.g) + 0.114 * f32::from(self.b);
        luma > 210.0
    }
}

/// Curated office-grade high-contrast annotation palette (7 swatches).
pub const ANNOTATION_PALETTE: [RgbaColor; 7] = [
    RgbaColor::rgb(229, 57, 53),   // Coral Red (default, Snipaste classic)
    RgbaColor::rgb(245, 158, 11),  // Amber Orange
    RgbaColor::rgb(16, 185, 129),  // Emerald Green
    RgbaColor::rgb(51, 112, 255),  // Limes Indigo Blue
    RgbaColor::rgb(124, 58, 237),  // Violet
    RgbaColor::rgb(30, 41, 59),    // Slate Charcoal
    RgbaColor::rgb(255, 255, 255), // Pure White
];

#[derive(Debug, Clone, PartialEq)]
pub enum Annotation {
    Rect {
        rect: ScreenRect,
        color: RgbaColor,
        stroke_width: f32,
    },
    Arrow {
        start: (f32, f32),
        end: (f32, f32),
        color: RgbaColor,
        stroke_width: f32,
    },
    NumberBadge {
        center: (f32, f32),
        number: u32,
        color: RgbaColor,
        radius: f32,
    },
    Text {
        origin: (f32, f32),
        content: String,
        color: RgbaColor,
        font_size: f32,
    },
    Mosaic {
        mode: MosaicMode,
        brush_radius: f32,
        block_size: u32,
        points: Vec<(f32, f32)>,
    },
}

/// Deterministic Undo/Redo history stack for screenshot annotations.
#[derive(Debug, Default, Clone)]
pub struct AnnotationHistory {
    items: Vec<Annotation>,
    redo_stack: Vec<Annotation>,
}

impl AnnotationHistory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, ann: Annotation) {
        self.items.push(ann);
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> Option<Annotation> {
        let item = self.items.pop()?;
        self.redo_stack.push(item.clone());
        Some(item)
    }

    pub fn redo(&mut self) -> Option<Annotation> {
        let item = self.redo_stack.pop()?;
        self.items.push(item.clone());
        Some(item)
    }

    pub fn can_undo(&self) -> bool {
        !self.items.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn items(&self) -> &[Annotation] {
        &self.items
    }

    pub fn items_mut(&mut self) -> &mut [Annotation] {
        &mut self.items
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.redo_stack.clear();
    }

    /// Computes the next auto-incrementing badge number (`1, 2, 3...`).
    /// Undoing badge #3 automatically makes the next placed badge #3 again.
    pub fn next_badge_number(&self) -> u32 {
        self.items
            .iter()
            .filter_map(|a| match a {
                Annotation::NumberBadge { number, .. } => Some(*number),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    /// Hit-tests an existing number badge (topmost first) so the user can reposition badges by dragging.
    pub fn hit_test_badge(&self, x: f32, y: f32) -> Option<usize> {
        for (idx, ann) in self.items.iter().enumerate().rev() {
            if let Annotation::NumberBadge { center, radius, .. } = ann {
                let dx = x - center.0;
                let dy = y - center.1;
                if dx * dx + dy * dy <= (radius + 4.0) * (radius + 4.0) {
                    return Some(idx);
                }
            }
        }
        None
    }
}

/// Computes the 7 vertices of a Snipaste-style tapered filled arrow from `start` to `end`.
/// Returns `None` when the vector length is too short (< 4px).
pub fn build_tapered_arrow_polygon(
    start: (f32, f32),
    end: (f32, f32),
    stroke_width: f32,
) -> Option<[(f32, f32); 7]> {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 4.0 {
        return None;
    }

    let ux = dx / len;
    let uy = dy / len;
    // Perpendicular unit vector
    let px = -uy;
    let py = ux;

    let head_len = (stroke_width * 4.6).clamp(12.0, len * 0.55);
    let head_half_w = (stroke_width * 2.3).clamp(6.0, 26.0);
    let neck_half_w = (stroke_width * 0.72).clamp(1.6, 8.0);
    let tail_half_w = (stroke_width * 0.25).clamp(0.8, 3.0);

    let neck_dist = (len - head_len * 0.82).max(0.0);
    let wing_dist = (len - head_len).max(0.0);

    let nx = start.0 + ux * neck_dist;
    let ny = start.1 + uy * neck_dist;
    let wx = start.0 + ux * wing_dist;
    let wy = start.1 + uy * wing_dist;

    Some([
        (start.0 + px * tail_half_w, start.1 + py * tail_half_w),
        (nx + px * neck_half_w, ny + py * neck_half_w),
        (wx + px * head_half_w, wy + py * head_half_w),
        end,
        (wx - px * head_half_w, wy - py * head_half_w),
        (nx - px * neck_half_w, ny - py * neck_half_w),
        (start.0 - px * tail_half_w, start.1 - py * tail_half_w),
    ])
}

/// Renders a single annotation onto `pixmap` where `(origin_x, origin_y)` is the virtual desktop
/// coordinate of `pixmap`'s pixel `(0, 0)`.
///
/// `clip_rect` (in virtual desktop coords) optionally restricts rendering to the active selection.
pub fn render_annotation(
    pixmap: &mut Pixmap,
    ann: &Annotation,
    origin_x: i32,
    origin_y: i32,
    clip_rect: Option<ScreenRect>,
) {
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let clip_local = clip_rect
        .map(|r| r.offset_by(-origin_x, -origin_y))
        .unwrap_or(ScreenRect::new(0, 0, pw, ph))
        .clamp_to(ScreenRect::new(0, 0, pw, ph));
    if clip_local.is_empty() {
        return;
    }

    match ann {
        Annotation::Mosaic {
            mode,
            brush_radius,
            block_size,
            points,
        } => {
            apply_mosaic_stroke(
                pixmap,
                *mode,
                *brush_radius,
                *block_size,
                points,
                origin_x,
                origin_y,
                clip_local,
            );
        }
        Annotation::Rect {
            rect,
            color,
            stroke_width,
        } => {
            let local = rect.offset_by(-origin_x, -origin_y);
            if local.width() < 2 || local.height() < 2 {
                return;
            }
            let Some(path) = super::icons::build_rounded_rect_path(
                local.left as f32 + 0.5,
                local.top as f32 + 0.5,
                (local.width() as f32 - 1.0).max(1.0),
                (local.height() as f32 - 1.0).max(1.0),
                2.0,
            ) else {
                return;
            };
            let mut paint = Paint::default();
            paint.set_color(color.to_skia());
            paint.anti_alias = true;
            let stroke = Stroke {
                width: stroke_width.max(1.0),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
        Annotation::Arrow {
            start,
            end,
            color,
            stroke_width,
        } => {
            let s = (start.0 - origin_x as f32, start.1 - origin_y as f32);
            let e = (end.0 - origin_x as f32, end.1 - origin_y as f32);
            let Some(pts) = build_tapered_arrow_polygon(s, e, *stroke_width) else {
                return;
            };
            let mut pb = PathBuilder::new();
            pb.move_to(pts[0].0, pts[0].1);
            for p in &pts[1..] {
                pb.line_to(p.0, p.1);
            }
            pb.close();
            if let Some(path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color(color.to_skia());
                paint.anti_alias = true;
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
        Annotation::NumberBadge {
            center,
            number,
            color,
            radius,
        } => {
            let cx = center.0 - origin_x as f32;
            let cy = center.1 - origin_y as f32;
            let r = radius.max(8.0);

            // Soft drop shadow
            if let Some(shadow) = circle_path(cx, cy + 1.5, r + 1.5) {
                let mut sp = Paint::default();
                sp.set_color(Color::from_rgba8(15, 23, 42, 72));
                sp.anti_alias = true;
                pixmap.fill_path(&shadow, &sp, FillRule::Winding, Transform::identity(), None);
            }

            // Crisp white outer ring for contrast on dark or busy backgrounds
            if let Some(ring) = circle_path(cx, cy, r + 1.6) {
                let mut rp = Paint::default();
                rp.set_color(Color::WHITE);
                rp.anti_alias = true;
                pixmap.fill_path(&ring, &rp, FillRule::Winding, Transform::identity(), None);
            }

            // Solid badge fill
            if let Some(fill) = circle_path(cx, cy, r) {
                let mut fp = Paint::default();
                fp.set_color(color.to_skia());
                fp.anti_alias = true;
                pixmap.fill_path(&fill, &fp, FillRule::Winding, Transform::identity(), None);
            }

            // Centered bold numeral
            let label = number.to_string();
            let font_px = if *number >= 10 {
                (r * 1.15).round() as i32
            } else {
                (r * 1.32).round() as i32
            };
            let text_color = if color.is_very_light() {
                TextColor {
                    r: 15,
                    g: 23,
                    b: 42,
                    a: 255,
                }
            } else {
                TextColor::WHITE
            };
            let box_size = (r * 2.0).round() as i32;
            draw_text_onto_pixmap(
                pixmap,
                &label,
                (cx - r).round() as i32,
                (cy - r).round() as i32,
                font_px.max(10),
                true,
                text_color,
                None,
                Some((box_size, box_size)),
            );
        }
        Annotation::Text {
            origin,
            content,
            color,
            font_size,
        } => {
            if content.trim().is_empty() {
                return;
            }
            let x = (origin.0 - origin_x as f32).round() as i32;
            let y = (origin.1 - origin_y as f32).round() as i32;
            let fpx = font_size.round().clamp(12.0, 288.0) as i32;
            let max_w = (clip_local.right - x - 4).max(60);

            // Subtle dark shadow behind very light text so white annotations stay legible.
            if color.is_very_light() {
                draw_text_onto_pixmap(
                    pixmap,
                    content,
                    x + 1,
                    y + 1,
                    fpx,
                    false,
                    TextColor {
                        r: 15,
                        g: 23,
                        b: 42,
                        a: 185,
                    },
                    Some(max_w),
                    None,
                );
            }
            draw_text_onto_pixmap(
                pixmap,
                content,
                x,
                y,
                fpx,
                false,
                color.to_text_color(),
                Some(max_w),
                None,
            );
        }
    }
}

fn circle_path(cx: f32, cy: f32, r: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, r);
    pb.finish()
}

/// Applies either Pixelate (block-averaged squares) or Box Blur along the stroke polyline,
/// strictly bounded to `clip_local`.
#[allow(clippy::too_many_arguments)]
fn apply_mosaic_stroke(
    pixmap: &mut Pixmap,
    mode: MosaicMode,
    brush_radius: f32,
    block_size: u32,
    points: &[(f32, f32)],
    origin_x: i32,
    origin_y: i32,
    clip_local: ScreenRect,
) {
    if points.is_empty() {
        return;
    }

    let r = brush_radius.max(3.0);
    let r_sq = r * r;
    let bs = block_size.max(4) as i32;

    // Compute local bounding box of the stroke.
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for &(vx, vy) in points {
        let lx = vx - origin_x as f32;
        let ly = vy - origin_y as f32;
        min_x = min_x.min(lx - r);
        min_y = min_y.min(ly - r);
        max_x = max_x.max(lx + r);
        max_y = max_y.max(ly + r);
    }

    let x0 = (min_x.floor() as i32).max(clip_local.left);
    let y0 = (min_y.floor() as i32).max(clip_local.top);
    let x1 = (max_x.ceil() as i32).min(clip_local.right);
    let y1 = (max_y.ceil() as i32).min(clip_local.bottom);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let local_pts: Vec<(f32, f32)> = points
        .iter()
        .map(|&(vx, vy)| (vx - origin_x as f32, vy - origin_y as f32))
        .collect();

    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;

    match mode {
        MosaicMode::Pixelate => {
            let bx_start = (x0 / bs) * bs;
            let by_start = (y0 / bs) * bs;
            let data = pixmap.data_mut();

            let mut by = by_start;
            while by < y1 {
                let mut bx = bx_start;
                while bx < x1 {
                    let cx = bx as f32 + bs as f32 * 0.5;
                    let cy = by as f32 + bs as f32 * 0.5;
                    if point_near_polyline(cx, cy, &local_pts, r_sq) {
                        let rx0 = bx.max(clip_local.left);
                        let ry0 = by.max(clip_local.top);
                        let rx1 = (bx + bs).min(clip_local.right);
                        let ry1 = (by + bs).min(clip_local.bottom);
                        if rx0 < rx1 && ry0 < ry1 {
                            let mut sum_r = 0u64;
                            let mut sum_g = 0u64;
                            let mut sum_b = 0u64;
                            let mut sum_a = 0u64;
                            let mut count = 0u64;
                            for py in ry0..ry1 {
                                let row = (py * pw) as usize;
                                for px in rx0..rx1 {
                                    let idx = (row + px as usize) * 4;
                                    sum_r += u64::from(data[idx]);
                                    sum_g += u64::from(data[idx + 1]);
                                    sum_b += u64::from(data[idx + 2]);
                                    sum_a += u64::from(data[idx + 3]);
                                    count += 1;
                                }
                            }
                            if let Some(avg_r) = sum_r.checked_div(count) {
                                let avg_r = avg_r as u8;
                                let avg_g = sum_g.checked_div(count).unwrap_or(0) as u8;
                                let avg_b = sum_b.checked_div(count).unwrap_or(0) as u8;
                                let avg_a = sum_a.checked_div(count).unwrap_or(255) as u8;
                                for py in ry0..ry1 {
                                    let row = (py * pw) as usize;
                                    for px in rx0..rx1 {
                                        let idx = (row + px as usize) * 4;
                                        data[idx] = avg_r;
                                        data[idx + 1] = avg_g;
                                        data[idx + 2] = avg_b;
                                        data[idx + 3] = avg_a;
                                    }
                                }
                            }
                        }
                    }
                    bx += bs;
                }
                by += bs;
            }
        }
        MosaicMode::Blur => {
            // Fast 2-pass separable box blur over the stroke ROI, masked smoothly to brush coverage.
            let blur_r = (bs / 2).clamp(3, 24);
            let pad_x0 = (x0 - blur_r).max(0);
            let pad_y0 = (y0 - blur_r).max(0);
            let pad_x1 = (x1 + blur_r).min(pw);
            let pad_y1 = (y1 + blur_r).min(ph);
            let roi_w = (pad_x1 - pad_x0) as usize;
            let roi_h = (pad_y1 - pad_y0) as usize;
            if roi_w == 0 || roi_h == 0 {
                return;
            }

            let src_full = pixmap.data();
            let mut roi = vec![0u8; roi_w * roi_h * 4];
            for ry in 0..roi_h {
                let sy = (pad_y0 as usize) + ry;
                let src_off = (sy * (pw as usize) + (pad_x0 as usize)) * 4;
                let dst_off = ry * roi_w * 4;
                roi[dst_off..dst_off + roi_w * 4]
                    .copy_from_slice(&src_full[src_off..src_off + roi_w * 4]);
            }

            // Two passes of separable box blur approximate a smooth Gaussian blur very closely.
            let mut tmp = vec![0u8; roi.len()];
            for _ in 0..2 {
                box_blur_h(&roi, &mut tmp, roi_w, roi_h, blur_r as usize);
                box_blur_v(&tmp, &mut roi, roi_w, roi_h, blur_r as usize);
            }

            let dst_full = pixmap.data_mut();
            for py in y0..y1 {
                let ry = (py - pad_y0) as usize;
                for px in x0..x1 {
                    if point_near_polyline(px as f32 + 0.5, py as f32 + 0.5, &local_pts, r_sq) {
                        let rx = (px - pad_x0) as usize;
                        let s_idx = (ry * roi_w + rx) * 4;
                        let d_idx = ((py as usize) * (pw as usize) + (px as usize)) * 4;
                        dst_full[d_idx..d_idx + 4].copy_from_slice(&roi[s_idx..s_idx + 4]);
                    }
                }
            }
        }
    }
}

fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    let win = (radius * 2 + 1) as u32;
    for y in 0..h {
        let row = y * w * 4;
        let mut sr = 0u32;
        let mut sg = 0u32;
        let mut sb = 0u32;
        let mut sa = 0u32;
        for dx in -(radius as isize)..=(radius as isize) {
            let sx = dx.clamp(0, (w - 1) as isize) as usize;
            let idx = row + sx * 4;
            sr += u32::from(src[idx]);
            sg += u32::from(src[idx + 1]);
            sb += u32::from(src[idx + 2]);
            sa += u32::from(src[idx + 3]);
        }
        for x in 0..w {
            let out = row + x * 4;
            dst[out] = (sr / win) as u8;
            dst[out + 1] = (sg / win) as u8;
            dst[out + 2] = (sb / win) as u8;
            dst[out + 3] = (sa / win) as u8;

            let left = (x as isize - radius as isize).clamp(0, (w - 1) as isize) as usize;
            let right = (x as isize + radius as isize + 1).clamp(0, (w - 1) as isize) as usize;
            let l_idx = row + left * 4;
            let r_idx = row + right * 4;
            sr = sr + u32::from(src[r_idx]) - u32::from(src[l_idx]);
            sg = sg + u32::from(src[r_idx + 1]) - u32::from(src[l_idx + 1]);
            sb = sb + u32::from(src[r_idx + 2]) - u32::from(src[l_idx + 2]);
            sa = sa + u32::from(src[r_idx + 3]) - u32::from(src[l_idx + 3]);
        }
    }
}

fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    let win = (radius * 2 + 1) as u32;
    let stride = w * 4;
    for x in 0..w {
        let col = x * 4;
        let mut sr = 0u32;
        let mut sg = 0u32;
        let mut sb = 0u32;
        let mut sa = 0u32;
        for dy in -(radius as isize)..=(radius as isize) {
            let sy = dy.clamp(0, (h - 1) as isize) as usize;
            let idx = sy * stride + col;
            sr += u32::from(src[idx]);
            sg += u32::from(src[idx + 1]);
            sb += u32::from(src[idx + 2]);
            sa += u32::from(src[idx + 3]);
        }
        for y in 0..h {
            let out = y * stride + col;
            dst[out] = (sr / win) as u8;
            dst[out + 1] = (sg / win) as u8;
            dst[out + 2] = (sb / win) as u8;
            dst[out + 3] = (sa / win) as u8;

            let top = (y as isize - radius as isize).clamp(0, (h - 1) as isize) as usize;
            let bot = (y as isize + radius as isize + 1).clamp(0, (h - 1) as isize) as usize;
            let t_idx = top * stride + col;
            let b_idx = bot * stride + col;
            sr = sr + u32::from(src[b_idx]) - u32::from(src[t_idx]);
            sg = sg + u32::from(src[b_idx + 1]) - u32::from(src[t_idx + 1]);
            sb = sb + u32::from(src[b_idx + 2]) - u32::from(src[t_idx + 2]);
            sa = sa + u32::from(src[b_idx + 3]) - u32::from(src[t_idx + 3]);
        }
    }
}

/// Checks if point `(px, py)` lies within squared distance `r_sq` of any segment in `pts`.
fn point_near_polyline(px: f32, py: f32, pts: &[(f32, f32)], r_sq: f32) -> bool {
    if pts.len() == 1 {
        let dx = px - pts[0].0;
        let dy = py - pts[0].1;
        return dx * dx + dy * dy <= r_sq;
    }
    for win in pts.windows(2) {
        let (ax, ay) = win[0];
        let (bx, by) = win[1];
        let abx = bx - ax;
        let aby = by - ay;
        let ab_len_sq = abx * abx + aby * aby;
        let dist_sq = if ab_len_sq <= 1e-4 {
            let dx = px - ax;
            let dy = py - ay;
            dx * dx + dy * dy
        } else {
            let t = (((px - ax) * abx + (py - ay) * aby) / ab_len_sq).clamp(0.0, 1.0);
            let cx = ax + t * abx;
            let cy = ay + t * aby;
            let dx = px - cx;
            let dy = py - cy;
            dx * dx + dy * dy
        };
        if dist_sq <= r_sq {
            return true;
        }
    }
    false
}

/// Exports the cropped selection region with all committed annotations rendered cleanly into
/// straight RGBA8 bytes `(rgba, width, height)`.
pub fn render_final_cropped_rgba(
    desktop_base_pixmap: &Pixmap,
    desktop_origin_x: i32,
    desktop_origin_y: i32,
    selection: ScreenRect,
    annotations: &[Annotation],
) -> Result<(Vec<u8>, u32, u32), String> {
    let local = selection.offset_by(-desktop_origin_x, -desktop_origin_y);
    let bounds = ScreenRect::new(
        0,
        0,
        desktop_base_pixmap.width() as i32,
        desktop_base_pixmap.height() as i32,
    );
    let clamped = local.clamp_to(bounds);
    if clamped.is_empty() {
        return Err("选区为空，无法导出截图".to_string());
    }

    let w = clamped.width() as u32;
    let h = clamped.height() as u32;
    let mut out = Pixmap::new(w, h).ok_or_else(|| "创建截图导出画布失败".to_string())?;

    // Copy crisp base pixels from captured virtual desktop.
    {
        let src_w = desktop_base_pixmap.width() as usize;
        let src = desktop_base_pixmap.data();
        let dst = out.data_mut();
        let row_bytes = (w as usize) * 4;
        for y in 0..h as usize {
            let sy = (clamped.top as usize) + y;
            let sx = clamped.left as usize;
            let s_off = (sy * src_w + sx) * 4;
            let d_off = y * row_bytes;
            dst[d_off..d_off + row_bytes].copy_from_slice(&src[s_off..s_off + row_bytes]);
        }
    }

    // Apply all annotations in exact stack order, offset to selection's virtual origin.
    let sel_origin_x = desktop_origin_x + clamped.left;
    let sel_origin_y = desktop_origin_y + clamped.top;
    for ann in annotations {
        render_annotation(&mut out, ann, sel_origin_x, sel_origin_y, None);
    }

    // Convert premultiplied RGBA -> straight RGBA8 (base desktop is opaque so alpha=255).
    let mut rgba = Vec::with_capacity(out.data().len());
    for px in out.data().as_chunks::<4>().0 {
        let a = px[3];
        if a == 255 {
            rgba.extend_from_slice(px);
        } else if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            let af = u32::from(a);
            rgba.push(((u32::from(px[0]) * 255) / af).min(255) as u8);
            rgba.push(((u32::from(px[1]) * 255) / af).min(255) as u8);
            rgba.push(((u32::from(px[2]) * 255) / af).min(255) as u8);
            rgba.push(a);
        }
    }

    Ok((rgba, w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_stack_and_auto_incrementing_badge_numbers() {
        let mut hist = AnnotationHistory::new();
        assert!(!hist.can_undo());
        assert!(!hist.can_redo());
        assert_eq!(hist.next_badge_number(), 1);

        hist.push(Annotation::NumberBadge {
            center: (50.0, 50.0),
            number: hist.next_badge_number(),
            color: ANNOTATION_PALETTE[0],
            radius: 14.0,
        });
        assert_eq!(hist.next_badge_number(), 2);

        hist.push(Annotation::NumberBadge {
            center: (120.0, 80.0),
            number: hist.next_badge_number(),
            color: ANNOTATION_PALETTE[0],
            radius: 14.0,
        });
        assert_eq!(hist.next_badge_number(), 3);
        assert_eq!(hist.hit_test_badge(122.0, 78.0), Some(1));

        // Undo badge #2 -> next badge returns to #2, redo is available.
        let undone = hist.undo().expect("undo badge 2");
        assert!(matches!(undone, Annotation::NumberBadge { number: 2, .. }));
        assert_eq!(hist.next_badge_number(), 2);
        assert!(hist.can_redo());

        // Redo restores badge #2 -> next badge becomes #3 again.
        let redone = hist.redo().expect("redo badge 2");
        assert!(matches!(redone, Annotation::NumberBadge { number: 2, .. }));
        assert_eq!(hist.next_badge_number(), 3);
        assert!(!hist.can_redo());

        // Undo then push a new Rect -> clears redo stack.
        hist.undo();
        assert!(hist.can_redo());
        hist.push(Annotation::Rect {
            rect: ScreenRect::new(10, 10, 100, 80),
            color: ANNOTATION_PALETTE[3],
            stroke_width: 3.0,
        });
        assert!(!hist.can_redo());
        assert_eq!(hist.items().len(), 2);
    }

    #[test]
    fn tapered_arrow_polygon_geometry_matches_tip_and_rejects_degenerate_lines() {
        assert!(build_tapered_arrow_polygon((10.0, 10.0), (11.0, 11.0), 3.0).is_none());

        let pts = build_tapered_arrow_polygon((0.0, 0.0), (100.0, 0.0), 4.0)
            .expect("valid horizontal arrow");
        // Tip vertex is exact end point (100, 0).
        assert!((pts[3].0 - 100.0).abs() < 1e-3);
        assert!((pts[3].1 - 0.0).abs() < 1e-3);
        // Barb wings are symmetric across Y=0 and wider than neck.
        assert!((pts[2].1 + pts[4].1).abs() < 1e-3);
        assert!(pts[2].1.abs() > pts[1].1.abs());
        assert!(pts[1].1.abs() > pts[0].1.abs());
    }

    #[test]
    fn render_crop_applies_mosaic_pixelate_blur_rect_and_arrow() {
        // Create 64x64 checkerboard base pixmap (alternating black and white pixels).
        let mut base = Pixmap::new(64, 64).expect("base pixmap");
        for y in 0..64 {
            for x in 0..64 {
                let idx = (y * 64 + x) * 4;
                let v = if (x + y) % 2 == 0 { 255u8 } else { 0u8 };
                base.data_mut()[idx..idx + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }

        let anns = vec![
            // Pixelate mosaic in upper-left quadrant averages 0 and 255 -> ~127 gray.
            Annotation::Mosaic {
                mode: MosaicMode::Pixelate,
                brush_radius: 12.0,
                block_size: 8,
                points: vec![(16.0, 16.0)],
            },
            // Blur mosaic in lower-left quadrant also averages checkerboard -> ~127 gray.
            Annotation::Mosaic {
                mode: MosaicMode::Blur,
                brush_radius: 10.0,
                block_size: 8,
                points: vec![(16.0, 48.0)],
            },
            // Red rectangle in right half.
            Annotation::Rect {
                rect: ScreenRect::new(36, 10, 58, 30),
                color: RgbaColor::rgb(229, 57, 53),
                stroke_width: 3.0,
            },
            // Blue arrow in lower-right.
            Annotation::Arrow {
                start: (36.0, 54.0),
                end: (58.0, 40.0),
                color: RgbaColor::rgb(51, 112, 255),
                stroke_width: 3.0,
            },
        ];

        let (rgba, w, h) =
            render_final_cropped_rgba(&base, 0, 0, ScreenRect::new(0, 0, 64, 64), &anns)
                .expect("render crop");
        assert_eq!((w, h), (64, 64));

        // Center of pixelate mosaic at (16, 16) should be averaged gray (~127), not 0 or 255.
        let p_idx = (16 * 64 + 16) * 4;
        assert!(
            (110..=145).contains(&rgba[p_idx]),
            "expected pixelated gray around 127, got {}",
            rgba[p_idx]
        );

        // Center of blur mosaic at (16, 48) should also be blurred gray (~127).
        let b_idx = (48 * 64 + 16) * 4;
        assert!(
            (110..=145).contains(&rgba[b_idx]),
            "expected blurred gray around 127, got {}",
            rgba[b_idx]
        );

        // Top edge of red rectangle at (46, 10) should be strongly reddish.
        let r_idx = (10 * 64 + 46) * 4;
        assert!(
            rgba[r_idx] > 180 && rgba[r_idx + 1] < 100,
            "expected red stroke pixel, got {:?}",
            &rgba[r_idx..r_idx + 4]
        );
    }

    #[test]
    fn tool_size_state_continuous_steps_and_boundary_clamping() {
        let mut sizes = ToolSizeState::default();
        assert!((sizes.stroke_width_dp - 3.6).abs() < 1e-4);
        assert!((sizes.mosaic_brush_radius_dp - 18.0).abs() < 1e-4);
        assert!((sizes.badge_radius_dp - 14.0).abs() < 1e-4);
        assert!((sizes.font_size_dp - 22.0).abs() < 1e-4);

        // Rect / Arrow stroke: +0.5 below 8.0, +1.0 at/above 8.0, clamped to 1.0..=20.0.
        sizes.stroke_width_dp = 7.0;
        assert!(sizes.step_by(AnnotationTool::Rect, 1));
        assert!((sizes.stroke_width_dp - 7.5).abs() < 1e-4);
        assert!(sizes.step_by(AnnotationTool::Arrow, 1));
        assert!((sizes.stroke_width_dp - 8.0).abs() < 1e-4);
        assert!(sizes.step_by(AnnotationTool::Rect, 1));
        assert!((sizes.stroke_width_dp - 9.0).abs() < 1e-4);
        // Symmetric stepping back down across 8.0.
        assert!(sizes.step_by(AnnotationTool::Rect, -1));
        assert!((sizes.stroke_width_dp - 8.0).abs() < 1e-4);
        assert!(sizes.step_by(AnnotationTool::Rect, -1));
        assert!((sizes.stroke_width_dp - 7.5).abs() < 1e-4);

        // Boundary clamps on all 4 tool dimensions.
        sizes.step_by(AnnotationTool::Rect, 100);
        assert!((sizes.stroke_width_dp - STROKE_WIDTH_MAX_DP).abs() < 1e-4);
        assert!(!sizes.step_by(AnnotationTool::Rect, 1));
        sizes.step_by(AnnotationTool::Rect, -100);
        assert!((sizes.stroke_width_dp - STROKE_WIDTH_MIN_DP).abs() < 1e-4);
        assert!(!sizes.step_by(AnnotationTool::Rect, -1));

        sizes.step_by(AnnotationTool::Mosaic, 50);
        assert!((sizes.mosaic_brush_radius_dp - MOSAIC_RADIUS_MAX_DP).abs() < 1e-4);
        sizes.step_by(AnnotationTool::Mosaic, -50);
        assert!((sizes.mosaic_brush_radius_dp - MOSAIC_RADIUS_MIN_DP).abs() < 1e-4);

        sizes.step_by(AnnotationTool::Number, 50);
        assert!((sizes.badge_radius_dp - BADGE_RADIUS_MAX_DP).abs() < 1e-4);
        sizes.step_by(AnnotationTool::Number, -50);
        assert!((sizes.badge_radius_dp - BADGE_RADIUS_MIN_DP).abs() < 1e-4);

        sizes.step_by(AnnotationTool::Text, 50);
        assert!((sizes.font_size_dp - FONT_SIZE_MAX_DP).abs() < 1e-4);
        sizes.step_by(AnnotationTool::Text, -50);
        assert!((sizes.font_size_dp - FONT_SIZE_MIN_DP).abs() < 1e-4);
    }

    #[test]
    fn wheel_accumulator_handles_standard_detents_touchpad_fractions_and_reversals() {
        let mut acc = WheelAccumulator::new();
        // Standard mouse wheel ±120 emits immediately.
        assert_eq!(acc.push_delta(120), 1);
        assert_eq!(acc.push_delta(-120), -1);
        assert_eq!(acc.push_delta(240), 2);
        assert_eq!(acc.push_delta(0), 0);

        // High-precision touchpad fractional deltas accumulate without jumping or stalling.
        for _ in 0..5 {
            assert_eq!(acc.push_delta(20), 0);
        }
        assert_eq!(acc.push_delta(20), 1);
        assert_eq!(acc.push_delta(30), 0);
        assert_eq!(acc.push_delta(100), 1); // 30 + 100 = 130 -> 1 step, remainder 10

        // Reversing direction clears partial remainder so reversal feels instant.
        assert_eq!(acc.push_delta(-120), -1);
        acc.reset();
        assert_eq!(acc.push_delta(-60), 0);
        assert_eq!(acc.push_delta(-60), -1);
    }

    #[test]
    fn preset_sync_and_mosaic_block_size_linkage() {
        let mut sizes = ToolSizeState::default();
        for tool in [
            AnnotationTool::Rect,
            AnnotationTool::Arrow,
            AnnotationTool::Mosaic,
            AnnotationTool::Number,
            AnnotationTool::Text,
        ] {
            for preset in [SizePreset::Small, SizePreset::Medium, SizePreset::Large] {
                sizes.apply_preset(tool, preset);
                assert_eq!(sizes.nearest_preset(tool), preset);
            }
        }

        // Intermediate continuous values always map cleanly to the nearest preset.
        sizes.stroke_width_dp = 1.5;
        assert_eq!(
            sizes.nearest_preset(AnnotationTool::Rect),
            SizePreset::Small
        );
        sizes.stroke_width_dp = 3.5;
        assert_eq!(
            sizes.nearest_preset(AnnotationTool::Rect),
            SizePreset::Medium
        );
        sizes.stroke_width_dp = 12.0;
        assert_eq!(
            sizes.nearest_preset(AnnotationTool::Rect),
            SizePreset::Large
        );

        // Mosaic block size scales monotonically across 4..=44 as radius varies across 6..=80.
        let mut prev_block = 0u32;
        for r in (6..=80).step_by(2) {
            sizes.mosaic_brush_radius_dp = r as f32;
            let block = sizes.mosaic_block_size_dp();
            assert!((MOSAIC_BLOCK_MIN_DP..=MOSAIC_BLOCK_MAX_DP).contains(&block));
            assert!(
                block >= prev_block,
                "mosaic block size should be monotonic: r={r}, prev={prev_block}, block={block}"
            );
            prev_block = block;
        }
        sizes.mosaic_brush_radius_dp = MOSAIC_RADIUS_MIN_DP;
        assert_eq!(sizes.mosaic_block_size_dp(), MOSAIC_BLOCK_MIN_DP);
        sizes.mosaic_brush_radius_dp = MOSAIC_RADIUS_MAX_DP;
        assert_eq!(sizes.mosaic_block_size_dp(), MOSAIC_BLOCK_MAX_DP);

        // Formatted labels stay clean and human-readable.
        sizes.stroke_width_dp = 4.5;
        assert_eq!(sizes.compact_value_label(AnnotationTool::Rect), "4.5px");
        assert_eq!(sizes.hud_label(AnnotationTool::Rect), "线宽 4.5 px");
        sizes.stroke_width_dp = 4.0;
        assert_eq!(sizes.compact_value_label(AnnotationTool::Rect), "4px");
        sizes.mosaic_brush_radius_dp = 27.0;
        assert_eq!(sizes.hud_label(AnnotationTool::Mosaic), "马赛克 27 px");
        sizes.font_size_dp = 28.0;
        assert_eq!(sizes.hud_label(AnnotationTool::Text), "字号 28 px");
        sizes.badge_radius_dp = 16.0;
        assert_eq!(sizes.hud_label(AnnotationTool::Number), "序号 16 px");
    }
}

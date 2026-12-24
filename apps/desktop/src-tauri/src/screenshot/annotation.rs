//! Annotation data model, Undo/Redo stack (`Ctrl+Z` / `Ctrl+Y`), and `tiny-skia` + GDI renderer
//! for all 7 Snipaste-class screenshot tools:
//! 1. Shape (`Shape`: Rectangle / Ellipse, Outline / Filled)
//! 2. Tapered Arrow (`Arrow`)
//! 3. Freehand Pen (`Pen`: Normal solid ink / semi-transparent Highlighter)
//! 4. Auto-incrementing Number Badge (`NumberBadge`: 1, 2, 3...)
//! 5. Mosaic (`Mosaic`: Pixelate blocks OR Box Blur brush with adjustable strength)
//! 6. Text Annotation (`Text`: GDI ClearType/AA Chinese font + Bold / Italic / Outline + size & color)
//! 7. Dual-Mode Eraser (`Eraser`: first-class brush restoration stroke OR whole-object deletion)

use std::time::{Duration, Instant};

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform,
};

use super::geometry::{ResizeHandle, ScreenRect, hit_test_resize_handle};
use super::text_draft::WrappedTextLayout;
use super::text_gdi::{
    MAX_FONT_SIZE_PX, PaintQuality, TextColor, draw_edit_text_onto_pixmap_styled,
    draw_edit_text_scaled_preview_onto_pixmap, draw_text_onto_pixmap,
    measure_font_line_height_styled, measure_line_char_offsets_styled,
    measure_text_edit_control_styled,
};

/// Source glyph metadata used by `PaintQuality::Transform` to scale an already-cached mask
/// during interactive `TextCorner` dragging with zero GDI re-rasterization and zero outline re-dilation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextTransformHint {
    pub orig_font_size: f32,
    pub orig_max_width: Option<i32>,
}

/// Shared horizontal wrap-width cap and inline EDIT padding constants ensuring live editing
/// and committed `Annotation::Text` rendering wrap identically with zero layout jump on commit.
pub const TEXT_EDIT_EDGE_PAD_PX: i32 = 4;
pub const TEXT_EDIT_MARGIN_X_PX: i32 = 6;
pub const TEXT_EDIT_PAD_Y_PX: i32 = 4;
pub const TEXT_MIN_WRAP_WIDTH_PX: i32 = 60;
pub const TEXT_MAX_WRAP_WIDTH_PX: i32 = 480;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotationTool {
    Shape,
    Arrow,
    Pen,
    Number,
    Mosaic,
    Text,
    Eraser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    Rect,
    Ellipse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeStyle {
    Outline,
    Filled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PenKind {
    Normal,
    Highlighter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EraserMode {
    /// Restores clean captured base pixels along a circular brush stroke (undoable via Undo/Redo).
    Brush,
    /// Click or swipe over any existing vector/mosaic annotation to remove it whole (undoable).
    Object,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MosaicMode {
    Pixelate,
    Blur,
}

pub const STROKE_WIDTH_MIN_DP: f32 = 1.0;
pub const STROKE_WIDTH_MAX_DP: f32 = 20.0;
pub const PEN_WIDTH_MIN_DP: f32 = 1.0;
pub const PEN_WIDTH_MAX_DP: f32 = 24.0;
pub const HIGHLIGHTER_WIDTH_MIN_DP: f32 = 6.0;
pub const HIGHLIGHTER_WIDTH_MAX_DP: f32 = 48.0;
pub const ERASER_RADIUS_MIN_DP: f32 = 4.0;
pub const ERASER_RADIUS_MAX_DP: f32 = 80.0;
pub const MOSAIC_RADIUS_MIN_DP: f32 = 6.0;
pub const MOSAIC_RADIUS_MAX_DP: f32 = 80.0;
pub const MOSAIC_STRENGTH_MIN: f32 = 0.1;
pub const MOSAIC_STRENGTH_MAX: f32 = 1.0;
pub const MOSAIC_BLOCK_MIN_DP: u32 = 4;
pub const MOSAIC_BLOCK_MAX_DP: u32 = 40;
pub const BADGE_RADIUS_MIN_DP: f32 = 8.0;
pub const BADGE_RADIUS_MAX_DP: f32 = 36.0;
pub const FONT_SIZE_MIN_DP: f32 = 12.0;
pub const FONT_SIZE_MAX_DP: f32 = 72.0;
pub const TEXT_FONT_SIZE_PRESETS: [f32; 11] = [
    12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 36.0, 48.0, 64.0, 72.0,
];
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

    pub const fn pen_width_dp(self) -> f32 {
        match self {
            SizePreset::Small => 2.0,
            SizePreset::Medium => 3.5,
            SizePreset::Large => 6.0,
        }
    }

    pub const fn highlighter_width_dp(self) -> f32 {
        match self {
            SizePreset::Small => 10.0,
            SizePreset::Medium => 16.0,
            SizePreset::Large => 26.0,
        }
    }

    pub const fn eraser_radius_dp(self) -> f32 {
        match self {
            SizePreset::Small => 8.0,
            SizePreset::Medium => 16.0,
            SizePreset::Large => 30.0,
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

/// Maps normalized mosaic strength (`0.1 ..= 1.0`) linearly to logical pixel block/blur size (`4 ..= 40`).
pub fn mosaic_block_size_dp_for_strength(strength: f32) -> u32 {
    let safe = if strength.is_finite() { strength } else { 0.5 };
    let clamped = safe.clamp(MOSAIC_STRENGTH_MIN, MOSAIC_STRENGTH_MAX);
    let t = (clamped - MOSAIC_STRENGTH_MIN) / (MOSAIC_STRENGTH_MAX - MOSAIC_STRENGTH_MIN);
    let mapped =
        MOSAIC_BLOCK_MIN_DP as f32 + t * (MOSAIC_BLOCK_MAX_DP - MOSAIC_BLOCK_MIN_DP) as f32;
    (mapped.round() as u32).clamp(MOSAIC_BLOCK_MIN_DP, MOSAIC_BLOCK_MAX_DP)
}

/// Formats normalized mosaic strength (`0.1 ..= 1.0`) as a crisp percentage readout (`10% ..= 100%`).
pub fn mosaic_strength_pct(strength: f32) -> u32 {
    let safe = if strength.is_finite() { strength } else { 0.5 };
    (safe.clamp(MOSAIC_STRENGTH_MIN, MOSAIC_STRENGTH_MAX) * 100.0).round() as u32
}

/// Continuous per-tool logical-pixel (`dp`) sizing state for Snipaste-style wheel adjustment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolSizeState {
    pub stroke_width_dp: f32,
    pub pen_width_dp: f32,
    pub highlighter_width_dp: f32,
    pub eraser_radius_dp: f32,
    pub mosaic_brush_radius_dp: f32,
    pub mosaic_strength: f32,
    pub badge_radius_dp: f32,
    pub font_size_dp: f32,
}

impl Default for ToolSizeState {
    fn default() -> Self {
        Self {
            stroke_width_dp: SizePreset::Medium.stroke_width_dp(),
            pen_width_dp: SizePreset::Medium.pen_width_dp(),
            highlighter_width_dp: SizePreset::Medium.highlighter_width_dp(),
            eraser_radius_dp: SizePreset::Medium.eraser_radius_dp(),
            mosaic_brush_radius_dp: SizePreset::Medium.mosaic_brush_radius_dp(),
            mosaic_strength: 0.45,
            badge_radius_dp: SizePreset::Medium.badge_radius_dp(),
            font_size_dp: SizePreset::Medium.font_size_dp(),
        }
    }
}

impl ToolSizeState {
    pub fn stroke_width(&self, dpi_scale: f32) -> f32 {
        self.stroke_width_dp * dpi_scale
    }

    pub fn pen_width(&self, kind: PenKind, dpi_scale: f32) -> f32 {
        let dp = match kind {
            PenKind::Normal => self.pen_width_dp,
            PenKind::Highlighter => self.highlighter_width_dp,
        };
        dp * dpi_scale
    }

    pub fn eraser_radius(&self, dpi_scale: f32) -> f32 {
        self.eraser_radius_dp * dpi_scale
    }

    pub fn mosaic_brush_radius(&self, dpi_scale: f32) -> f32 {
        self.mosaic_brush_radius_dp * dpi_scale
    }

    pub fn mosaic_block_size_dp(&self) -> u32 {
        mosaic_block_size_dp_for_strength(self.mosaic_strength)
    }

    pub fn mosaic_block_size(&self, dpi_scale: f32) -> u32 {
        let max_px = (MOSAIC_BLOCK_MAX_DP as f32 * dpi_scale.max(1.0)).round();
        ((self.mosaic_block_size_dp() as f32) * dpi_scale)
            .round()
            .clamp(4.0, max_px) as u32
    }

    pub fn set_mosaic_strength_from_ratio(&mut self, ratio: f32) {
        let r = if ratio.is_finite() {
            ratio.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let s = MOSAIC_STRENGTH_MIN + r * (MOSAIC_STRENGTH_MAX - MOSAIC_STRENGTH_MIN);
        self.mosaic_strength = (s * 100.0).round() / 100.0;
    }

    pub fn mosaic_strength_ratio(&self) -> f32 {
        ((self.mosaic_strength - MOSAIC_STRENGTH_MIN) / (MOSAIC_STRENGTH_MAX - MOSAIC_STRENGTH_MIN))
            .clamp(0.0, 1.0)
    }

    pub fn badge_radius(&self, dpi_scale: f32) -> f32 {
        self.badge_radius_dp * dpi_scale
    }

    pub fn font_size(&self, dpi_scale: f32) -> f32 {
        self.font_size_dp * dpi_scale
    }

    /// Snaps the given tool's size to the recommended logical pixel value for `preset`.
    pub fn apply_preset(&mut self, tool: AnnotationTool, pen_kind: PenKind, preset: SizePreset) {
        match tool {
            AnnotationTool::Shape | AnnotationTool::Arrow => {
                self.stroke_width_dp = preset.stroke_width_dp();
            }
            AnnotationTool::Pen => match pen_kind {
                PenKind::Normal => self.pen_width_dp = preset.pen_width_dp(),
                PenKind::Highlighter => {
                    self.highlighter_width_dp = preset.highlighter_width_dp();
                }
            },
            AnnotationTool::Eraser => {
                self.eraser_radius_dp = preset.eraser_radius_dp();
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

    /// Returns the quick-preset (`S / M / L`) closest to the active tool's current continuous value.
    pub fn nearest_preset(&self, tool: AnnotationTool, pen_kind: PenKind) -> SizePreset {
        let (val, s, m, l) = match tool {
            AnnotationTool::Shape | AnnotationTool::Arrow => (
                self.stroke_width_dp,
                SizePreset::Small.stroke_width_dp(),
                SizePreset::Medium.stroke_width_dp(),
                SizePreset::Large.stroke_width_dp(),
            ),
            AnnotationTool::Pen => match pen_kind {
                PenKind::Normal => (
                    self.pen_width_dp,
                    SizePreset::Small.pen_width_dp(),
                    SizePreset::Medium.pen_width_dp(),
                    SizePreset::Large.pen_width_dp(),
                ),
                PenKind::Highlighter => (
                    self.highlighter_width_dp,
                    SizePreset::Small.highlighter_width_dp(),
                    SizePreset::Medium.highlighter_width_dp(),
                    SizePreset::Large.highlighter_width_dp(),
                ),
            },
            AnnotationTool::Eraser => (
                self.eraser_radius_dp,
                SizePreset::Small.eraser_radius_dp(),
                SizePreset::Medium.eraser_radius_dp(),
                SizePreset::Large.eraser_radius_dp(),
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
    pub fn step_by(&mut self, tool: AnnotationTool, pen_kind: PenKind, steps: i32) -> bool {
        if steps == 0 {
            return false;
        }
        match tool {
            AnnotationTool::Shape | AnnotationTool::Arrow => {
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
            AnnotationTool::Pen => match pen_kind {
                PenKind::Normal => {
                    let prev = self.pen_width_dp;
                    let mut cur = prev;
                    let count = steps.unsigned_abs();
                    if steps > 0 {
                        for _ in 0..count {
                            let inc = if cur >= 8.0 { 1.0 } else { 0.5 };
                            cur =
                                round_tenth((cur + inc).clamp(PEN_WIDTH_MIN_DP, PEN_WIDTH_MAX_DP));
                        }
                    } else {
                        for _ in 0..count {
                            let dec = if cur > 8.0 { 1.0 } else { 0.5 };
                            cur =
                                round_tenth((cur - dec).clamp(PEN_WIDTH_MIN_DP, PEN_WIDTH_MAX_DP));
                        }
                    }
                    self.pen_width_dp = cur;
                    (cur - prev).abs() > 1e-4
                }
                PenKind::Highlighter => {
                    let prev = self.highlighter_width_dp;
                    let next = round_tenth(
                        (prev + (steps as f32) * 2.0)
                            .clamp(HIGHLIGHTER_WIDTH_MIN_DP, HIGHLIGHTER_WIDTH_MAX_DP),
                    );
                    self.highlighter_width_dp = next;
                    (next - prev).abs() > 1e-4
                }
            },
            AnnotationTool::Eraser => {
                let prev = self.eraser_radius_dp;
                let next = round_tenth(
                    (prev + (steps as f32) * 3.0).clamp(ERASER_RADIUS_MIN_DP, ERASER_RADIUS_MAX_DP),
                );
                self.eraser_radius_dp = next;
                (next - prev).abs() > 1e-4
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
                let mut cur = prev.round();
                let count = steps.unsigned_abs();
                if steps > 0 {
                    for _ in 0..count {
                        let inc = if cur >= 24.0 { 4.0 } else { 2.0 };
                        cur = (cur + inc).round().clamp(FONT_SIZE_MIN_DP, FONT_SIZE_MAX_DP);
                    }
                } else {
                    for _ in 0..count {
                        let dec = if cur > 24.0 { 4.0 } else { 2.0 };
                        cur = (cur - dec).round().clamp(FONT_SIZE_MIN_DP, FONT_SIZE_MAX_DP);
                    }
                }
                self.font_size_dp = cur;
                (cur - prev).abs() > 1e-4
            }
        }
    }

    /// Compact numeric badge label shown in the style sub-bar.
    pub fn compact_value_label(&self, tool: AnnotationTool, pen_kind: PenKind) -> String {
        match tool {
            AnnotationTool::Shape | AnnotationTool::Arrow => {
                format!("{}px", format_dp_number(self.stroke_width_dp))
            }
            AnnotationTool::Pen => match pen_kind {
                PenKind::Normal => format!("{}px", format_dp_number(self.pen_width_dp)),
                PenKind::Highlighter => {
                    format!("{}px", format_dp_number(self.highlighter_width_dp))
                }
            },
            AnnotationTool::Eraser => {
                format!("{}px", format_dp_number(self.eraser_radius_dp))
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
    pub fn hud_label(&self, tool: AnnotationTool, pen_kind: PenKind) -> String {
        match tool {
            AnnotationTool::Shape | AnnotationTool::Arrow => {
                format!("线宽 {} px", format_dp_number(self.stroke_width_dp))
            }
            AnnotationTool::Pen => match pen_kind {
                PenKind::Normal => format!("画笔 {} px", format_dp_number(self.pen_width_dp)),
                PenKind::Highlighter => {
                    format!("荧光笔 {} px", format_dp_number(self.highlighter_width_dp))
                }
            },
            AnnotationTool::Eraser => {
                format!("橡皮擦 {} px", format_dp_number(self.eraser_radius_dp))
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

    pub fn is_very_light(self) -> bool {
        let luma =
            0.299 * f32::from(self.r) + 0.587 * f32::from(self.g) + 0.114 * f32::from(self.b);
        luma > 210.0
    }
}

/// Curated office-grade high-contrast annotation palette (9 swatches:
/// Red / Orange / Yellow / Green / Cyan / Rete Blue / Violet / Pure White / Slate Ink).
pub const ANNOTATION_PALETTE: [RgbaColor; 9] = [
    RgbaColor::rgb(229, 57, 53),   // Coral Red (default)
    RgbaColor::rgb(249, 115, 22),  // Sunset Orange
    RgbaColor::rgb(234, 179, 8),   // Amber Yellow
    RgbaColor::rgb(16, 185, 129),  // Emerald Green
    RgbaColor::rgb(6, 182, 212),   // Cyan
    RgbaColor::rgb(51, 112, 255),  // Rete Indigo Blue
    RgbaColor::rgb(124, 58, 237),  // Violet
    RgbaColor::rgb(255, 255, 255), // Pure White
    RgbaColor::rgb(15, 23, 42),    // Deep Slate Ink
];

/// Finds the palette index matching `color`, if any.
pub fn find_palette_index(color: RgbaColor) -> Option<usize> {
    ANNOTATION_PALETTE.iter().position(|&c| c == color)
}

/// Interactive secondary-editing handle on a selected vector annotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotationHandle {
    ArrowStart,
    ArrowEnd,
    Rect(ResizeHandle),
    TextCorner(ResizeHandle),
}

/// Category key for coalescing rapid consecutive edits (wheel sizing / arrow-key nudging)
/// into a single Undo snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryMergeKind {
    Move,
    StyleSize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HistoryMergeKey {
    index: usize,
    kind: HistoryMergeKind,
}

pub const MAX_UNDO_STEPS: usize = 100;
const HISTORY_MERGE_WINDOW: Duration = Duration::from_millis(600);

#[derive(Debug, Clone, PartialEq)]
pub enum Annotation {
    Shape {
        kind: ShapeKind,
        style: ShapeStyle,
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
    Pen {
        kind: PenKind,
        color: RgbaColor,
        stroke_width: f32,
        points: Vec<(f32, f32)>,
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
        bold: bool,
        italic: bool,
        outline: bool,
    },
    Mosaic {
        mode: MosaicMode,
        brush_radius: f32,
        block_size: u32,
        points: Vec<(f32, f32)>,
    },
    /// First-class smudge eraser stroke restoring pristine base capture pixels along its path.
    Eraser {
        brush_radius: f32,
        points: Vec<(f32, f32)>,
    },
}

impl Annotation {
    pub fn tool(&self) -> AnnotationTool {
        match self {
            Annotation::Shape { .. } => AnnotationTool::Shape,
            Annotation::Arrow { .. } => AnnotationTool::Arrow,
            Annotation::Pen { .. } => AnnotationTool::Pen,
            Annotation::NumberBadge { .. } => AnnotationTool::Number,
            Annotation::Text { .. } => AnnotationTool::Text,
            Annotation::Mosaic { .. } => AnnotationTool::Mosaic,
            Annotation::Eraser { .. } => AnnotationTool::Eraser,
        }
    }

    pub fn color(&self) -> Option<RgbaColor> {
        match self {
            Annotation::Shape { color, .. }
            | Annotation::Arrow { color, .. }
            | Annotation::Pen { color, .. }
            | Annotation::NumberBadge { color, .. }
            | Annotation::Text { color, .. } => Some(*color),
            Annotation::Mosaic { .. } | Annotation::Eraser { .. } => None,
        }
    }

    pub fn with_color(&self, next_color: RgbaColor) -> Annotation {
        let mut out = self.clone();
        match &mut out {
            Annotation::Shape { color, .. }
            | Annotation::Arrow { color, .. }
            | Annotation::Pen { color, .. }
            | Annotation::NumberBadge { color, .. }
            | Annotation::Text { color, .. } => {
                *color = next_color;
            }
            Annotation::Mosaic { .. } | Annotation::Eraser { .. } => {}
        }
        out
    }

    /// Translates the annotation by `(dx, dy)` in annotation coordinates.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        match self {
            Annotation::Shape { rect, .. } => {
                *rect = rect.offset_by(dx.round() as i32, dy.round() as i32);
            }
            Annotation::Arrow { start, end, .. } => {
                start.0 += dx;
                start.1 += dy;
                end.0 += dx;
                end.1 += dy;
            }
            Annotation::Pen { points, .. }
            | Annotation::Mosaic { points, .. }
            | Annotation::Eraser { points, .. } => {
                for p in points {
                    p.0 += dx;
                    p.1 += dy;
                }
            }
            Annotation::NumberBadge { center, .. } => {
                center.0 += dx;
                center.1 += dy;
            }
            Annotation::Text { origin, .. } => {
                origin.0 += dx;
                origin.1 += dy;
            }
        }
    }

    /// Translates the annotation while keeping it comfortably within `bounds` when provided.
    pub fn translate_clamped(&mut self, dx: f32, dy: f32, bounds: Option<ScreenRect>) {
        let Some(b) = bounds else {
            self.translate(dx, dy);
            return;
        };
        match self {
            Annotation::Shape { rect, .. } => {
                *rect = rect.move_clamped(dx.round() as i32, dy.round() as i32, b);
            }
            Annotation::Arrow { start, end, .. } => {
                let min_x = start.0.min(end.0);
                let max_x = start.0.max(end.0);
                let min_y = start.1.min(end.1);
                let max_y = start.1.max(end.1);
                let bl = b.left as f32;
                let br = b.right as f32;
                let bt = b.top as f32;
                let bb = b.bottom as f32;
                let lo_dx = bl - min_x;
                let hi_dx = (br - max_x).max(lo_dx);
                let lo_dy = bt - min_y;
                let hi_dy = (bb - max_y).max(lo_dy);
                let cdx = dx.clamp(lo_dx, hi_dx);
                let cdy = dy.clamp(lo_dy, hi_dy);
                start.0 += cdx;
                start.1 += cdy;
                end.0 += cdx;
                end.1 += cdy;
            }
            Annotation::Pen { points, .. } => {
                if let (Some(&(fx, fy)), _) = (points.first(), ()) {
                    let mut min_x = fx;
                    let mut max_x = fx;
                    let mut min_y = fy;
                    let mut max_y = fy;
                    for &(px, py) in points.iter() {
                        min_x = min_x.min(px);
                        max_x = max_x.max(px);
                        min_y = min_y.min(py);
                        max_y = max_y.max(py);
                    }
                    let lo_dx = b.left as f32 - min_x;
                    let hi_dx = (b.right as f32 - max_x).max(lo_dx);
                    let lo_dy = b.top as f32 - min_y;
                    let hi_dy = (b.bottom as f32 - max_y).max(lo_dy);
                    let cdx = dx.clamp(lo_dx, hi_dx);
                    let cdy = dy.clamp(lo_dy, hi_dy);
                    for p in points {
                        p.0 += cdx;
                        p.1 += cdy;
                    }
                }
            }
            Annotation::NumberBadge { center, .. } => {
                let bl = b.left as f32;
                let br = b.right.max(b.left) as f32;
                let bt = b.top as f32;
                let bb = b.bottom.max(b.top) as f32;
                center.0 = (center.0 + dx).clamp(bl, br);
                center.1 = (center.1 + dy).clamp(bt, bb);
            }
            Annotation::Text { origin, .. } => {
                let bl = b.left as f32;
                let br = b.right.saturating_sub(12).max(b.left) as f32;
                let bt = b.top as f32;
                let bb = b.bottom.saturating_sub(12).max(b.top) as f32;
                origin.0 = (origin.0 + dx).clamp(bl, br);
                origin.1 = (origin.1 + dy).clamp(bt, bb);
            }
            Annotation::Mosaic { points, .. } | Annotation::Eraser { points, .. } => {
                for p in points {
                    p.0 += dx;
                    p.1 += dy;
                }
            }
        }
    }
}

/// Operation-level snapshot Undo/Redo history stack (capped at [`MAX_UNDO_STEPS`] steps).
#[derive(Debug, Default, Clone)]
pub struct AnnotationHistory {
    items: Vec<Annotation>,
    undo_stack: Vec<Vec<Annotation>>,
    redo_stack: Vec<Vec<Annotation>>,
    merge_key: Option<HistoryMergeKey>,
    merge_time: Option<Instant>,
    /// Monotonically incremented whenever `items` changes (for offscreen cache invalidation).
    rev: u64,
    /// When only a single index has been mutated since `base_rev`, stores `(index, base_rev)`
    /// so an offscreen cache that excluded `index` can stay valid across drag/resize bursts.
    single_edit_streak: Option<(usize, u64)>,
}

fn diff_representative(before: &[Annotation], after: &[Annotation]) -> Option<Annotation> {
    if after.len() > before.len() {
        for (i, ann) in after.iter().enumerate() {
            if before.get(i) != Some(ann) {
                return Some(ann.clone());
            }
        }
        after.last().cloned()
    } else if before.len() > after.len() {
        for (i, ann) in before.iter().enumerate() {
            if after.get(i) != Some(ann) {
                return Some(ann.clone());
            }
        }
        before.last().cloned()
    } else {
        for (b, a) in before.iter().zip(after.iter()) {
            if b != a {
                return Some(a.clone());
            }
        }
        after.last().cloned().or_else(|| before.last().cloned())
    }
}

impl AnnotationHistory {
    pub fn new() -> Self {
        Self::default()
    }

    fn push_undo_frame(&mut self, frame: Vec<Annotation>) {
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(frame);
    }

    fn push_redo_frame(&mut self, frame: Vec<Annotation>) {
        if self.redo_stack.len() >= MAX_UNDO_STEPS {
            self.redo_stack.remove(0);
        }
        self.redo_stack.push(frame);
    }

    /// Returns a cloned snapshot of current annotations prior to an interactive edit.
    pub fn snapshot(&self) -> Vec<Annotation> {
        self.items.clone()
    }

    /// Breaks any active coalescing window so the next modification starts a fresh Undo step.
    pub fn break_merge(&mut self) {
        self.merge_key = None;
        self.merge_time = None;
    }

    /// Commits a transaction snapshot if and only if `before != self.items`.
    /// Prevents no-op clicks from creating empty Undo steps.
    pub fn commit_snapshot(&mut self, before: Vec<Annotation>) -> bool {
        if before == self.items {
            return false;
        }
        let changed_idx = find_single_changed_index(&before, &self.items);
        self.push_undo_frame(before);
        self.redo_stack.clear();
        self.break_merge();
        if let Some(idx) = changed_idx {
            self.record_single_edit(idx);
        } else {
            self.record_structural_change();
        }
        true
    }

    /// Commits a snapshot while coalescing consecutive modifications of the same `(index, kind)`
    /// within a short time window into a single Undo step.
    pub fn commit_snapshot_coalesced(
        &mut self,
        before: Vec<Annotation>,
        index: usize,
        kind: HistoryMergeKind,
    ) -> bool {
        self.commit_snapshot_coalesced_at(before, index, kind, Instant::now())
    }

    pub fn commit_snapshot_coalesced_at(
        &mut self,
        before: Vec<Annotation>,
        index: usize,
        kind: HistoryMergeKind,
        now: Instant,
    ) -> bool {
        if before == self.items {
            return false;
        }
        let changed_idx = find_single_changed_index(&before, &self.items);
        let key = HistoryMergeKey { index, kind };
        let can_merge = self.merge_key == Some(key)
            && self
                .merge_time
                .is_some_and(|t| now.saturating_duration_since(t) <= HISTORY_MERGE_WINDOW)
            && !self.undo_stack.is_empty();

        if can_merge {
            // If coalesced adjustments returned exactly to the pre-burst state, drop the dead step.
            if self.undo_stack.last() == Some(&self.items) {
                self.undo_stack.pop();
                self.break_merge();
            } else {
                self.merge_time = Some(now);
            }
        } else {
            self.push_undo_frame(before);
            self.redo_stack.clear();
            self.merge_key = Some(key);
            self.merge_time = Some(now);
        }
        if let Some(idx) = changed_idx {
            self.record_single_edit(idx);
        } else {
            self.record_structural_change();
        }
        true
    }

    fn record_structural_change(&mut self) {
        self.rev = self.rev.wrapping_add(1);
        self.single_edit_streak = None;
    }

    fn record_single_edit(&mut self, index: usize) {
        let prev_rev = self.rev;
        self.rev = self.rev.wrapping_add(1);
        self.single_edit_streak = match self.single_edit_streak {
            Some((prev_idx, base)) if prev_idx == index => Some((index, base)),
            _ => Some((index, prev_rev)),
        };
    }

    pub fn revision(&self) -> u64 {
        self.rev
    }

    pub fn single_edit_streak(&self) -> Option<(usize, u64)> {
        self.single_edit_streak
    }

    /// Updates a single annotation in place without recording an Undo snapshot (used during live
    /// dragging), while advancing the revision streak for exact cache coherence.
    pub fn set_item_unrecorded(&mut self, index: usize, next: Annotation) -> bool {
        let Some(slot) = self.items.get_mut(index) else {
            return false;
        };
        if *slot == next {
            return false;
        }
        *slot = next;
        self.record_single_edit(index);
        true
    }

    pub fn push(&mut self, ann: Annotation) {
        let before = self.items.clone();
        self.items.push(ann);
        let _ = self.commit_snapshot(before);
    }

    pub fn replace_at(&mut self, index: usize, next: Annotation) -> bool {
        if index >= self.items.len() || self.items[index] == next {
            return false;
        }
        let before = self.items.clone();
        self.items[index] = next;
        self.commit_snapshot(before)
    }

    pub fn replace_at_coalesced(
        &mut self,
        index: usize,
        next: Annotation,
        kind: HistoryMergeKind,
    ) -> bool {
        if index >= self.items.len() || self.items[index] == next {
            return false;
        }
        let before = self.items.clone();
        self.items[index] = next;
        self.commit_snapshot_coalesced(before, index, kind)
    }

    pub fn remove_at(&mut self, index: usize) -> Option<Annotation> {
        if index >= self.items.len() {
            return None;
        }
        let before = self.items.clone();
        let removed = self.items.remove(index);
        let _ = self.commit_snapshot(before);
        Some(removed)
    }

    /// Removes an annotation without pushing an Undo snapshot (used for swipe-erasing multiple
    /// items as a single coalesced transaction committed on mouse release).
    pub fn remove_at_unrecorded(&mut self, index: usize) -> Option<Annotation> {
        if index >= self.items.len() {
            return None;
        }
        let removed = self.items.remove(index);
        self.record_structural_change();
        Some(removed)
    }

    pub fn undo(&mut self) -> Option<Annotation> {
        let prev = self.undo_stack.pop()?;
        let old = std::mem::replace(&mut self.items, prev);
        let rep = diff_representative(&old, &self.items);
        self.push_redo_frame(old);
        self.break_merge();
        self.record_structural_change();
        rep
    }

    pub fn redo(&mut self) -> Option<Annotation> {
        let next = self.redo_stack.pop()?;
        let old = std::mem::replace(&mut self.items, next);
        let rep = diff_representative(&old, &self.items);
        self.push_undo_frame(old);
        self.break_merge();
        self.record_structural_change();
        rep
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn clear_redo(&mut self) {
        self.redo_stack.clear();
    }

    #[cfg(test)]
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    #[cfg(test)]
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    pub fn items(&self) -> &[Annotation] {
        &self.items
    }

    #[cfg(test)]
    pub fn items_mut(&mut self) -> &mut [Annotation] {
        &mut self.items
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.break_merge();
        self.record_structural_change();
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

fn find_single_changed_index(before: &[Annotation], after: &[Annotation]) -> Option<usize> {
    if before.len() != after.len() {
        return None;
    }
    let mut found = None;
    for (i, (b, a)) in before.iter().zip(after.iter()).enumerate() {
        if b != a {
            if found.is_some() {
                return None;
            }
            found = Some(i);
        }
    }
    found
}

/// Wraps `content` using the exact same `WrappedTextLayout` algorithm used by the live inline
/// canvas editor, returning `(explicitly_wrapped_text, width_px, height_px)` so edit mode and
/// committed `Annotation::Text` rendering match pixel-for-pixel with zero commit jump.
pub(crate) fn wrap_text_for_annotation(
    content: &str,
    fpx: i32,
    bold: bool,
    italic: bool,
    max_width: Option<i32>,
) -> (String, i32, i32) {
    if let Some(max_w) = max_width {
        let line_h = measure_font_line_height_styled(fpx, bold, italic);
        let layout = WrappedTextLayout::build(content, max_w, line_h, |seg| {
            measure_line_char_offsets_styled(seg, fpx, bold, italic)
                .into_iter()
                .map(|(_, x)| x)
                .collect()
        });
        let (mut tw, th) = layout.content_size();
        if italic && !content.is_empty() {
            tw = tw.saturating_add((fpx / 5).max(3));
        }
        (
            layout.wrapped_text(content),
            tw.max(1),
            th.max(line_h),
        )
    } else {
        let (tw, th) = measure_text_edit_control_styled(content, fpx, bold, italic, None);
        (content.to_string(), tw, th)
    }
}

/// Computes the padded bounding box of a `Text` annotation in annotation space using the shared
/// `WrappedTextLayout` metrics matching both the live canvas editor and committed rendering.
pub fn text_annotation_bounds(
    origin: (f32, f32),
    content: &str,
    font_size: f32,
    bold: bool,
    italic: bool,
    clip_max_width: Option<i32>,
) -> ScreenRect {
    let safe_fs = if font_size.is_finite() {
        font_size
    } else {
        22.0
    };
    let fpx = safe_fs
        .round()
        .clamp(FONT_SIZE_MIN_DP, MAX_FONT_SIZE_PX as f32) as i32;
    let (_, tw, th) = wrap_text_for_annotation(content, fpx, bold, italic, clip_max_width);
    let pad_x = TEXT_EDIT_MARGIN_X_PX;
    let pad_y = TEXT_EDIT_PAD_Y_PX;
    let x = origin.0.round() as i32;
    let y = origin.1.round() as i32;
    ScreenRect::new(
        x.saturating_sub(pad_x),
        y.saturating_sub(pad_y),
        x.saturating_add(tw.max(12)).saturating_add(pad_x),
        y.saturating_add(th.max(fpx)).saturating_add(pad_y),
    )
}

/// Shared text wrap-width calculation matching the live inline `EDIT` control's inner width
/// (`clip.right - edge_pad - margin_x - origin.x`), capped at `TEXT_MAX_WRAP_WIDTH_PX`.
pub fn text_max_width_for_clip(origin: (f32, f32), clip_rect: Option<ScreenRect>) -> Option<i32> {
    Some(
        clip_rect
            .map(|clip| {
                clip.right
                    .saturating_sub(TEXT_EDIT_EDGE_PAD_PX)
                    .saturating_sub(TEXT_EDIT_MARGIN_X_PX)
                    .saturating_sub(origin.0.round() as i32)
                    .max(TEXT_MIN_WRAP_WIDTH_PX)
            })
            .unwrap_or(TEXT_MAX_WRAP_WIDTH_PX)
            .min(TEXT_MAX_WRAP_WIDTH_PX),
    )
}

/// Snaps the vector from `anchor` to `moving` to the nearest 15° angle increment (used when holding `Shift`).
pub fn snap_arrow_angle_15(anchor: (f32, f32), moving: (f32, f32)) -> (f32, f32) {
    let dx = moving.0 - anchor.0;
    let dy = moving.1 - anchor.1;
    let len = (dx * dx + dy * dy).sqrt();
    if !len.is_finite() || len < 1e-3 {
        return moving;
    }
    let step = 15.0_f32.to_radians();
    let snapped = (dy.atan2(dx) / step).round() * step;
    (
        anchor.0 + len * snapped.cos(),
        anchor.1 + len * snapped.sin(),
    )
}

/// Resizes a `Rect` annotation with optional square aspect-ratio locking (`Shift`), clamped inside `bounds`.
pub fn resize_rect_annotation_with_handle(
    orig: ScreenRect,
    handle: ResizeHandle,
    x: i32,
    y: i32,
    bounds: ScreenRect,
    min_size: i32,
    keep_square: bool,
) -> ScreenRect {
    if !keep_square {
        return super::geometry::resize_rect_with_handle(orig, handle, x, y, bounds, min_size);
    }

    let min_s = min_size.max(4);
    let cx = x.clamp(bounds.left, bounds.right.max(bounds.left));
    let cy = y.clamp(bounds.top, bounds.bottom.max(bounds.top));

    let raw = match handle {
        ResizeHandle::NorthWest
        | ResizeHandle::NorthEast
        | ResizeHandle::SouthEast
        | ResizeHandle::SouthWest => {
            let (ax, ay) = match handle {
                ResizeHandle::NorthWest => (orig.right, orig.bottom),
                ResizeHandle::NorthEast => (orig.left, orig.bottom),
                ResizeHandle::SouthEast => (orig.left, orig.top),
                ResizeHandle::SouthWest => (orig.right, orig.top),
                _ => unreachable!(),
            };
            let dx = cx - ax;
            let dy = cy - ay;
            let dir_x = if dx >= 0 { 1 } else { -1 };
            let dir_y = if dy >= 0 { 1 } else { -1 };
            let max_dx = if dir_x > 0 {
                bounds.right - ax
            } else {
                ax - bounds.left
            };
            let max_dy = if dir_y > 0 {
                bounds.bottom - ay
            } else {
                ay - bounds.top
            };
            let max_side = max_dx
                .min(max_dy)
                .max(min_s.min(bounds.width()).min(bounds.height()).max(1));
            let side = dx.abs().max(dy.abs()).clamp(min_s.min(max_side), max_side);
            ScreenRect::from_points(ax, ay, ax + dir_x * side, ay + dir_y * side)
        }
        ResizeHandle::North | ResizeHandle::South | ResizeHandle::East | ResizeHandle::West => {
            super::geometry::resize_rect_with_handle(orig, handle, x, y, bounds, min_s)
        }
    };
    raw.clamp_to(bounds)
}

/// Squared shortest distance from point `(px, py)` to line segment `(ax, ay) -> (bx, by)`.
fn point_to_segment_dist_sq(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let ab_len_sq = abx * abx + aby * aby;
    if ab_len_sq <= 1e-4 {
        let dx = px - ax;
        let dy = py - ay;
        return dx * dx + dy * dy;
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / ab_len_sq).clamp(0.0, 1.0);
    let cx = ax + t * abx;
    let cy = ay + t * aby;
    let dx = px - cx;
    let dy = py - cy;
    dx * dx + dy * dy
}

fn point_in_polygon(px: f32, py: f32, poly: &[(f32, f32)]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let dy = yj - yi;
        if (yi > py) != (yj > py) && dy.abs() > 1e-6 && px < (xj - xi) * (py - yi) / dy + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Scales a `Text` annotation by dragging one of its 4 corner handles, keeping the opposite
/// corner anchored and clamping the resulting font size to `FONT_SIZE_MIN_DP..=FONT_SIZE_MAX_DP` (in dp).
/// Returns `(next_origin, next_font_size_px, next_font_size_dp)`.
#[allow(clippy::too_many_arguments)]
pub fn scale_text_annotation_with_corner(
    orig_origin: (f32, f32),
    content: &str,
    orig_font_size: f32,
    bold: bool,
    italic: bool,
    corner: ResizeHandle,
    cursor_ann: (f32, f32),
    unit_scale: f32,
    clip_rect: Option<ScreenRect>,
) -> ((f32, f32), f32, f32) {
    let unit = if unit_scale.is_finite() && unit_scale > 0.05 {
        unit_scale
    } else {
        1.0
    };
    let safe_orig_fs = if orig_font_size.is_finite() {
        orig_font_size.clamp(FONT_SIZE_MIN_DP * unit, FONT_SIZE_MAX_DP * unit)
    } else {
        22.0 * unit
    };
    let max_w = text_max_width_for_clip(orig_origin, clip_rect);
    let orig_bounds =
        text_annotation_bounds(orig_origin, content, safe_orig_fs, bold, italic, max_w);

    let (drag_x, drag_y) = corner.anchor_point(orig_bounds);
    let (anchor_x, anchor_y) = match corner {
        ResizeHandle::NorthWest => (orig_bounds.right, orig_bounds.bottom),
        ResizeHandle::NorthEast => (orig_bounds.left, orig_bounds.bottom),
        ResizeHandle::SouthEast => (orig_bounds.left, orig_bounds.top),
        ResizeHandle::SouthWest => (orig_bounds.right, orig_bounds.top),
        _ => (orig_bounds.left, orig_bounds.top),
    };
    let dx0 = (drag_x - anchor_x) as f32;
    let dy0 = (drag_y - anchor_y) as f32;
    let orig_diag = (dx0 * dx0 + dy0 * dy0).sqrt().max(12.0);
    let dx1 = cursor_ann.0 - anchor_x as f32;
    let dy1 = cursor_ann.1 - anchor_y as f32;
    // Project drag vector onto original diagonal so crossing the anchor shrinks smoothly.
    let proj = (dx1 * dx0 + dy1 * dy0) / orig_diag;
    let ratio = (proj / orig_diag).max(0.1);
    let next_dp = ((safe_orig_fs / unit) * ratio)
        .round()
        .clamp(FONT_SIZE_MIN_DP, FONT_SIZE_MAX_DP);
    let next_fs = (next_dp * unit)
        .round()
        .clamp(FONT_SIZE_MIN_DP, MAX_FONT_SIZE_PX as f32);

    let clip_limits = clip_rect.map(|clip| {
        let min_left = clip.left.saturating_add(TEXT_EDIT_EDGE_PAD_PX);
        let max_right = clip
            .right
            .saturating_sub(TEXT_EDIT_EDGE_PAD_PX)
            .max(min_left);
        let min_top = clip.top.saturating_add(TEXT_EDIT_EDGE_PAD_PX);
        let max_bottom = clip
            .bottom
            .saturating_sub(TEXT_EDIT_EDGE_PAD_PX)
            .max(min_top);
        (min_left, max_right, min_top, max_bottom)
    });

    // Pass 1: measure with anchor-aware wrap budget.
    let pass1_max_w = match (corner, clip_limits) {
        (ResizeHandle::NorthWest | ResizeHandle::SouthWest, Some((min_left, _, _, _))) => {
            let from_min_left = anchor_x
                .saturating_sub(min_left)
                .saturating_sub(TEXT_EDIT_MARGIN_X_PX * 2)
                .clamp(TEXT_MIN_WRAP_WIDTH_PX, TEXT_MAX_WRAP_WIDTH_PX);
            Some(from_min_left)
        }
        _ => max_w,
    };
    let b1 = text_annotation_bounds(orig_origin, content, next_fs, bold, italic, pass1_max_w);
    let raw_left = match corner {
        ResizeHandle::NorthWest | ResizeHandle::SouthWest => anchor_x.saturating_sub(b1.width()),
        _ => anchor_x,
    };
    let clamped_left_1 = if let Some((min_left, max_right, _, _)) = clip_limits {
        raw_left.clamp(min_left, max_right.saturating_sub(b1.width()).max(min_left))
    } else {
        raw_left
    };

    // Pass 2: re-measure using the exact final clamped X's clip wrap width so multi-line height
    // matches the committed next-frame layout with zero jump on release.
    let origin_x_2 = clamped_left_1.saturating_add(TEXT_EDIT_MARGIN_X_PX) as f32;
    let final_max_w = text_max_width_for_clip((origin_x_2, orig_origin.1), clip_rect);
    let b2 = text_annotation_bounds(
        (origin_x_2, orig_origin.1),
        content,
        next_fs,
        bold,
        italic,
        final_max_w,
    );
    let final_left = match corner {
        ResizeHandle::NorthWest | ResizeHandle::SouthWest => {
            let l = anchor_x.saturating_sub(b2.width());
            if let Some((min_left, max_right, _, _)) = clip_limits {
                l.clamp(min_left, max_right.saturating_sub(b2.width()).max(min_left))
            } else {
                l
            }
        }
        _ => {
            if let Some((min_left, max_right, _, _)) = clip_limits {
                anchor_x.clamp(min_left, max_right.saturating_sub(b2.width()).max(min_left))
            } else {
                anchor_x
            }
        }
    };
    let raw_top = match corner {
        ResizeHandle::NorthWest | ResizeHandle::NorthEast => anchor_y.saturating_sub(b2.height()),
        _ => anchor_y,
    };
    let final_top = if let Some((_, _, min_top, max_bottom)) = clip_limits {
        raw_top.clamp(min_top, max_bottom.saturating_sub(b2.height()).max(min_top))
    } else {
        raw_top
    };
    let next_origin = (
        final_left.saturating_add(TEXT_EDIT_MARGIN_X_PX) as f32,
        final_top.saturating_add(TEXT_EDIT_PAD_Y_PX) as f32,
    );
    (next_origin, next_fs, next_dp)
}

/// Hit-tests control handles (`ArrowStart`/`ArrowEnd`, 8-direction `Shape` handles, or 4 `Text` corner handles).
#[cfg(test)]
pub fn hit_test_annotation_handle(
    ann: &Annotation,
    x: f32,
    y: f32,
    hit_radius: f32,
) -> Option<AnnotationHandle> {
    hit_test_annotation_handle_with_clip(ann, x, y, hit_radius, None)
}

/// Clip-aware variant of `hit_test_annotation_handle` matching exact wrapped `Annotation::Text` bounds.
pub fn hit_test_annotation_handle_with_clip(
    ann: &Annotation,
    x: f32,
    y: f32,
    hit_radius: f32,
    clip_rect: Option<ScreenRect>,
) -> Option<AnnotationHandle> {
    let r = hit_radius.max(6.0);
    let r_sq = r * r;
    match ann {
        Annotation::Arrow { start, end, .. } => {
            let de_x = x - end.0;
            let de_y = y - end.1;
            if de_x * de_x + de_y * de_y <= r_sq {
                return Some(AnnotationHandle::ArrowEnd);
            }
            let ds_x = x - start.0;
            let ds_y = y - start.1;
            if ds_x * ds_x + ds_y * ds_y <= r_sq {
                return Some(AnnotationHandle::ArrowStart);
            }
            None
        }
        Annotation::Shape { rect, .. } => {
            hit_test_resize_handle(*rect, x.round() as i32, y.round() as i32, r.round() as i32)
                .map(AnnotationHandle::Rect)
        }
        Annotation::Text {
            origin,
            content,
            font_size,
            bold,
            italic,
            ..
        } => {
            if content.trim().is_empty() {
                return None;
            }
            let max_w = text_max_width_for_clip(*origin, clip_rect);
            let bounds =
                text_annotation_bounds(*origin, content, *font_size, *bold, *italic, max_w);
            let ri = r.round() as i32;
            let xi = x.round() as i32;
            let yi = y.round() as i32;
            for corner in [
                ResizeHandle::NorthWest,
                ResizeHandle::NorthEast,
                ResizeHandle::SouthEast,
                ResizeHandle::SouthWest,
            ] {
                let (hx, hy) = corner.anchor_point(bounds);
                if (xi - hx).abs() <= ri && (yi - hy).abs() <= ri {
                    return Some(AnnotationHandle::TextCorner(corner));
                }
            }
            None
        }
        Annotation::Pen { .. }
        | Annotation::NumberBadge { .. }
        | Annotation::Mosaic { .. }
        | Annotation::Eraser { .. } => None,
    }
}

fn ellipse_outline_hit(rect: ScreenRect, px: f32, py: f32, tol: f32) -> bool {
    let rx = rect.width() as f32 * 0.5;
    let ry = rect.height() as f32 * 0.5;
    if rx < 1.0 || ry < 1.0 {
        return false;
    }
    let cx = rect.left as f32 + rx;
    let cy = rect.top as f32 + ry;
    const SEGMENTS: usize = 64;
    let tol_sq = tol * tol;
    let mut prev = (cx + rx, cy);
    for i in 1..=SEGMENTS {
        let ang = (i as f32) * std::f32::consts::TAU / (SEGMENTS as f32);
        let cur = (cx + rx * ang.cos(), cy + ry * ang.sin());
        if point_to_segment_dist_sq(px, py, prev.0, prev.1, cur.0, cur.1) <= tol_sq {
            return true;
        }
        prev = cur;
    }
    false
}

/// Tests whether `(x, y)` hits the selectable body of a single vector annotation.
pub fn hit_test_annotation_body(
    ann: &Annotation,
    x: f32,
    y: f32,
    tolerance: f32,
    clip_rect: Option<ScreenRect>,
) -> bool {
    let tol = tolerance.max(6.0);
    match ann {
        Annotation::Arrow {
            start,
            end,
            stroke_width,
            ..
        } => {
            let shaft_tol = (stroke_width * 0.9).max(tol);
            if point_to_segment_dist_sq(x, y, start.0, start.1, end.0, end.1)
                <= shaft_tol * shaft_tol
            {
                return true;
            }
            if let Some(poly) = build_tapered_arrow_polygon(*start, *end, *stroke_width) {
                if point_in_polygon(x, y, &poly) {
                    return true;
                }
                let t_sq = tol * tol;
                for i in 0..poly.len() {
                    let a = poly[i];
                    let b = poly[(i + 1) % poly.len()];
                    if point_to_segment_dist_sq(x, y, a.0, a.1, b.0, b.1) <= t_sq {
                        return true;
                    }
                }
            }
            false
        }
        Annotation::Shape {
            kind,
            style,
            rect,
            stroke_width,
            ..
        } => match (kind, style) {
            (ShapeKind::Rect, ShapeStyle::Filled) => {
                let pad = tol.round() as i32;
                rect.inflate(pad)
                    .contains(x.round() as i32, y.round() as i32)
            }
            (ShapeKind::Rect, ShapeStyle::Outline) => {
                let border_tol = (stroke_width * 0.65).max(tol);
                let l = rect.left as f32;
                let t = rect.top as f32;
                let r = rect.right as f32;
                let b = rect.bottom as f32;
                let t_sq = border_tol * border_tol;
                point_to_segment_dist_sq(x, y, l, t, r, t) <= t_sq
                    || point_to_segment_dist_sq(x, y, r, t, r, b) <= t_sq
                    || point_to_segment_dist_sq(x, y, r, b, l, b) <= t_sq
                    || point_to_segment_dist_sq(x, y, l, b, l, t) <= t_sq
            }
            (ShapeKind::Ellipse, ShapeStyle::Filled) => {
                let rx = (rect.width() as f32 * 0.5 + tol).max(1.0);
                let ry = (rect.height() as f32 * 0.5 + tol).max(1.0);
                let cx = rect.left as f32 + rect.width() as f32 * 0.5;
                let cy = rect.top as f32 + rect.height() as f32 * 0.5;
                let nx = (x - cx) / rx;
                let ny = (y - cy) / ry;
                nx * nx + ny * ny <= 1.0
            }
            (ShapeKind::Ellipse, ShapeStyle::Outline) => {
                let border_tol = (stroke_width * 0.65).max(tol);
                ellipse_outline_hit(*rect, x, y, border_tol)
            }
        },
        Annotation::Pen {
            stroke_width,
            points,
            ..
        } => {
            if points.is_empty() {
                return false;
            }
            let pen_tol = (stroke_width * 0.55).max(tol);
            point_near_polyline(x, y, points, pen_tol * pen_tol)
        }
        Annotation::Text {
            origin,
            content,
            font_size,
            bold,
            italic,
            ..
        } => {
            if content.trim().is_empty() {
                return false;
            }
            let max_w = text_max_width_for_clip(*origin, clip_rect);
            text_annotation_bounds(*origin, content, *font_size, *bold, *italic, max_w)
                .contains(x.round() as i32, y.round() as i32)
        }
        Annotation::NumberBadge { center, radius, .. } => {
            let r = radius + tol.clamp(4.0, 8.0);
            let dx = x - center.0;
            let dy = y - center.1;
            dx * dx + dy * dy <= r * r
        }
        Annotation::Mosaic { .. } | Annotation::Eraser { .. } => false,
    }
}

/// Hit-tests all erasable annotations (including `Mosaic` strokes, excluding invisible `Eraser` masks)
/// topmost-first for `EraserMode::Object` click/swipe deletion.
pub fn hit_test_annotation_for_eraser(
    items: &[Annotation],
    x: f32,
    y: f32,
    tolerance: f32,
    clip_rect: Option<ScreenRect>,
) -> Option<usize> {
    for (idx, ann) in items.iter().enumerate().rev() {
        let hit = match ann {
            Annotation::Mosaic {
                brush_radius,
                points,
                ..
            } => {
                if points.is_empty() {
                    false
                } else {
                    let r = (*brush_radius).max(tolerance);
                    point_near_polyline(x, y, points, r * r)
                }
            }
            Annotation::Eraser { .. } => false,
            other => hit_test_annotation_body(other, x, y, tolerance, clip_rect),
        };
        if hit {
            return Some(idx);
        }
    }
    None
}

/// Hit-tests committed vector annotations topmost-first, optionally filtering by active tool.
pub fn hit_test_annotation(
    items: &[Annotation],
    x: f32,
    y: f32,
    tolerance: f32,
    tool_filter: Option<AnnotationTool>,
    clip_rect: Option<ScreenRect>,
) -> Option<usize> {
    for (idx, ann) in items.iter().enumerate().rev() {
        if let Some(filter) = tool_filter
            && ann.tool() != filter
        {
            continue;
        }
        if hit_test_annotation_body(ann, x, y, tolerance, clip_rect) {
            return Some(idx);
        }
    }
    None
}

/// Computes the 7 vertices of a Snipaste-style tapered filled arrow from `start` to `end`.
/// Returns `None` when the vector length is too short (< 4px) or contains non-finite values.
pub fn build_tapered_arrow_polygon(
    start: (f32, f32),
    end: (f32, f32),
    stroke_width: f32,
) -> Option<[(f32, f32); 7]> {
    if !start.0.is_finite() || !start.1.is_finite() || !end.0.is_finite() || !end.1.is_finite() {
        return None;
    }
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let len = (dx * dx + dy * dy).sqrt();
    if !len.is_finite() || len < 4.0 {
        return None;
    }

    let sw = if stroke_width.is_finite() {
        stroke_width.max(0.5)
    } else {
        1.0
    };

    let ux = dx / len;
    let uy = dy / len;
    // Perpendicular unit vector
    let px = -uy;
    let py = ux;

    let max_head = (len * 0.55).max(3.5);
    let min_head = (12.0_f32).min(max_head);
    let head_len = (sw * 4.6).clamp(min_head, max_head);

    let short_scale = (len / 28.0).clamp(0.35, 1.0);
    let max_head_hw = (26.0 * short_scale)
        .min((head_len * 0.95).max(2.5))
        .max(2.5);
    let min_head_hw = (6.0 * short_scale).min(max_head_hw);
    let head_half_w = (sw * 2.3).clamp(min_head_hw, max_head_hw);

    let max_neck_hw = (8.0 * short_scale).min(head_half_w * 0.72).max(1.0);
    let min_neck_hw = (1.6 * short_scale).min(max_neck_hw);
    let neck_half_w = (sw * 0.72).clamp(min_neck_hw, max_neck_hw);

    let max_tail_hw = (3.0 * short_scale).min(neck_half_w).max(0.5);
    let min_tail_hw = (0.8 * short_scale).min(max_tail_hw);
    let tail_half_w = (sw * 0.25).clamp(min_tail_hw, max_tail_hw);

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
/// `clean_base` provides `(base_pixmap, base_origin_x, base_origin_y)` so `Annotation::Eraser`
/// restores pristine captured pixels along its stroke path without ever disturbing the underlying image.
/// `clip_rect` (in virtual desktop coords) optionally restricts rendering to the active selection.
pub fn render_annotation_with_base(
    pixmap: &mut Pixmap,
    clean_base: Option<(&Pixmap, i32, i32)>,
    ann: &Annotation,
    origin_x: i32,
    origin_y: i32,
    clip_rect: Option<ScreenRect>,
) {
    render_annotation_with_quality(
        pixmap,
        clean_base,
        ann,
        origin_x,
        origin_y,
        clip_rect,
        PaintQuality::Exact,
        None,
    );
}

/// Renders an annotation while honoring `PaintQuality::Transform` for fast cached-mask preview
/// during interactive `TextCorner` handle dragging (re-rendered with `Exact` on mouse release).
#[allow(clippy::too_many_arguments)]
pub fn render_annotation_with_quality(
    pixmap: &mut Pixmap,
    clean_base: Option<(&Pixmap, i32, i32)>,
    ann: &Annotation,
    origin_x: i32,
    origin_y: i32,
    clip_rect: Option<ScreenRect>,
    text_quality: PaintQuality,
    transform_hint: Option<TextTransformHint>,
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
        Annotation::Eraser {
            brush_radius,
            points,
        } => {
            if let Some((base_pm, base_ox, base_oy)) = clean_base {
                let _ = apply_eraser_stroke_from_base(
                    base_pm,
                    base_ox,
                    base_oy,
                    pixmap,
                    *brush_radius,
                    points,
                    origin_x,
                    origin_y,
                    clip_local,
                );
            }
        }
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
        Annotation::Shape {
            kind,
            style,
            rect,
            color,
            stroke_width,
        } => {
            let local = rect.offset_by(-origin_x, -origin_y);
            if local.width() < 2 || local.height() < 2 {
                return;
            }
            let path = match (kind, style) {
                (ShapeKind::Rect, ShapeStyle::Filled) => super::icons::build_rounded_rect_path(
                    local.left as f32,
                    local.top as f32,
                    local.width() as f32,
                    local.height() as f32,
                    2.0,
                ),
                (ShapeKind::Rect, ShapeStyle::Outline) => super::icons::build_rounded_rect_path(
                    local.left as f32 + 0.5,
                    local.top as f32 + 0.5,
                    (local.width() as f32 - 1.0).max(1.0),
                    (local.height() as f32 - 1.0).max(1.0),
                    2.0,
                ),
                (ShapeKind::Ellipse, ShapeStyle::Filled) => super::icons::build_ellipse_path(
                    local.left as f32,
                    local.top as f32,
                    local.width() as f32,
                    local.height() as f32,
                ),
                (ShapeKind::Ellipse, ShapeStyle::Outline) => super::icons::build_ellipse_path(
                    local.left as f32 + 0.5,
                    local.top as f32 + 0.5,
                    (local.width() as f32 - 1.0).max(1.0),
                    (local.height() as f32 - 1.0).max(1.0),
                ),
            };
            let Some(path) = path else {
                return;
            };
            let mut paint = Paint::default();
            paint.set_color(color.to_skia());
            paint.anti_alias = true;
            match style {
                ShapeStyle::Filled => {
                    pixmap.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
                ShapeStyle::Outline => {
                    let stroke = Stroke {
                        width: stroke_width.max(1.0),
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    };
                    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
        Annotation::Pen {
            kind,
            color,
            stroke_width,
            points,
        } => {
            if points.is_empty() {
                return;
            }
            let sw = stroke_width.max(1.0);
            let mut skia_color = color.to_skia();
            if *kind == PenKind::Highlighter {
                // Translucent glow so underlying text stays crisp and legible across light & dark apps.
                skia_color.set_alpha(0.36);
            }
            let mut paint = Paint::default();
            paint.set_color(skia_color);
            paint.anti_alias = true;

            if points.len() == 1 {
                let cx = points[0].0 - origin_x as f32;
                let cy = points[0].1 - origin_y as f32;
                if let Some(dot) = circle_path(cx, cy, sw * 0.5) {
                    pixmap.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
                }
                return;
            }

            // Quadratic midpoint smoothing keeps fast freehand strokes silky and anti-aliased.
            let mut pb = PathBuilder::new();
            let p0 = (points[0].0 - origin_x as f32, points[0].1 - origin_y as f32);
            pb.move_to(p0.0, p0.1);
            if points.len() == 2 {
                let p1 = (points[1].0 - origin_x as f32, points[1].1 - origin_y as f32);
                pb.line_to(p1.0, p1.1);
            } else {
                for i in 1..(points.len() - 1) {
                    let cur = (points[i].0 - origin_x as f32, points[i].1 - origin_y as f32);
                    let nxt = (
                        points[i + 1].0 - origin_x as f32,
                        points[i + 1].1 - origin_y as f32,
                    );
                    let mid = ((cur.0 + nxt.0) * 0.5, (cur.1 + nxt.1) * 0.5);
                    pb.quad_to(cur.0, cur.1, mid.0, mid.1);
                }
                let last = points[points.len() - 1];
                pb.line_to(last.0 - origin_x as f32, last.1 - origin_y as f32);
            }
            if let Some(path) = pb.finish() {
                let stroke = Stroke {
                    width: sw,
                    line_cap: if *kind == PenKind::Highlighter {
                        LineCap::Square
                    } else {
                        LineCap::Round
                    },
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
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
            bold,
            italic,
            outline,
        } => {
            if content.trim().is_empty() {
                return;
            }
            let x = (origin.0 - origin_x as f32).round() as i32;
            let y = (origin.1 - origin_y as f32).round() as i32;
            let fpx = font_size
                .round()
                .clamp(FONT_SIZE_MIN_DP, MAX_FONT_SIZE_PX as f32) as i32;
            let max_w = clip_local
                .right
                .saturating_sub(TEXT_EDIT_EDGE_PAD_PX)
                .saturating_sub(TEXT_EDIT_MARGIN_X_PX)
                .saturating_sub(x)
                .clamp(TEXT_MIN_WRAP_WIDTH_PX, TEXT_MAX_WRAP_WIDTH_PX);

            if text_quality == PaintQuality::Transform
                && let Some(hint) = transform_hint
            {
                let orig_fpx = hint
                    .orig_font_size
                    .round()
                    .clamp(FONT_SIZE_MIN_DP, MAX_FONT_SIZE_PX as f32)
                    as i32;
                let (wrapped_orig, _, _) =
                    wrap_text_for_annotation(content, orig_fpx, *bold, *italic, hint.orig_max_width);
                let outline_opt = if *outline {
                    let radius = if orig_fpx >= 30 { 2 } else { 1 };
                    let halo_color = if color.is_very_light() {
                        TextColor {
                            r: 15,
                            g: 23,
                            b: 42,
                            a: 235,
                        }
                    } else {
                        TextColor {
                            r: 255,
                            g: 255,
                            b: 255,
                            a: 240,
                        }
                    };
                    Some((halo_color, radius))
                } else {
                    draw_edit_text_scaled_preview_onto_pixmap(
                        pixmap,
                        &wrapped_orig,
                        x + 1,
                        y + 1,
                        orig_fpx,
                        fpx,
                        *bold,
                        *italic,
                        TextColor {
                            r: 15,
                            g: 23,
                            b: 42,
                            a: if color.is_very_light() { 185 } else { 0 },
                        },
                        None,
                        None,
                    );
                    None
                };
                draw_edit_text_scaled_preview_onto_pixmap(
                    pixmap,
                    &wrapped_orig,
                    x,
                    y,
                    orig_fpx,
                    fpx,
                    *bold,
                    *italic,
                    color.to_text_color(),
                    outline_opt,
                    None,
                );
                return;
            }

            let (wrapped_content, _, _) =
                wrap_text_for_annotation(content, fpx, *bold, *italic, Some(max_w));
            let outline_opt = if *outline {
                let radius = if fpx >= 30 { 2 } else { 1 };
                let halo_color = if color.is_very_light() {
                    TextColor {
                        r: 15,
                        g: 23,
                        b: 42,
                        a: 235,
                    }
                } else {
                    TextColor {
                        r: 255,
                        g: 255,
                        b: 255,
                        a: 240,
                    }
                };
                Some((halo_color, radius))
            } else if color.is_very_light() {
                // Subtle dark shadow behind un-outlined white/light text so it stays legible.
                draw_edit_text_onto_pixmap_styled(
                    pixmap,
                    &wrapped_content,
                    x + 1,
                    y + 1,
                    fpx,
                    *bold,
                    *italic,
                    TextColor {
                        r: 15,
                        g: 23,
                        b: 42,
                        a: 185,
                    },
                    None,
                    None,
                );
                None
            } else {
                None
            };

            draw_edit_text_onto_pixmap_styled(
                pixmap,
                &wrapped_content,
                x,
                y,
                fpx,
                *bold,
                *italic,
                color.to_text_color(),
                outline_opt,
                None,
            );
        }
    }
}

/// Convenience wrapper when rendering non-eraser overlay annotations or drafts.
pub fn render_annotation(
    pixmap: &mut Pixmap,
    ann: &Annotation,
    origin_x: i32,
    origin_y: i32,
    clip_rect: Option<ScreenRect>,
) {
    render_annotation_with_base(pixmap, None, ann, origin_x, origin_y, clip_rect);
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
        if point_to_segment_dist_sq(px, py, ax, ay, bx, by) <= r_sq {
            return true;
        }
    }
    false
}

/// Incrementally applies a single mosaic dot or segment (`seg_pts`: length 1 or 2) by sampling
/// strictly from the pristine read-only `source` pixmap and writing masked output into `dst`.
/// Reading from `source` guarantees Box Blur never double-blurs overlapping segments.
/// Returns the exact local ROI modified inside `dst`, if any.
#[allow(clippy::too_many_arguments)]
pub fn apply_mosaic_segment_from_source(
    source: &Pixmap,
    dst: &mut Pixmap,
    mode: MosaicMode,
    brush_radius: f32,
    block_size: u32,
    seg_pts: &[(f32, f32)],
    origin_x: i32,
    origin_y: i32,
) -> Option<ScreenRect> {
    if seg_pts.is_empty() || source.width() != dst.width() || source.height() != dst.height() {
        return None;
    }

    let pw = dst.width() as i32;
    let ph = dst.height() as i32;
    let clip_local = ScreenRect::new(0, 0, pw, ph);
    let r = brush_radius.max(3.0);
    let r_sq = r * r;
    let bs = block_size.max(4) as i32;

    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    let local_pts: Vec<(f32, f32)> = seg_pts
        .iter()
        .map(|&(vx, vy)| {
            let lx = vx - origin_x as f32;
            let ly = vy - origin_y as f32;
            min_x = min_x.min(lx - r);
            min_y = min_y.min(ly - r);
            max_x = max_x.max(lx + r);
            max_y = max_y.max(ly + r);
            (lx, ly)
        })
        .collect();

    let x0 = (min_x.floor() as i32).max(clip_local.left);
    let y0 = (min_y.floor() as i32).max(clip_local.top);
    let x1 = (max_x.ceil() as i32).min(clip_local.right);
    let y1 = (max_y.ceil() as i32).min(clip_local.bottom);
    if x0 >= x1 || y0 >= y1 {
        return None;
    }

    let src_data = source.data();
    let dst_data = dst.data_mut();

    match mode {
        MosaicMode::Pixelate => {
            let bx_start = (x0 / bs) * bs;
            let by_start = (y0 / bs) * bs;
            let mut dirty = ScreenRect::default();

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
                                    sum_r += u64::from(src_data[idx]);
                                    sum_g += u64::from(src_data[idx + 1]);
                                    sum_b += u64::from(src_data[idx + 2]);
                                    sum_a += u64::from(src_data[idx + 3]);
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
                                        dst_data[idx] = avg_r;
                                        dst_data[idx + 1] = avg_g;
                                        dst_data[idx + 2] = avg_b;
                                        dst_data[idx + 3] = avg_a;
                                    }
                                }
                                dirty = dirty.union(ScreenRect::new(rx0, ry0, rx1, ry1));
                            }
                        }
                    }
                    bx += bs;
                }
                by += bs;
            }
            if dirty.is_empty() { None } else { Some(dirty) }
        }
        MosaicMode::Blur => {
            let blur_r = (bs / 2).clamp(3, 24);
            // Expand read halo by `2 * blur_r` so the 2-pass box blur matches full-stroke borders smoothly.
            let pad_x0 = (x0 - blur_r * 2).max(0);
            let pad_y0 = (y0 - blur_r * 2).max(0);
            let pad_x1 = (x1 + blur_r * 2).min(pw);
            let pad_y1 = (y1 + blur_r * 2).min(ph);
            let roi_w = (pad_x1 - pad_x0) as usize;
            let roi_h = (pad_y1 - pad_y0) as usize;
            if roi_w == 0 || roi_h == 0 {
                return None;
            }

            let mut roi = vec![0u8; roi_w * roi_h * 4];
            for ry in 0..roi_h {
                let sy = (pad_y0 as usize) + ry;
                let src_off = (sy * (pw as usize) + (pad_x0 as usize)) * 4;
                let dst_off = ry * roi_w * 4;
                roi[dst_off..dst_off + roi_w * 4]
                    .copy_from_slice(&src_data[src_off..src_off + roi_w * 4]);
            }

            let mut tmp = vec![0u8; roi.len()];
            for _ in 0..2 {
                box_blur_h(&roi, &mut tmp, roi_w, roi_h, blur_r as usize);
                box_blur_v(&tmp, &mut roi, roi_w, roi_h, blur_r as usize);
            }

            for py in y0..y1 {
                let ry = (py - pad_y0) as usize;
                for px in x0..x1 {
                    if point_near_polyline(px as f32 + 0.5, py as f32 + 0.5, &local_pts, r_sq) {
                        let rx = (px - pad_x0) as usize;
                        let s_idx = (ry * roi_w + rx) * 4;
                        let d_idx = ((py as usize) * (pw as usize) + (px as usize)) * 4;
                        dst_data[d_idx..d_idx + 4].copy_from_slice(&roi[s_idx..s_idx + 4]);
                    }
                }
            }
            Some(ScreenRect::new(x0, y0, x1, y1))
        }
    }
}

/// Shortest Euclidean distance from `(px, py)` to any segment of `pts`.
fn dist_to_polyline(px: f32, py: f32, pts: &[(f32, f32)]) -> f32 {
    if pts.len() == 1 {
        let dx = px - pts[0].0;
        let dy = py - pts[0].1;
        return (dx * dx + dy * dy).sqrt();
    }
    let mut best_sq = f32::MAX;
    for win in pts.windows(2) {
        let (ax, ay) = win[0];
        let (bx, by) = win[1];
        let d_sq = point_to_segment_dist_sq(px, py, ax, ay, bx, by);
        if d_sq < best_sq {
            best_sq = d_sq;
        }
    }
    best_sq.sqrt()
}

/// Restores pristine pixels from `clean_base` along the circular eraser polyline `seg_pts`
/// with a smooth 1px anti-aliased edge feather, strictly clipped to `clip_local`.
/// Returns the exact local ROI modified inside `dst`, if any.
#[allow(clippy::too_many_arguments)]
pub fn apply_eraser_stroke_from_base(
    clean_base: &Pixmap,
    base_origin_x: i32,
    base_origin_y: i32,
    dst: &mut Pixmap,
    brush_radius: f32,
    seg_pts: &[(f32, f32)],
    dst_origin_x: i32,
    dst_origin_y: i32,
    clip_local: ScreenRect,
) -> Option<ScreenRect> {
    if seg_pts.is_empty() {
        return None;
    }
    let pw = dst.width() as i32;
    let ph = dst.height() as i32;
    let bw = clean_base.width() as i32;
    let bh = clean_base.height() as i32;
    let effective_clip = clip_local.clamp_to(ScreenRect::new(0, 0, pw, ph));
    if effective_clip.is_empty() || bw <= 0 || bh <= 0 {
        return None;
    }

    let r = brush_radius.max(2.0);
    let pad_r = r + 1.0;

    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    let local_pts: Vec<(f32, f32)> = seg_pts
        .iter()
        .map(|&(vx, vy)| {
            let lx = vx - dst_origin_x as f32;
            let ly = vy - dst_origin_y as f32;
            min_x = min_x.min(lx - pad_r);
            min_y = min_y.min(ly - pad_r);
            max_x = max_x.max(lx + pad_r);
            max_y = max_y.max(ly + pad_r);
            (lx, ly)
        })
        .collect();

    let x0 = (min_x.floor() as i32).max(effective_clip.left);
    let y0 = (min_y.floor() as i32).max(effective_clip.top);
    let x1 = (max_x.ceil() as i32).min(effective_clip.right);
    let y1 = (max_y.ceil() as i32).min(effective_clip.bottom);
    if x0 >= x1 || y0 >= y1 {
        return None;
    }

    let offset_x = dst_origin_x.saturating_sub(base_origin_x);
    let offset_y = dst_origin_y.saturating_sub(base_origin_y);
    let src_data = clean_base.data();
    let dst_data = dst.data_mut();
    let inner = r - 0.5;
    let outer = r + 0.5;
    let mut any_modified = false;

    for py in y0..y1 {
        let sy = py.saturating_add(offset_y);
        if sy < 0 || sy >= bh {
            continue;
        }
        let s_row = (sy as usize) * (bw as usize);
        let d_row = (py as usize) * (pw as usize);
        for px in x0..x1 {
            let sx = px.saturating_add(offset_x);
            if sx < 0 || sx >= bw {
                continue;
            }
            let d = dist_to_polyline(px as f32 + 0.5, py as f32 + 0.5, &local_pts);
            if d >= outer {
                continue;
            }
            let s_idx = (s_row + sx as usize) * 4;
            let d_idx = (d_row + px as usize) * 4;
            if d <= inner {
                dst_data[d_idx..d_idx + 4].copy_from_slice(&src_data[s_idx..s_idx + 4]);
            } else {
                // Smooth 1px anti-aliased edge transition between base pixel and annotation pixel.
                let w = ((outer - d).clamp(0.0, 1.0) * 255.0).round() as u32;
                let inv = 255 - w;
                for c in 0..4 {
                    dst_data[d_idx + c] = ((u32::from(src_data[s_idx + c]) * w
                        + u32::from(dst_data[d_idx + c]) * inv
                        + 127)
                        / 255) as u8;
                }
            }
            any_modified = true;
        }
    }

    if any_modified {
        Some(ScreenRect::new(x0, y0, x1, y1))
    } else {
        None
    }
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
    // Clean base image is passed read-only so `Annotation::Eraser` restores exact base pixels.
    let sel_origin_x = desktop_origin_x + clamped.left;
    let sel_origin_y = desktop_origin_y + clamped.top;
    let clean_base = Some((desktop_base_pixmap, desktop_origin_x, desktop_origin_y));
    for ann in annotations {
        render_annotation_with_base(&mut out, clean_base, ann, sel_origin_x, sel_origin_y, None);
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

        // Undo then push a new Shape -> clears redo stack.
        hist.undo();
        assert!(hist.can_redo());
        hist.push(Annotation::Shape {
            kind: ShapeKind::Rect,
            style: ShapeStyle::Outline,
            rect: ScreenRect::new(10, 10, 100, 80),
            color: ANNOTATION_PALETTE[5],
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
            Annotation::Shape {
                kind: ShapeKind::Rect,
                style: ShapeStyle::Outline,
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
        assert!((sizes.pen_width_dp - 3.5).abs() < 1e-4);
        assert!((sizes.highlighter_width_dp - 16.0).abs() < 1e-4);
        assert!((sizes.eraser_radius_dp - 16.0).abs() < 1e-4);
        assert!((sizes.mosaic_brush_radius_dp - 18.0).abs() < 1e-4);
        assert!((sizes.badge_radius_dp - 14.0).abs() < 1e-4);
        assert!((sizes.font_size_dp - 22.0).abs() < 1e-4);

        // Shape / Arrow stroke: +0.5 below 8.0, +1.0 at/above 8.0, clamped to 1.0..=20.0.
        sizes.stroke_width_dp = 7.0;
        assert!(sizes.step_by(AnnotationTool::Shape, PenKind::Normal, 1));
        assert!((sizes.stroke_width_dp - 7.5).abs() < 1e-4);
        assert!(sizes.step_by(AnnotationTool::Arrow, PenKind::Normal, 1));
        assert!((sizes.stroke_width_dp - 8.0).abs() < 1e-4);
        assert!(sizes.step_by(AnnotationTool::Shape, PenKind::Normal, 1));
        assert!((sizes.stroke_width_dp - 9.0).abs() < 1e-4);
        // Symmetric stepping back down across 8.0.
        assert!(sizes.step_by(AnnotationTool::Shape, PenKind::Normal, -1));
        assert!((sizes.stroke_width_dp - 8.0).abs() < 1e-4);
        assert!(sizes.step_by(AnnotationTool::Shape, PenKind::Normal, -1));
        assert!((sizes.stroke_width_dp - 7.5).abs() < 1e-4);

        // Boundary clamps on all 7 tool dimensions.
        sizes.step_by(AnnotationTool::Shape, PenKind::Normal, 100);
        assert!((sizes.stroke_width_dp - STROKE_WIDTH_MAX_DP).abs() < 1e-4);
        assert!(!sizes.step_by(AnnotationTool::Shape, PenKind::Normal, 1));
        sizes.step_by(AnnotationTool::Shape, PenKind::Normal, -100);
        assert!((sizes.stroke_width_dp - STROKE_WIDTH_MIN_DP).abs() < 1e-4);
        assert!(!sizes.step_by(AnnotationTool::Shape, PenKind::Normal, -1));

        sizes.step_by(AnnotationTool::Pen, PenKind::Normal, 100);
        assert!((sizes.pen_width_dp - PEN_WIDTH_MAX_DP).abs() < 1e-4);
        sizes.step_by(AnnotationTool::Pen, PenKind::Normal, -100);
        assert!((sizes.pen_width_dp - PEN_WIDTH_MIN_DP).abs() < 1e-4);

        sizes.step_by(AnnotationTool::Pen, PenKind::Highlighter, 100);
        assert!((sizes.highlighter_width_dp - HIGHLIGHTER_WIDTH_MAX_DP).abs() < 1e-4);
        sizes.step_by(AnnotationTool::Pen, PenKind::Highlighter, -100);
        assert!((sizes.highlighter_width_dp - HIGHLIGHTER_WIDTH_MIN_DP).abs() < 1e-4);

        sizes.step_by(AnnotationTool::Eraser, PenKind::Normal, 100);
        assert!((sizes.eraser_radius_dp - ERASER_RADIUS_MAX_DP).abs() < 1e-4);
        sizes.step_by(AnnotationTool::Eraser, PenKind::Normal, -100);
        assert!((sizes.eraser_radius_dp - ERASER_RADIUS_MIN_DP).abs() < 1e-4);

        sizes.step_by(AnnotationTool::Mosaic, PenKind::Normal, 50);
        assert!((sizes.mosaic_brush_radius_dp - MOSAIC_RADIUS_MAX_DP).abs() < 1e-4);
        sizes.step_by(AnnotationTool::Mosaic, PenKind::Normal, -50);
        assert!((sizes.mosaic_brush_radius_dp - MOSAIC_RADIUS_MIN_DP).abs() < 1e-4);

        sizes.step_by(AnnotationTool::Number, PenKind::Normal, 50);
        assert!((sizes.badge_radius_dp - BADGE_RADIUS_MAX_DP).abs() < 1e-4);
        sizes.step_by(AnnotationTool::Number, PenKind::Normal, -50);
        assert!((sizes.badge_radius_dp - BADGE_RADIUS_MIN_DP).abs() < 1e-4);

        sizes.step_by(AnnotationTool::Text, PenKind::Normal, 50);
        assert!((sizes.font_size_dp - FONT_SIZE_MAX_DP).abs() < 1e-4);
        sizes.step_by(AnnotationTool::Text, PenKind::Normal, -50);
        assert!((sizes.font_size_dp - FONT_SIZE_MIN_DP).abs() < 1e-4);

        // Verify tiered text font-size stepping: <=24 steps by 2, >24 steps by 4.
        sizes.font_size_dp = 20.0;
        assert!(sizes.step_by(AnnotationTool::Text, PenKind::Normal, 1));
        assert!((sizes.font_size_dp - 22.0).abs() < 1e-4);
        assert!(sizes.step_by(AnnotationTool::Text, PenKind::Normal, 1));
        assert!((sizes.font_size_dp - 24.0).abs() < 1e-4);
        assert!(sizes.step_by(AnnotationTool::Text, PenKind::Normal, 1));
        assert!((sizes.font_size_dp - 28.0).abs() < 1e-4);
        assert!(sizes.step_by(AnnotationTool::Text, PenKind::Normal, -1));
        assert!((sizes.font_size_dp - 24.0).abs() < 1e-4);
        assert!(sizes.step_by(AnnotationTool::Text, PenKind::Normal, -1));
        assert!((sizes.font_size_dp - 22.0).abs() < 1e-4);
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
    fn preset_sync_and_mosaic_strength_slider_mapping() {
        let mut sizes = ToolSizeState::default();
        for tool in [
            AnnotationTool::Shape,
            AnnotationTool::Arrow,
            AnnotationTool::Pen,
            AnnotationTool::Mosaic,
            AnnotationTool::Number,
            AnnotationTool::Text,
            AnnotationTool::Eraser,
        ] {
            for pen_kind in [PenKind::Normal, PenKind::Highlighter] {
                for preset in [SizePreset::Small, SizePreset::Medium, SizePreset::Large] {
                    sizes.apply_preset(tool, pen_kind, preset);
                    assert_eq!(sizes.nearest_preset(tool, pen_kind), preset);
                }
            }
        }

        // Intermediate continuous values always map cleanly to the nearest preset.
        sizes.stroke_width_dp = 1.5;
        assert_eq!(
            sizes.nearest_preset(AnnotationTool::Shape, PenKind::Normal),
            SizePreset::Small
        );
        sizes.stroke_width_dp = 3.5;
        assert_eq!(
            sizes.nearest_preset(AnnotationTool::Shape, PenKind::Normal),
            SizePreset::Medium
        );
        sizes.stroke_width_dp = 12.0;
        assert_eq!(
            sizes.nearest_preset(AnnotationTool::Shape, PenKind::Normal),
            SizePreset::Large
        );

        // Mosaic block size scales monotonically across 4..=40 as strength slider varies 0.0..=1.0.
        let mut prev_block = 0u32;
        for step in 0..=20 {
            let ratio = step as f32 / 20.0;
            sizes.set_mosaic_strength_from_ratio(ratio);
            assert!((sizes.mosaic_strength_ratio() - ratio).abs() < 0.03);
            let block = sizes.mosaic_block_size_dp();
            assert!((MOSAIC_BLOCK_MIN_DP..=MOSAIC_BLOCK_MAX_DP).contains(&block));
            assert!(
                block >= prev_block,
                "mosaic block size must be monotonic: ratio={ratio}, prev={prev_block}, block={block}"
            );
            prev_block = block;
        }
        // Extreme / non-finite slider ratios clamp cleanly.
        sizes.set_mosaic_strength_from_ratio(-5.0);
        assert_eq!(sizes.mosaic_block_size_dp(), MOSAIC_BLOCK_MIN_DP);
        assert_eq!(mosaic_strength_pct(sizes.mosaic_strength), 10);
        sizes.set_mosaic_strength_from_ratio(99.0);
        assert_eq!(sizes.mosaic_block_size_dp(), MOSAIC_BLOCK_MAX_DP);
        assert_eq!(mosaic_strength_pct(sizes.mosaic_strength), 100);
        sizes.set_mosaic_strength_from_ratio(f32::NAN);
        assert!(sizes.mosaic_strength.is_finite());

        // Formatted labels stay clean and human-readable.
        sizes.stroke_width_dp = 4.5;
        assert_eq!(
            sizes.compact_value_label(AnnotationTool::Shape, PenKind::Normal),
            "4.5px"
        );
        assert_eq!(
            sizes.hud_label(AnnotationTool::Shape, PenKind::Normal),
            "线宽 4.5 px"
        );
        sizes.stroke_width_dp = 4.0;
        assert_eq!(
            sizes.compact_value_label(AnnotationTool::Shape, PenKind::Normal),
            "4px"
        );
        sizes.mosaic_brush_radius_dp = 27.0;
        assert_eq!(
            sizes.hud_label(AnnotationTool::Mosaic, PenKind::Normal),
            "马赛克 27 px"
        );
        sizes.font_size_dp = 28.0;
        assert_eq!(
            sizes.hud_label(AnnotationTool::Text, PenKind::Normal),
            "字号 28 px"
        );
        sizes.badge_radius_dp = 16.0;
        assert_eq!(
            sizes.hud_label(AnnotationTool::Number, PenKind::Normal),
            "序号 16 px"
        );
        sizes.eraser_radius_dp = 22.0;
        assert_eq!(
            sizes.hud_label(AnnotationTool::Eraser, PenKind::Normal),
            "橡皮擦 22 px"
        );
        sizes.highlighter_width_dp = 18.0;
        assert_eq!(
            sizes.hud_label(AnnotationTool::Pen, PenKind::Highlighter),
            "荧光笔 18 px"
        );
    }

    #[test]
    fn tapered_arrow_polygon_handles_all_short_lengths_and_extreme_strokes_without_panic() {
        let lengths: Vec<f32> = (0..=40)
            .map(|n| n as f32)
            .chain([3.9, 4.0, 4.1, 5.0, 10.0, 15.0, 21.8, 21.82, 22.0, 120.0])
            .collect();
        let strokes = [
            -2.0_f32,
            0.0,
            0.5,
            1.0,
            2.2,
            3.6,
            5.6,
            12.0,
            20.0,
            40.0,
            f32::NAN,
            f32::INFINITY,
        ];

        for len in lengths {
            for sw in strokes {
                let res = build_tapered_arrow_polygon((10.0, 20.0), (10.0 + len, 20.0), sw);
                if len < 4.0 {
                    assert!(res.is_none(), "expected None for len={len}, sw={sw}");
                } else {
                    let pts = res.expect("valid arrow polygon");
                    for &(x, y) in &pts {
                        assert!(
                            x.is_finite() && y.is_finite(),
                            "non-finite vertex ({x}, {y}) for len={len}, sw={sw}"
                        );
                    }
                    // Tip vertex always equals `end`.
                    assert!((pts[3].0 - (10.0 + len)).abs() < 1e-3);
                    assert!((pts[3].1 - 20.0).abs() < 1e-3);
                    // Symmetric barbs across the shaft axis.
                    assert!(((pts[2].1 - 20.0) + (pts[4].1 - 20.0)).abs() < 1e-3);
                }
            }
        }

        // Non-finite endpoints return None safely.
        assert!(build_tapered_arrow_polygon((f32::NAN, 0.0), (20.0, 0.0), 3.0).is_none());
        assert!(build_tapered_arrow_polygon((0.0, 0.0), (f32::INFINITY, 0.0), 3.0).is_none());
    }

    #[test]
    fn operation_level_history_full_lifecycle_undo_redo_and_coalescing() {
        let mut hist = AnnotationHistory::new();
        let s0 = hist.snapshot();

        // 1. Add Arrow
        let arrow = Annotation::Arrow {
            start: (100.0, 100.0),
            end: (220.0, 100.0),
            color: ANNOTATION_PALETTE[0],
            stroke_width: 3.6,
        };
        hist.push(arrow);
        let s1 = hist.snapshot();

        // No-op snapshot commit must not push an empty undo frame or clear redo.
        assert!(!hist.commit_snapshot(hist.snapshot()));
        assert_eq!(hist.undo_len(), 1);
        assert_eq!(hist.redo_len(), 0);

        // 2. Move arrow endpoint
        let mut moved_tip = hist.items()[0].clone();
        if let Annotation::Arrow { end, .. } = &mut moved_tip {
            *end = (280.0, 140.0);
        }
        assert!(hist.replace_at(0, moved_tip));
        let s2 = hist.snapshot();

        // 3. Translate whole arrow
        let mut translated = hist.items()[0].clone();
        translated.translate(30.0, -15.0);
        assert!(hist.replace_at(0, translated));
        let s3 = hist.snapshot();

        // 4. Add Text and change color + font size + styles
        hist.push(Annotation::Text {
            origin: (50.0, 60.0),
            content: "初始文字".to_string(),
            color: ANNOTATION_PALETTE[0],
            font_size: 22.0,
            bold: false,
            italic: false,
            outline: false,
        });
        let s4 = hist.snapshot();

        let recolored_resized = Annotation::Text {
            origin: (50.0, 60.0),
            content: "初始文字".to_string(),
            color: ANNOTATION_PALETTE[5],
            font_size: 32.0,
            bold: true,
            italic: true,
            outline: true,
        };
        assert!(hist.replace_at(1, recolored_resized));
        let s5 = hist.snapshot();

        // 5. Double-click edit text content
        let edited_text = Annotation::Text {
            origin: (50.0, 60.0),
            content: "修改后的标注文字".to_string(),
            color: ANNOTATION_PALETTE[5],
            font_size: 32.0,
            bold: true,
            italic: true,
            outline: true,
        };
        assert!(hist.replace_at(1, edited_text));
        let s6 = hist.snapshot();

        // 6. Delete text annotation
        let removed = hist.remove_at(1).expect("delete text annotation");
        assert!(matches!(removed, Annotation::Text { .. }));
        let s7 = hist.snapshot();
        assert_eq!(s7.len(), 1);

        // Step-by-step Undo through every single state back to empty!
        let states = [s0, s1, s2, s3, s4, s5, s6, s7];
        for (step, expected) in states[..states.len() - 1].iter().rev().enumerate() {
            assert!(hist.undo().is_some());
            assert_eq!(hist.items(), expected.as_slice());
            assert_eq!(hist.redo_len(), step + 1);
        }
        assert!(!hist.can_undo());
        assert!(hist.undo().is_none());

        // Step-by-step Redo restoring every single state!
        for expected in &states[1..] {
            assert!(hist.redo().is_some());
            assert_eq!(hist.items(), expected.as_slice());
        }
        assert!(!hist.can_redo());
        assert_eq!(hist.redo_len(), 0);
        assert!(hist.redo().is_none());

        // Rapid consecutive nudges within merge window collapse to a single Undo step.
        let t0 = Instant::now();
        let before_burst = hist.snapshot();
        for step in 1..=5 {
            let before = hist.snapshot();
            let mut next = hist.items()[0].clone();
            next.translate(1.0, 0.0);
            *hist.items_mut().first_mut().unwrap() = next;
            assert!(hist.commit_snapshot_coalesced_at(
                before,
                0,
                HistoryMergeKind::Move,
                t0 + Duration::from_millis(step * 50),
            ));
        }
        assert_eq!(hist.undo_len(), 8); // only +1 frame for all 5 nudges
        assert!(hist.undo().is_some());
        assert_eq!(hist.items(), before_burst.as_slice());

        // Coalesced moves returning exactly to pre-burst state drop the dead Undo frame.
        let base_undo_len = hist.undo_len();
        let b1 = hist.snapshot();
        hist.items_mut()[0].translate(5.0, 0.0);
        hist.commit_snapshot_coalesced_at(b1, 0, HistoryMergeKind::Move, t0);
        let b2 = hist.snapshot();
        hist.items_mut()[0].translate(-5.0, 0.0);
        hist.commit_snapshot_coalesced_at(
            b2,
            0,
            HistoryMergeKind::Move,
            t0 + Duration::from_millis(40),
        );
        assert_eq!(hist.undo_len(), base_undo_len);

        // Hard cap at MAX_UNDO_STEPS (100).
        hist.clear();
        for i in 0..(MAX_UNDO_STEPS + 15) {
            hist.push(Annotation::NumberBadge {
                center: (i as f32, i as f32),
                number: i as u32 + 1,
                color: ANNOTATION_PALETTE[0],
                radius: 14.0,
            });
        }
        assert_eq!(hist.undo_len(), MAX_UNDO_STEPS);
    }

    #[test]
    fn hit_test_covers_arrow_text_rect_handles_badge_and_tool_filters() {
        let clip = ScreenRect::new(0, 0, 800, 600);
        let rect_ann = Annotation::Shape {
            kind: ShapeKind::Rect,
            style: ShapeStyle::Outline,
            rect: ScreenRect::new(100, 100, 260, 200),
            color: ANNOTATION_PALETTE[0],
            stroke_width: 3.6,
        };
        let arrow_ann = Annotation::Arrow {
            start: (300.0, 150.0),
            end: (450.0, 220.0),
            color: ANNOTATION_PALETTE[5],
            stroke_width: 3.6,
        };
        let text_ann = Annotation::Text {
            origin: (120.0, 280.0),
            content: "测试标注".to_string(),
            color: ANNOTATION_PALETTE[0],
            font_size: 22.0,
            bold: false,
            italic: false,
            outline: false,
        };
        let badge_ann = Annotation::NumberBadge {
            center: (520.0, 180.0),
            number: 1,
            color: ANNOTATION_PALETTE[1],
            radius: 14.0,
        };
        let items = vec![
            rect_ann.clone(),
            arrow_ann.clone(),
            text_ann.clone(),
            badge_ann.clone(),
        ];

        // Rect border hits, interior misses, and all 8 handles hit accurately.
        assert_eq!(
            hit_test_annotation(&items, 180.0, 102.0, 6.0, None, Some(clip)),
            Some(0)
        );
        assert_eq!(
            hit_test_annotation(&items, 180.0, 150.0, 6.0, None, Some(clip)),
            None
        );
        let r = ScreenRect::new(100, 100, 260, 200);
        for handle in ResizeHandle::ALL {
            let (hx, hy) = handle.anchor_point(r);
            assert_eq!(
                hit_test_annotation_handle(&rect_ann, hx as f32 + 1.0, hy as f32 - 1.0, 7.0),
                Some(AnnotationHandle::Rect(handle))
            );
        }

        // Arrow shaft hit, arrowhead hit, and both endpoints.
        assert_eq!(
            hit_test_annotation(&items, 375.0, 185.0, 6.0, None, Some(clip)),
            Some(1)
        );
        assert_eq!(
            hit_test_annotation_handle(&arrow_ann, 302.0, 148.0, 7.0),
            Some(AnnotationHandle::ArrowStart)
        );
        assert_eq!(
            hit_test_annotation_handle(&arrow_ann, 448.0, 221.0, 7.0),
            Some(AnnotationHandle::ArrowEnd)
        );
        assert_eq!(
            hit_test_annotation(
                &items,
                375.0,
                185.0,
                6.0,
                Some(AnnotationTool::Shape),
                Some(clip)
            ),
            None
        );
        assert_eq!(
            hit_test_annotation(
                &items,
                375.0,
                185.0,
                6.0,
                Some(AnnotationTool::Arrow),
                Some(clip)
            ),
            Some(1)
        );

        // Text bounding box hit & 4 corner handles + opposite-corner scaling.
        let t_bounds =
            text_annotation_bounds((120.0, 280.0), "测试标注", 22.0, false, false, Some(676));
        let (tcx, tcy) = t_bounds.center();
        assert_eq!(
            hit_test_annotation(&items, tcx as f32, tcy as f32, 6.0, None, Some(clip)),
            Some(2)
        );
        for corner in [
            ResizeHandle::NorthWest,
            ResizeHandle::NorthEast,
            ResizeHandle::SouthEast,
            ResizeHandle::SouthWest,
        ] {
            let (hx, hy) = corner.anchor_point(t_bounds);
            assert_eq!(
                hit_test_annotation_handle_with_clip(
                    &items[2],
                    hx as f32,
                    hy as f32,
                    7.0,
                    Some(clip)
                ),
                Some(AnnotationHandle::TextCorner(corner))
            );
        }
        let (se_x, se_y) = ResizeHandle::SouthEast.anchor_point(t_bounds);
        let (scaled_origin, scaled_fs, scaled_dp) = scale_text_annotation_with_corner(
            (120.0, 280.0),
            "测试标注",
            22.0,
            false,
            false,
            ResizeHandle::SouthEast,
            (
                se_x as f32 + t_bounds.width() as f32,
                se_y as f32 + t_bounds.height() as f32,
            ),
            1.0,
            Some(clip),
        );
        assert!((scaled_origin.0 - 120.0).abs() < 1.0);
        assert!((scaled_origin.1 - 280.0).abs() < 1.0);
        assert!(scaled_fs > 36.0 && scaled_dp <= FONT_SIZE_MAX_DP);

        // NW corner scaling near top-left edge strictly clamps inside clip_rect and stays height-stable.
        let near_edge_origin = (clip.left as f32 + 24.0, clip.top as f32 + 20.0);
        let long_text = "这是一段会在选区边界附近缩放自动折行的多行文本测试内容";
        let (nw_origin, nw_fs, _) = scale_text_annotation_with_corner(
            near_edge_origin,
            long_text,
            20.0,
            false,
            false,
            ResizeHandle::NorthWest,
            (clip.left as f32 - 300.0, clip.top as f32 - 300.0),
            1.0,
            Some(clip),
        );
        let nw_bounds = text_annotation_bounds(
            nw_origin,
            long_text,
            nw_fs,
            false,
            false,
            text_max_width_for_clip(nw_origin, Some(clip)),
        );
        assert!(
            nw_bounds.left >= clip.left + TEXT_EDIT_EDGE_PAD_PX,
            "NW scaling must clamp left inside clip: {nw_bounds:?} vs {clip:?}"
        );
        assert!(
            nw_bounds.top >= clip.top + TEXT_EDIT_EDGE_PAD_PX,
            "NW scaling must clamp top inside clip: {nw_bounds:?} vs {clip:?}"
        );
        assert!(
            nw_bounds.right <= clip.right - TEXT_EDIT_EDGE_PAD_PX,
            "NW scaling must clamp right inside clip: {nw_bounds:?} vs {clip:?}"
        );
        assert!(
            nw_bounds.bottom <= clip.bottom - TEXT_EDIT_EDGE_PAD_PX,
            "NW scaling must clamp bottom inside clip: {nw_bounds:?} vs {clip:?}"
        );
        assert_eq!(
            hit_test_annotation(
                &items,
                tcx as f32,
                tcy as f32,
                6.0,
                Some(AnnotationTool::Arrow),
                Some(clip)
            ),
            None
        );

        // Badge hit and topmost-first priority.
        assert_eq!(
            hit_test_annotation(&items, 525.0, 184.0, 6.0, None, Some(clip)),
            Some(3)
        );
        let mut stacked = items.clone();
        stacked.push(Annotation::NumberBadge {
            center: (522.0, 182.0),
            number: 2,
            color: ANNOTATION_PALETTE[2],
            radius: 14.0,
        });
        assert_eq!(
            hit_test_annotation(&stacked, 522.0, 182.0, 6.0, None, Some(clip)),
            Some(4)
        );

        // 15-degree snapping keeps vector length and lands on exact 0° / 45° multiples.
        let snapped = snap_arrow_angle_15((10.0, 10.0), (110.0, 14.0));
        assert!((snapped.0 - 110.08).abs() < 0.2);
        assert!((snapped.1 - 10.0).abs() < 0.2);

        // Square resize preserves exact aspect ratio inside bounds.
        let sq = resize_rect_annotation_with_handle(
            ScreenRect::new(100, 100, 200, 200),
            ResizeHandle::SouthEast,
            280,
            230,
            clip,
            6,
            true,
        );
        assert_eq!(sq.width(), sq.height());
        assert_eq!(sq.width(), 180);
    }

    #[test]
    fn incremental_mosaic_segment_blur_avoids_double_blur_and_reports_tight_roi() {
        let mut src = Pixmap::new(128, 128).expect("src");
        for y in 0..128 {
            for x in 0..128 {
                let idx = (y * 128 + x) * 4;
                let v = if ((x / 2) + (y / 2)) % 2 == 0 {
                    255u8
                } else {
                    0u8
                };
                src.data_mut()[idx..idx + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let mut dst_inc = src.clone();
        let pts = [(30.0f32, 64.0), (42.0, 64.0), (54.0, 64.0), (66.0, 64.0)];
        let roi0 = apply_mosaic_segment_from_source(
            &src,
            &mut dst_inc,
            MosaicMode::Blur,
            14.0,
            12,
            &pts[0..1],
            0,
            0,
        )
        .expect("dot roi");
        assert!(roi0.width() < 40 && roi0.height() < 40);

        for i in 1..pts.len() {
            let roi = apply_mosaic_segment_from_source(
                &src,
                &mut dst_inc,
                MosaicMode::Blur,
                14.0,
                12,
                &pts[i - 1..=i],
                0,
                0,
            )
            .expect("segment roi");
            assert!(roi.width() < 60 && roi.height() < 40);
        }

        // Re-applying an identical overlapping segment from pristine `src` must yield identical pixels.
        let snapshot_before = dst_inc.data().to_vec();
        let _ = apply_mosaic_segment_from_source(
            &src,
            &mut dst_inc,
            MosaicMode::Blur,
            14.0,
            12,
            &pts[1..=2],
            0,
            0,
        );
        assert_eq!(dst_inc.data(), snapshot_before.as_slice());

        // Far corner outside stroke remains bit-identical to `src`.
        let corner = (120 * 128 + 120) * 4;
        assert_eq!(
            &dst_inc.data()[corner..corner + 4],
            &src.data()[corner..corner + 4]
        );
    }

    #[test]
    fn ellipse_filled_shape_and_freehand_pen_hit_tests_and_rendering() {
        let clip = ScreenRect::new(0, 0, 160, 120);
        let ellipse_outline = Annotation::Shape {
            kind: ShapeKind::Ellipse,
            style: ShapeStyle::Outline,
            rect: ScreenRect::new(20, 20, 120, 80),
            color: ANNOTATION_PALETTE[5],
            stroke_width: 3.0,
        };
        let ellipse_filled = Annotation::Shape {
            kind: ShapeKind::Ellipse,
            style: ShapeStyle::Filled,
            rect: ScreenRect::new(20, 20, 120, 80),
            color: ANNOTATION_PALETTE[0],
            stroke_width: 3.0,
        };
        let pen_stroke = Annotation::Pen {
            kind: PenKind::Normal,
            color: ANNOTATION_PALETTE[3],
            stroke_width: 4.0,
            points: vec![(10.0, 100.0), (80.0, 100.0), (140.0, 60.0)],
        };
        let highlighter = Annotation::Pen {
            kind: PenKind::Highlighter,
            color: ANNOTATION_PALETTE[2],
            stroke_width: 16.0,
            points: vec![(10.0, 50.0), (150.0, 50.0)],
        };

        // Outline ellipse hits perimeter, misses center and outer corner.
        assert!(hit_test_annotation_body(
            &ellipse_outline,
            70.0,
            21.0,
            6.0,
            Some(clip)
        ));
        assert!(!hit_test_annotation_body(
            &ellipse_outline,
            70.0,
            50.0,
            6.0,
            Some(clip)
        ));
        assert!(!hit_test_annotation_body(
            &ellipse_outline,
            20.0,
            20.0,
            6.0,
            Some(clip)
        ));

        // Filled ellipse hits center and perimeter, misses far corner.
        assert!(hit_test_annotation_body(
            &ellipse_filled,
            70.0,
            50.0,
            6.0,
            Some(clip)
        ));
        assert!(!hit_test_annotation_body(
            &ellipse_filled,
            20.0,
            20.0,
            4.0,
            Some(clip)
        ));

        // Freehand pen hits near polyline and misses far away.
        assert!(hit_test_annotation_body(
            &pen_stroke,
            45.0,
            102.0,
            6.0,
            Some(clip)
        ));
        assert!(hit_test_annotation_body(
            &pen_stroke,
            110.0,
            80.0,
            6.0,
            Some(clip)
        ));
        assert!(!hit_test_annotation_body(
            &pen_stroke,
            140.0,
            20.0,
            6.0,
            Some(clip)
        ));

        // Highlighter overlays translucently without hiding underlying dark text pixels.
        let mut base = Pixmap::new(160, 120).expect("base");
        base.fill(Color::WHITE);
        // Dark horizontal stripe simulating black document text at y=50.
        for x in 20..140 {
            let idx = (50 * 160 + x) * 4;
            base.data_mut()[idx..idx + 4].copy_from_slice(&[20, 20, 20, 255]);
        }
        let (rgba, w, h) =
            render_final_cropped_rgba(&base, 0, 0, clip, &[highlighter, ellipse_filled])
                .expect("render");
        assert_eq!((w, h), (160, 120));
        // Under highlighter at (15, 50) (outside ellipse): white background becomes tinted yellow.
        let hl_idx = (50 * 160 + 15) * 4;
        assert!(rgba[hl_idx] > 230 && rgba[hl_idx + 2] < 200);
        // Center of filled red ellipse at (70, 50) is opaque coral red.
        let ef_idx = (50 * 160 + 70) * 4;
        assert!(rgba[ef_idx] > 200 && rgba[ef_idx + 1] < 80);
        // Pixel at (130, 50) has yellow highlighter OVER dark text -> still noticeably dark (< 140 luminance)!
        let txt_idx = (50 * 160 + 130) * 4;
        let luma = 0.299 * f32::from(rgba[txt_idx])
            + 0.587 * f32::from(rgba[txt_idx + 1])
            + 0.114 * f32::from(rgba[txt_idx + 2]);
        assert!(
            luma < 140.0,
            "highlighter must not obscure dark text, got luma={luma}"
        );
    }

    #[test]
    fn eraser_restores_clean_base_pixels_respects_order_bounds_and_undo_redo() {
        let mut base = Pixmap::new(120, 100).expect("base");
        // Unique gradient base image so restoring exact pixels is strictly verifiable.
        for y in 0..100u32 {
            for x in 0..120u32 {
                let idx = ((y * 120 + x) * 4) as usize;
                base.data_mut()[idx..idx + 4].copy_from_slice(&[
                    (x * 2) as u8,
                    (y * 2) as u8,
                    180,
                    255,
                ]);
            }
        }
        let sel = ScreenRect::new(10, 10, 110, 90);
        let mut hist = AnnotationHistory::new();
        // 1. Red filled rectangle covering selection center.
        hist.push(Annotation::Shape {
            kind: ShapeKind::Rect,
            style: ShapeStyle::Filled,
            rect: ScreenRect::new(20, 20, 90, 75),
            color: ANNOTATION_PALETTE[0],
            stroke_width: 3.0,
        });
        // 2. Smudge eraser cutting across (40, 45) -> (70, 45).
        hist.push(Annotation::Eraser {
            brush_radius: 10.0,
            points: vec![(40.0, 45.0), (70.0, 45.0)],
        });
        // 3. Blue solid line drawn AFTER eraser across (55, 30) -> (55, 65): must remain visible!
        hist.push(Annotation::Pen {
            kind: PenKind::Normal,
            color: ANNOTATION_PALETTE[5],
            stroke_width: 4.0,
            points: vec![(55.0, 30.0), (55.0, 65.0)],
        });

        let (rgba, w, h) =
            render_final_cropped_rgba(&base, 0, 0, sel, hist.items()).expect("render crop");
        assert_eq!((w, h), (100, 80));

        // Erased point (44, 45) in virtual coords -> (34, 35) in crop coords must EXACTLY match base!
        let crop_idx = (35 * 100 + 34) * 4;
        let base_idx = (45 * 120 + 44) * 4;
        assert_eq!(
            &rgba[crop_idx..crop_idx + 4],
            &base.data()[base_idx..base_idx + 4],
            "erased interior must restore pristine base pixel"
        );

        // Non-erased red rect point (30, 25) -> (20, 15) remains coral red.
        let red_idx = (15 * 100 + 20) * 4;
        assert!(rgba[red_idx] > 200 && rgba[red_idx + 1] < 90);

        // Pen stroke drawn AFTER eraser at (55, 45) -> (45, 35) remains blue!
        let blue_idx = (35 * 100 + 45) * 4;
        assert!(rgba[blue_idx + 2] > 200 && rgba[blue_idx] < 90);

        // Undo pen then undo eraser -> point (44, 45) returns to coral red!
        hist.undo();
        hist.undo();
        let (rgba_undone, _, _) =
            render_final_cropped_rgba(&base, 0, 0, sel, hist.items()).expect("render undone");
        assert!(rgba_undone[crop_idx] > 200 && rgba_undone[crop_idx + 1] < 90);

        // Redo eraser -> point (44, 45) restores base pixel again!
        hist.redo();
        let (rgba_redone, _, _) =
            render_final_cropped_rgba(&base, 0, 0, sel, hist.items()).expect("render redone");
        assert_eq!(
            &rgba_redone[crop_idx..crop_idx + 4],
            &base.data()[base_idx..base_idx + 4]
        );

        // Clipping guarantee: eraser centered near selection edge never alters outside pixels.
        let mut dst = base.clone();
        let modified =
            apply_eraser_stroke_from_base(&base, 0, 0, &mut dst, 30.0, &[(10.0, 10.0)], 0, 0, sel)
                .expect("modified roi");
        assert!(modified.left >= sel.left && modified.top >= sel.top);
        assert!(modified.right <= sel.right && modified.bottom <= sel.bottom);

        // Object eraser hit-tests Mosaic strokes and ignores invisible Eraser strokes.
        let mixed = vec![
            Annotation::Mosaic {
                mode: MosaicMode::Pixelate,
                brush_radius: 14.0,
                block_size: 8,
                points: vec![(30.0, 30.0), (50.0, 30.0)],
            },
            Annotation::Eraser {
                brush_radius: 14.0,
                points: vec![(40.0, 30.0)],
            },
        ];
        assert_eq!(
            hit_test_annotation_for_eraser(&mixed, 40.0, 30.0, 6.0, Some(sel)),
            Some(0)
        );
    }

    #[test]
    fn text_bold_italic_outline_attributes_render_and_differentiate() {
        let mut base = Pixmap::new(220, 80).expect("base");
        base.fill(Color::from_rgba8(140, 150, 165, 255));
        let sel = ScreenRect::new(0, 0, 220, 80);

        let plain = Annotation::Text {
            origin: (16.0, 18.0),
            content: "Rete 标注".to_string(),
            color: ANNOTATION_PALETTE[0],
            font_size: 24.0,
            bold: false,
            italic: false,
            outline: false,
        };
        let styled = Annotation::Text {
            origin: (16.0, 18.0),
            content: "Rete 标注".to_string(),
            color: ANNOTATION_PALETTE[0],
            font_size: 24.0,
            bold: true,
            italic: true,
            outline: true,
        };

        let (plain_rgba, _, _) =
            render_final_cropped_rgba(&base, 0, 0, sel, &[plain]).expect("plain");
        let (styled_rgba, _, _) =
            render_final_cropped_rgba(&base, 0, 0, sel, &[styled]).expect("styled");
        assert_ne!(plain_rgba, styled_rgba);

        // Outlined red text on neutral gray must produce bright white halo pixels (>230 RGB).
        let white_halo_pixels = styled_rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 225 && px[1] > 225 && px[2] > 225)
            .count();
        assert!(
            white_halo_pixels > 40,
            "expected crisp white outline halo pixels, got {white_halo_pixels}"
        );
    }
}

//! Anti-aliased vector icon renderer (`tiny-skia`) for the native Win32 screenshot floating toolbar.
//!
//! Strictly follows AGENTS.md Section 3 visual rules:
//! - Unified Lucide-inspired linear icon geometry (`1.75px` stroke, round caps & joins).
//! - Clean 24x24 design coordinate grid scaled cleanly to the active monitor's DPI.
//! - Seamless rounded pill + triangular anchor pointer paths with soft multi-layer shadows.

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform,
};

use super::geometry::{ScreenRect, ToolbarAction};

/// Builds an anti-aliased rounded rectangle path inside `(x, y, w, h)` with corner radius `r`.
pub fn build_rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
    let k = r * 0.552_284_8; // cubic bezier circle approximation constant
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    if r > 0.0 {
        pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    }
    pb.line_to(x + w, y + h - r);
    if r > 0.0 {
        pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    }
    pb.line_to(x + r, y + h);
    if r > 0.0 {
        pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    }
    pb.line_to(x, y + r);
    if r > 0.0 {
        pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    }
    pb.close();
    pb.finish()
}

/// Builds a unified rounded rectangle path merged seamlessly with a triangular anchor pointer
/// pointing UP from the top edge (`pointer_on_top = true`) or DOWN from the bottom edge (`false`).
/// Drawing fill and stroke from one single path guarantees zero border seam at the triangle base.
#[allow(clippy::too_many_arguments)]
pub fn build_pill_with_pointer_path(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    pointer_x: f32,
    pointer_on_top: bool,
    ptr_half_w: f32,
    ptr_h: f32,
) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
    let min_px = x + r + ptr_half_w + 1.0;
    let max_px = x + w - r - ptr_half_w - 1.0;
    if ptr_h <= 0.5 || ptr_half_w <= 0.5 || min_px > max_px {
        return build_rounded_rect_path(x, y, w, h, r);
    }
    let px = pointer_x.clamp(min_px, max_px);
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    if pointer_on_top {
        pb.line_to(px - ptr_half_w, y);
        pb.line_to(px, y - ptr_h);
        pb.line_to(px + ptr_half_w, y);
    }
    pb.line_to(x + w - r, y);
    if r > 0.0 {
        pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    }
    pb.line_to(x + w, y + h - r);
    if r > 0.0 {
        pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    }
    if !pointer_on_top {
        pb.line_to(px + ptr_half_w, y + h);
        pb.line_to(px, y + h + ptr_h);
        pb.line_to(px - ptr_half_w, y + h);
    }
    pb.line_to(x + r, y + h);
    if r > 0.0 {
        pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    }
    pb.line_to(x, y + r);
    if r > 0.0 {
        pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    }
    pb.close();
    pb.finish()
}

/// Builds an anti-aliased ellipse path inscribed inside `(x, y, w, h)`.
pub fn build_ellipse_path(x: f32, y: f32, w: f32, h: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let rx = w * 0.5;
    let ry = h * 0.5;
    let cx = x + rx;
    let cy = y + ry;
    let kx = rx * 0.552_284_8;
    let ky = ry * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(cx, y);
    pb.cubic_to(cx + kx, y, x + w, cy - ky, x + w, cy);
    pb.cubic_to(x + w, cy + ky, cx + kx, y + h, cx, y + h);
    pb.cubic_to(cx - kx, y + h, x, cy + ky, x, cy);
    pb.cubic_to(x, cy - ky, cx - kx, y, cx, y);
    pb.close();
    pb.finish()
}

pub fn fill_rounded_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    color: Color,
) {
    let Some(path) = build_rounded_rect_path(x, y, w, h, radius) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn stroke_rounded_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    stroke_w: f32,
    color: Color,
) {
    let Some(path) = build_rounded_rect_path(x, y, w, h, radius) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width: stroke_w,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

/// Draws a soft multi-layer Slate elevation shadow behind floating pills (toolbar, sub-bar, magnifier).
pub fn draw_floating_shadow(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    scale: f32,
) {
    let layers = [
        (6.0, 5.0, 0.045f32),
        (3.5, 3.0, 0.07),
        (1.5, 1.5, 0.09),
        (0.5, 0.5, 0.06),
    ];
    for (spread, dy, alpha) in layers {
        let sp = spread * scale;
        let oy = dy * scale;
        fill_rounded_rect(
            pixmap,
            x - sp,
            y - sp * 0.35 + oy,
            w + sp * 2.0,
            h + sp * 1.45,
            radius + sp * 0.55,
            Color::from_rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, alpha)
                .unwrap_or(Color::BLACK),
        );
    }
}

/// Draws a refined floating pill with a seamless triangular pointer anchor, soft layered shadow,
/// pure-white translucent surface (`rgba(255,255,255,0.97)`), and crisp `1px` `#CBD5E1` border.
#[allow(clippy::too_many_arguments)]
pub fn draw_subbar_pill_with_pointer(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    pointer_x: f32,
    pointer_on_top: bool,
    scale: f32,
) {
    let ptr_hw = 6.0 * scale;
    let ptr_h = 5.5 * scale;
    draw_floating_shadow(pixmap, x, y, w, h, radius, scale);
    let Some(path) = build_pill_with_pointer_path(
        x + 0.5,
        y + 0.5,
        (w - 1.0).max(1.0),
        (h - 1.0).max(1.0),
        radius,
        pointer_x,
        pointer_on_top,
        ptr_hw,
        ptr_h,
    ) else {
        return;
    };
    let mut fill = Paint::default();
    fill.set_color(Color::from_rgba8(255, 255, 255, 247));
    fill.anti_alias = true;
    pixmap.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);

    let mut border = Paint::default();
    border.set_color(Color::from_rgba8(203, 213, 225, 238));
    border.anti_alias = true;
    let stroke = Stroke {
        width: (1.0 * scale).max(1.0),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &border, &stroke, Transform::identity(), None);
}

/// Draws the Lucide-style anti-aliased vector icon for `action` centered inside `btn_rect`
/// (converted to canvas-local coordinates via `origin_x, origin_y`).
pub fn draw_toolbar_icon(
    pixmap: &mut Pixmap,
    action: ToolbarAction,
    btn_rect: ScreenRect,
    origin_x: i32,
    origin_y: i32,
    scale: f32,
    color: Color,
) {
    let icon_size = 16.5 * scale;
    let cx = (btn_rect.left - origin_x) as f32 + btn_rect.width() as f32 * 0.5;
    let cy = (btn_rect.top - origin_y) as f32 + btn_rect.height() as f32 * 0.5;
    let x0 = cx - icon_size * 0.5;
    let y0 = cy - icon_size * 0.5;
    let k = icon_size / 24.0;

    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;

    let base_sw: f32 = if action.is_primary() { 2.05 } else { 1.75 };
    // Stroke is evaluated in the 24x24 icon design space via Transform `t`.
    let stroke = Stroke {
        width: base_sw.max(1.25 / k.max(0.2)),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };

    let t = Transform::from_scale(k, k).post_translate(x0, y0);
    let draw_stroke = |pm: &mut Pixmap, path: Option<Path>| {
        if let Some(p) = path {
            pm.stroke_path(&p, &paint, &stroke, t, None);
        }
    };
    let draw_fill = |pm: &mut Pixmap, path: Option<Path>| {
        if let Some(p) = path {
            pm.fill_path(&p, &paint, FillRule::Winding, t, None);
        }
    };

    match action {
        ToolbarAction::ToolShape => {
            // Refined Lucide-inspired Shapes combo: rounded square (top-left) + crisp circle (bottom-right)
            draw_stroke(pixmap, build_rounded_rect_path(3.2, 3.2, 9.6, 9.6, 2.0));
            let mut pb = PathBuilder::new();
            pb.push_circle(16.6, 16.6, 4.5);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::ToolArrow => {
            // Lucide ArrowUpRight
            let mut pb = PathBuilder::new();
            pb.move_to(5.2, 18.8);
            pb.line_to(18.8, 5.2);
            pb.move_to(10.0, 5.2);
            pb.line_to(18.8, 5.2);
            pb.line_to(18.8, 14.0);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::ToolPen => {
            // Lucide Pencil (crisp diagonal pen silhouette + collar)
            let mut pb = PathBuilder::new();
            pb.move_to(16.8, 3.6);
            pb.line_to(20.4, 7.2);
            pb.line_to(8.4, 19.2);
            pb.line_to(3.6, 20.4);
            pb.line_to(4.8, 15.6);
            pb.close();
            pb.move_to(14.2, 6.2);
            pb.line_to(17.8, 9.8);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::ToolNumber => {
            // Circle + crisp centered numeral "1"
            let mut pb = PathBuilder::new();
            pb.push_circle(12.0, 12.0, 9.0);
            draw_stroke(pixmap, pb.finish());
            let mut num = PathBuilder::new();
            num.move_to(10.2, 9.3);
            num.line_to(12.2, 7.6);
            num.line_to(12.2, 16.4);
            num.move_to(10.0, 16.4);
            num.line_to(14.4, 16.4);
            draw_stroke(pixmap, num.finish());
        }
        ToolbarAction::ToolMosaic => {
            // Clean 3x3 mosaic grid (outer border + alternating crisp filled tiles)
            draw_stroke(pixmap, build_rounded_rect_path(3.5, 3.5, 17.0, 17.0, 2.5));
            let tiles = [
                (6.3, 6.3),
                (13.9, 6.3),
                (10.1, 10.1),
                (6.3, 13.9),
                (13.9, 13.9),
            ];
            for (tx, ty) in tiles {
                draw_fill(pixmap, build_rounded_rect_path(tx, ty, 3.8, 3.8, 0.75));
            }
        }
        ToolbarAction::ToolText => {
            // Lucide Type
            let mut pb = PathBuilder::new();
            pb.move_to(5.0, 7.2);
            pb.line_to(5.0, 5.0);
            pb.line_to(19.0, 5.0);
            pb.line_to(19.0, 7.2);
            pb.move_to(12.0, 5.0);
            pb.line_to(12.0, 19.2);
            pb.move_to(8.6, 19.2);
            pb.line_to(15.4, 19.2);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::ToolEraser => {
            // Lucide Eraser (mathematically exact angled rubber eraser + base rule)
            let mut pb = PathBuilder::new();
            pb.move_to(7.2, 19.2);
            pb.line_to(3.8, 15.8);
            pb.line_to(13.8, 5.8);
            pb.line_to(19.4, 11.4);
            pb.line_to(11.6, 19.2);
            pb.close();
            pb.move_to(8.8, 10.8);
            pb.line_to(14.4, 16.4);
            pb.move_to(7.2, 19.2);
            pb.line_to(20.2, 19.2);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::Undo => {
            // Lucide Undo2
            let mut pb = PathBuilder::new();
            pb.move_to(9.0, 14.0);
            pb.line_to(4.0, 9.0);
            pb.line_to(9.0, 4.0);
            pb.move_to(4.0, 9.0);
            pb.line_to(14.5, 9.0);
            pb.cubic_to(18.5, 9.0, 20.0, 11.2, 20.0, 14.2);
            pb.cubic_to(20.0, 17.2, 18.2, 19.2, 14.5, 19.2);
            pb.line_to(11.0, 19.2);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::Redo => {
            // Lucide Redo2
            let mut pb = PathBuilder::new();
            pb.move_to(15.0, 14.0);
            pb.line_to(20.0, 9.0);
            pb.line_to(15.0, 4.0);
            pb.move_to(20.0, 9.0);
            pb.line_to(9.5, 9.0);
            pb.cubic_to(5.5, 9.0, 4.0, 11.2, 4.0, 14.2);
            pb.cubic_to(4.0, 17.2, 5.8, 19.2, 9.5, 19.2);
            pb.line_to(13.0, 19.2);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::ScrollCapture => {
            // Clean long-page top rule + downward double-chevron scroll symbol
            let mut pb = PathBuilder::new();
            pb.move_to(6.0, 4.2);
            pb.line_to(18.0, 4.2);
            pb.move_to(12.0, 8.2);
            pb.line_to(12.0, 19.4);
            pb.move_to(8.0, 15.6);
            pb.line_to(12.0, 19.6);
            pb.line_to(16.0, 15.6);
            pb.move_to(8.5, 10.8);
            pb.line_to(12.0, 14.3);
            pb.line_to(15.5, 10.8);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::Ocr => {
            // Lucide ScanText: 4 corner scan brackets + 3 crisp text lines
            let mut pb = PathBuilder::new();
            pb.move_to(3.5, 7.5);
            pb.line_to(3.5, 5.0);
            pb.cubic_to(3.5, 4.1, 4.1, 3.5, 5.0, 3.5);
            pb.line_to(7.5, 3.5);

            pb.move_to(16.5, 3.5);
            pb.line_to(19.0, 3.5);
            pb.cubic_to(19.9, 3.5, 20.5, 4.1, 20.5, 5.0);
            pb.line_to(20.5, 7.5);

            pb.move_to(20.5, 16.5);
            pb.line_to(20.5, 19.0);
            pb.cubic_to(20.5, 19.9, 19.9, 20.5, 19.0, 20.5);
            pb.line_to(16.5, 20.5);

            pb.move_to(7.5, 20.5);
            pb.line_to(5.0, 20.5);
            pb.cubic_to(4.1, 20.5, 3.5, 19.9, 3.5, 19.0);
            pb.line_to(3.5, 16.5);

            pb.move_to(7.5, 9.0);
            pb.line_to(16.5, 9.0);
            pb.move_to(7.5, 12.5);
            pb.line_to(16.5, 12.5);
            pb.move_to(7.5, 16.0);
            pb.line_to(13.0, 16.0);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::Pin => {
            // Lucide Pin
            let mut pb = PathBuilder::new();
            pb.move_to(12.0, 16.8);
            pb.line_to(12.0, 21.0);
            pb.move_to(9.0, 10.6);
            pb.line_to(6.0, 14.6);
            pb.line_to(6.0, 16.6);
            pb.line_to(18.0, 16.6);
            pb.line_to(18.0, 14.6);
            pb.line_to(15.0, 10.6);
            pb.line_to(15.0, 5.4);
            pb.line_to(16.8, 3.8);
            pb.line_to(7.2, 3.8);
            pb.line_to(9.0, 5.4);
            pb.close();
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::SendToChat => {
            // Lucide Send
            let mut pb = PathBuilder::new();
            pb.move_to(20.5, 3.5);
            pb.line_to(10.5, 13.5);
            pb.move_to(20.5, 3.5);
            pb.line_to(14.0, 20.5);
            pb.line_to(10.5, 13.5);
            pb.line_to(3.5, 10.0);
            pb.close();
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::Save => {
            // Lucide Download
            let mut pb = PathBuilder::new();
            pb.move_to(12.0, 4.0);
            pb.line_to(12.0, 15.0);
            pb.move_to(7.5, 10.5);
            pb.line_to(12.0, 15.0);
            pb.line_to(16.5, 10.5);
            pb.move_to(4.0, 16.0);
            pb.line_to(4.0, 18.4);
            pb.cubic_to(4.0, 19.3, 4.7, 20.0, 5.6, 20.0);
            pb.line_to(18.4, 20.0);
            pb.cubic_to(19.3, 20.0, 20.0, 19.3, 20.0, 18.4);
            pb.line_to(20.0, 16.0);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::Cancel => {
            // Lucide X
            let mut pb = PathBuilder::new();
            pb.move_to(6.2, 6.2);
            pb.line_to(17.8, 17.8);
            pb.move_to(17.8, 6.2);
            pb.line_to(6.2, 17.8);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::CopyPrimary => {
            // Crisp Checkmark (primary confirm & copy to clipboard)
            let mut pb = PathBuilder::new();
            pb.move_to(4.6, 12.6);
            pb.line_to(9.8, 17.8);
            pb.line_to(19.6, 7.0);
            draw_stroke(pixmap, pb.finish());
        }
    }
}

/// Secondary style sub-bar compact vector icons (all drawn on the unified 24x24 Lucide grid).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubBarIcon {
    RectOutline,
    EllipseOutline,
    StyleOutline,
    StyleFilled,
    PenBrush,
    Highlighter,
    MosaicPixelate,
    MosaicBlur,
    EraserSmudge,
    EraserObject,
    TextBold,
    TextItalic,
    TextOutline,
    StepMinus,
    StepPlus,
}

/// Draws a refined `SubBarIcon` centered inside `rect` (or anchored at `(cx, cy)` via helper).
#[allow(clippy::too_many_arguments)]
pub fn draw_subbar_icon_at(
    pixmap: &mut Pixmap,
    icon: SubBarIcon,
    cx: f32,
    cy: f32,
    icon_size: f32,
    color: Color,
) {
    let x0 = cx - icon_size * 0.5;
    let y0 = cy - icon_size * 0.5;
    let k = icon_size / 24.0;

    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;

    let stroke = Stroke {
        width: (1.85_f32).max(1.2 / k.max(0.2)),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };

    let t = Transform::from_scale(k, k).post_translate(x0, y0);
    let draw_stroke = |pm: &mut Pixmap, path: Option<Path>| {
        if let Some(p) = path {
            pm.stroke_path(&p, &paint, &stroke, t, None);
        }
    };
    let draw_fill = |pm: &mut Pixmap, path: Option<Path>| {
        if let Some(p) = path {
            pm.fill_path(&p, &paint, FillRule::Winding, t, None);
        }
    };

    match icon {
        SubBarIcon::RectOutline => {
            draw_stroke(pixmap, build_rounded_rect_path(3.5, 5.2, 17.0, 13.6, 2.2));
        }
        SubBarIcon::EllipseOutline => {
            draw_stroke(pixmap, build_ellipse_path(3.2, 5.2, 17.6, 13.6));
        }
        SubBarIcon::StyleOutline => {
            draw_stroke(pixmap, build_rounded_rect_path(4.5, 4.5, 15.0, 15.0, 2.6));
        }
        SubBarIcon::StyleFilled => {
            draw_fill(pixmap, build_rounded_rect_path(4.5, 4.5, 15.0, 15.0, 2.6));
        }
        SubBarIcon::PenBrush => {
            let mut pb = PathBuilder::new();
            pb.move_to(16.6, 3.8);
            pb.line_to(20.2, 7.4);
            pb.line_to(8.4, 19.2);
            pb.line_to(3.8, 20.2);
            pb.line_to(4.8, 15.6);
            pb.close();
            pb.move_to(14.0, 6.4);
            pb.line_to(17.6, 10.0);
            draw_stroke(pixmap, pb.finish());
        }
        SubBarIcon::Highlighter => {
            // Chiseled highlighter marker + bold underline highlight stroke
            let mut pb = PathBuilder::new();
            pb.move_to(6.2, 13.2);
            pb.line_to(14.6, 4.8);
            pb.line_to(19.2, 9.4);
            pb.line_to(10.8, 17.8);
            pb.close();
            pb.move_to(4.0, 18.8);
            pb.line_to(6.2, 13.2);
            pb.line_to(10.8, 17.8);
            pb.line_to(7.8, 19.4);
            pb.close();
            draw_stroke(pixmap, pb.finish());
            // Soft translucent highlight bar along bottom baseline
            if let Some(bar) = build_rounded_rect_path(10.2, 17.8, 10.2, 3.2, 1.4) {
                let mut hp = Paint::default();
                let mut hc = color;
                hc.set_alpha((hc.alpha() * 0.45).clamp(0.18, 0.55));
                hp.set_color(hc);
                hp.anti_alias = true;
                pixmap.fill_path(&bar, &hp, FillRule::Winding, t, None);
            }
        }
        SubBarIcon::MosaicPixelate => {
            // Crisp 3x3 pixel mosaic checkerboard (strong primary + soft secondary tiles)
            let dark_tiles = [
                (4.0, 4.0),
                (14.6, 4.0),
                (9.3, 9.3),
                (4.0, 14.6),
                (14.6, 14.6),
            ];
            let soft_tiles = [(9.3, 4.0), (4.0, 9.3), (14.6, 9.3), (9.3, 14.6)];
            let mut soft = Paint::default();
            let mut sc = color;
            sc.set_alpha((sc.alpha() * 0.34).clamp(0.12, 0.45));
            soft.set_color(sc);
            soft.anti_alias = true;
            for (tx, ty) in soft_tiles {
                if let Some(p) = build_rounded_rect_path(tx, ty, 5.0, 5.0, 0.9) {
                    pixmap.fill_path(&p, &soft, FillRule::Winding, t, None);
                }
            }
            for (tx, ty) in dark_tiles {
                draw_fill(pixmap, build_rounded_rect_path(tx, ty, 5.0, 5.0, 0.9));
            }
        }
        SubBarIcon::MosaicBlur => {
            // Lucide Droplet (smooth soft blur symbol) + inner specular highlight curve
            let mut pb = PathBuilder::new();
            pb.move_to(12.0, 3.0);
            pb.cubic_to(12.0, 3.0, 18.6, 10.2, 18.6, 14.2);
            pb.cubic_to(18.6, 17.85, 15.65, 20.8, 12.0, 20.8);
            pb.cubic_to(8.35, 20.8, 5.4, 17.85, 5.4, 14.2);
            pb.cubic_to(5.4, 10.2, 12.0, 3.0, 12.0, 3.0);
            pb.close();
            draw_stroke(pixmap, pb.finish());
            let mut shimmer = PathBuilder::new();
            shimmer.move_to(9.2, 14.5);
            shimmer.cubic_to(9.2, 16.0, 10.4, 17.2, 11.8, 17.2);
            draw_stroke(pixmap, shimmer.finish());
        }
        SubBarIcon::EraserSmudge => {
            let mut pb = PathBuilder::new();
            pb.move_to(7.0, 19.0);
            pb.line_to(3.8, 15.8);
            pb.line_to(13.2, 6.4);
            pb.line_to(18.4, 11.6);
            pb.line_to(11.0, 19.0);
            pb.close();
            pb.move_to(8.5, 11.1);
            pb.line_to(13.7, 16.3);
            pb.move_to(4.2, 19.0);
            pb.line_to(19.8, 19.0);
            draw_stroke(pixmap, pb.finish());
        }
        SubBarIcon::EraserObject => {
            // Dashed-feel clean box with crisp diagonal cross inside = delete whole object
            draw_stroke(pixmap, build_rounded_rect_path(4.0, 4.0, 16.0, 16.0, 3.0));
            let mut pb = PathBuilder::new();
            pb.move_to(8.5, 8.5);
            pb.line_to(15.5, 15.5);
            pb.move_to(15.5, 8.5);
            pb.line_to(8.5, 15.5);
            draw_stroke(pixmap, pb.finish());
        }
        SubBarIcon::TextBold => {
            // Crisp Lucide Bold aligned on the exact same 5.2..18.8 optical baseline as TextItalic & TextOutline.
            let mut pb = PathBuilder::new();
            pb.move_to(6.8, 12.0);
            pb.line_to(14.0, 12.0);
            pb.cubic_to(16.3, 12.0, 17.6, 10.5, 17.6, 8.6);
            pb.cubic_to(17.6, 6.7, 16.3, 5.2, 14.0, 5.2);
            pb.line_to(6.8, 5.2);
            pb.close();
            pb.move_to(6.8, 12.0);
            pb.line_to(14.8, 12.0);
            pb.cubic_to(17.3, 12.0, 18.8, 13.5, 18.8, 15.4);
            pb.cubic_to(18.8, 17.3, 17.3, 18.8, 14.8, 18.8);
            pb.line_to(6.8, 18.8);
            pb.close();
            let bold_stroke = Stroke {
                width: (2.35_f32).max(1.5 / k.max(0.2)),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(&p, &paint, &bold_stroke, t, None);
            }
        }
        SubBarIcon::TextItalic => {
            // Crisp Lucide Italic (serif top bar + slanted stem + serif bottom bar)
            let mut pb = PathBuilder::new();
            pb.move_to(10.0, 5.2);
            pb.line_to(18.0, 5.2);
            pb.move_to(14.2, 5.2);
            pb.line_to(9.8, 18.8);
            pb.move_to(6.0, 18.8);
            pb.line_to(14.0, 18.8);
            draw_stroke(pixmap, pb.finish());
        }
        SubBarIcon::TextOutline => {
            // Unified vector "A" with crisp outer halo contour on exact 5.2..18.8 optical baseline.
            let mut pb = PathBuilder::new();
            pb.move_to(6.2, 18.8);
            pb.line_to(12.0, 5.2);
            pb.line_to(17.8, 18.8);
            pb.move_to(8.4, 14.2);
            pb.line_to(15.6, 14.2);
            if let Some(p) = pb.finish() {
                let mut halo_paint = Paint::default();
                let mut hc = color;
                hc.set_alpha((hc.alpha() * 0.28).clamp(0.14, 0.34));
                halo_paint.set_color(hc);
                halo_paint.anti_alias = true;
                let halo_stroke = Stroke {
                    width: (4.4_f32).max(2.6 / k.max(0.2)),
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&p, &halo_paint, &halo_stroke, t, None);
                pixmap.stroke_path(&p, &paint, &stroke, t, None);
            }
        }
        SubBarIcon::StepMinus => {
            let mut pb = PathBuilder::new();
            pb.move_to(6.0, 12.0);
            pb.line_to(18.0, 12.0);
            draw_stroke(pixmap, pb.finish());
        }
        SubBarIcon::StepPlus => {
            let mut pb = PathBuilder::new();
            pb.move_to(6.0, 12.0);
            pb.line_to(18.0, 12.0);
            pb.move_to(12.0, 6.0);
            pb.line_to(12.0, 18.0);
            draw_stroke(pixmap, pb.finish());
        }
    }
}

pub fn draw_subbar_icon(
    pixmap: &mut Pixmap,
    icon: SubBarIcon,
    rect: ScreenRect,
    origin_x: i32,
    origin_y: i32,
    scale: f32,
    color: Color,
) {
    let cx = (rect.left - origin_x) as f32 + rect.width() as f32 * 0.5;
    let cy = (rect.top - origin_y) as f32 + rect.height() as f32 * 0.5;
    draw_subbar_icon_at(pixmap, icon, cx, cy, 14.5 * scale, color);
}

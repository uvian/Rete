//! Anti-aliased vector icon renderer (`tiny-skia`) for the native Win32 screenshot floating toolbar.
//!
//! Strictly follows AGENTS.md Section 3 visual rules:
//! - Unified Lucide-inspired linear icon geometry (`1.75px` stroke, round caps & joins).
//! - Clean 24x24 design coordinate grid scaled cleanly to the active monitor's DPI.
//! - Crisp rounded rectangles & subtle elevation shadows for toolbar pills and tooltips.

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

/// Draws a soft multi-layer elevation shadow behind floating pills (toolbar, sub-bar, magnifier).
pub fn draw_floating_shadow(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    scale: f32,
) {
    let layers = [(4.0, 4.0, 0.055f32), (2.5, 2.5, 0.08), (1.0, 1.0, 0.11)];
    for (spread, dy, alpha) in layers {
        let sp = spread * scale;
        let oy = dy * scale;
        fill_rounded_rect(
            pixmap,
            x - sp,
            y - sp * 0.4 + oy,
            w + sp * 2.0,
            h + sp * 1.6,
            radius + sp * 0.6,
            Color::from_rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, alpha)
                .unwrap_or(Color::BLACK),
        );
    }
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
    let icon_size = 16.0 * scale;
    let cx = (btn_rect.left - origin_x) as f32 + btn_rect.width() as f32 * 0.5;
    let cy = (btn_rect.top - origin_y) as f32 + btn_rect.height() as f32 * 0.5;
    let x0 = cx - icon_size * 0.5;
    let y0 = cy - icon_size * 0.5;
    let k = icon_size / 24.0;

    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;

    let stroke = Stroke {
        width: (1.75 * scale).max(1.25),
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
        ToolbarAction::ToolRect => {
            draw_stroke(pixmap, build_rounded_rect_path(3.5, 4.5, 17.0, 15.0, 2.5));
        }
        ToolbarAction::ToolArrow => {
            let mut pb = PathBuilder::new();
            pb.move_to(5.0, 19.0);
            pb.line_to(19.0, 5.0);
            pb.move_to(10.0, 5.0);
            pb.line_to(19.0, 5.0);
            pb.line_to(19.0, 14.0);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::ToolNumber => {
            // Circle + crisp numeral "1"
            let mut pb = PathBuilder::new();
            pb.push_circle(12.0, 12.0, 9.0);
            draw_stroke(pixmap, pb.finish());
            let mut num = PathBuilder::new();
            num.move_to(10.3, 9.2);
            num.line_to(12.3, 7.6);
            num.line_to(12.3, 16.4);
            num.move_to(10.2, 16.4);
            num.line_to(14.4, 16.4);
            draw_stroke(pixmap, num.finish());
        }
        ToolbarAction::ToolText => {
            let mut pb = PathBuilder::new();
            pb.move_to(5.0, 7.0);
            pb.line_to(5.0, 5.0);
            pb.line_to(19.0, 5.0);
            pb.line_to(19.0, 7.0);
            pb.move_to(12.0, 5.0);
            pb.line_to(12.0, 19.0);
            pb.move_to(9.0, 19.0);
            pb.line_to(15.0, 19.0);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::ToolMosaic => {
            // Clean 3x3 mosaic grid (outer border + alternating filled tiles)
            draw_stroke(pixmap, build_rounded_rect_path(3.5, 3.5, 17.0, 17.0, 2.5));
            let tiles = [
                (6.2, 6.2),
                (13.4, 6.2),
                (9.8, 9.8),
                (6.2, 13.4),
                (13.4, 13.4),
            ];
            for (tx, ty) in tiles {
                draw_fill(pixmap, build_rounded_rect_path(tx, ty, 3.8, 3.8, 0.7));
            }
        }
        ToolbarAction::Undo => {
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
            // Long page frame + downward scroll chevrons (Session 7C entry)
            let mut pb = PathBuilder::new();
            pb.move_to(6.0, 4.0);
            pb.line_to(18.0, 4.0);
            pb.move_to(12.0, 8.0);
            pb.line_to(12.0, 19.0);
            pb.move_to(8.0, 15.0);
            pb.line_to(12.0, 19.5);
            pb.line_to(16.0, 15.0);
            pb.move_to(8.5, 10.5);
            pb.line_to(12.0, 14.0);
            pb.line_to(15.5, 10.5);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::Ocr => {
            // Lucide ScanText: 4 corner scan brackets + 3 text lines
            let mut pb = PathBuilder::new();
            // Corners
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

            // Inner text lines
            pb.move_to(7.5, 9.0);
            pb.line_to(16.5, 9.0);
            pb.move_to(7.5, 12.5);
            pb.line_to(16.5, 12.5);
            pb.move_to(7.5, 16.0);
            pb.line_to(13.0, 16.0);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::Pin => {
            // Lucide Pin (angled thumbtack)
            let mut pb = PathBuilder::new();
            pb.move_to(12.0, 17.0);
            pb.line_to(12.0, 21.5);
            pb.move_to(9.0, 10.5);
            pb.line_to(6.0, 14.5);
            pb.line_to(6.0, 16.5);
            pb.line_to(18.0, 16.5);
            pb.line_to(18.0, 14.5);
            pb.line_to(15.0, 10.5);
            pb.line_to(15.0, 5.5);
            pb.line_to(16.8, 3.8);
            pb.line_to(7.2, 3.8);
            pb.line_to(9.0, 5.5);
            pb.close();
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::SendToChat => {
            // Lucide Send (clean paper plane)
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
            // Lucide Download (clean tray + down arrow)
            let mut pb = PathBuilder::new();
            pb.move_to(12.0, 4.0);
            pb.line_to(12.0, 15.0);
            pb.move_to(7.5, 10.5);
            pb.line_to(12.0, 15.0);
            pb.line_to(16.5, 10.5);
            pb.move_to(4.0, 16.0);
            pb.line_to(4.0, 18.5);
            pb.cubic_to(4.0, 19.4, 4.6, 20.0, 5.5, 20.0);
            pb.line_to(18.5, 20.0);
            pb.cubic_to(19.4, 20.0, 20.0, 19.4, 20.0, 18.5);
            pb.line_to(20.0, 16.0);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::Cancel => {
            // Clean X
            let mut pb = PathBuilder::new();
            pb.move_to(6.0, 6.0);
            pb.line_to(18.0, 18.0);
            pb.move_to(18.0, 6.0);
            pb.line_to(6.0, 18.0);
            draw_stroke(pixmap, pb.finish());
        }
        ToolbarAction::CopyPrimary => {
            // Crisp Checkmark (primary confirm & copy to clipboard)
            let mut pb = PathBuilder::new();
            pb.move_to(4.5, 12.5);
            pb.line_to(9.8, 17.8);
            pb.line_to(19.8, 6.8);
            draw_stroke(pixmap, pb.finish());
        }
    }
}

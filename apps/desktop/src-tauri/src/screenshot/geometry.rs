//! Pure-Rust multi-monitor geometry, 8-direction resize handles, smart window snapping,
//! and AGENTS.md-compliant 4px/8px floating toolbar layout math.

/// Physical-pixel rectangle in virtual desktop coordinates (may have negative origin on multi-monitor setups).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScreenRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Creates a normalized rectangle (`left <= right`, `top <= bottom`) from any two corner points.
    pub const fn from_points(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        let (left, right) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        let (top, bottom) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn width(&self) -> i32 {
        let d = self.right.saturating_sub(self.left);
        if d > 0 { d } else { 0 }
    }

    pub const fn height(&self) -> i32 {
        let d = self.bottom.saturating_sub(self.top);
        if d > 0 { d } else { 0 }
    }

    pub const fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    pub const fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub const fn center(&self) -> (i32, i32) {
        (self.left + self.width() / 2, self.top + self.height() / 2)
    }

    pub fn intersect(&self, other: ScreenRect) -> ScreenRect {
        let left = self.left.max(other.left);
        let top = self.top.max(other.top);
        let right = self.right.min(other.right);
        let bottom = self.bottom.min(other.bottom);
        if right <= left || bottom <= top {
            ScreenRect::default()
        } else {
            ScreenRect::new(left, top, right, bottom)
        }
    }

    pub fn clamp_to(&self, bounds: ScreenRect) -> ScreenRect {
        let left = self.left.clamp(bounds.left, bounds.right);
        let top = self.top.clamp(bounds.top, bounds.bottom);
        let right = self.right.clamp(left, bounds.right);
        let bottom = self.bottom.clamp(top, bounds.bottom);
        ScreenRect::new(left, top, right, bottom)
    }

    /// Translates the rectangle while keeping its original width and height strictly inside `bounds`.
    pub fn move_clamped(&self, dx: i32, dy: i32, bounds: ScreenRect) -> ScreenRect {
        let w = self.width().min(bounds.width());
        let h = self.height().min(bounds.height());
        let max_left = bounds.right.saturating_sub(w);
        let max_top = bounds.bottom.saturating_sub(h);
        let left = self.left.saturating_add(dx).clamp(bounds.left, max_left);
        let top = self.top.saturating_add(dy).clamp(bounds.top, max_top);
        ScreenRect::new(left, top, left + w, top + h)
    }

    /// Translates into canvas-local coordinates (where `origin` becomes `(0, 0)`).
    pub const fn offset_by(&self, dx: i32, dy: i32) -> ScreenRect {
        ScreenRect::new(
            self.left.saturating_add(dx),
            self.top.saturating_add(dy),
            self.right.saturating_add(dx),
            self.bottom.saturating_add(dy),
        )
    }

    /// Returns the smallest bounding rectangle containing both `self` and `other`.
    /// Empty rectangles act as the identity element.
    pub fn union(&self, other: ScreenRect) -> ScreenRect {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return *self;
        }
        ScreenRect::new(
            self.left.min(other.left),
            self.top.min(other.top),
            self.right.max(other.right),
            self.bottom.max(other.bottom),
        )
    }

    /// Expands a non-empty rectangle outward by `pad` pixels on every side using saturating math.
    pub const fn inflate(&self, pad: i32) -> ScreenRect {
        if self.is_empty() || pad <= 0 {
            return *self;
        }
        ScreenRect::new(
            self.left.saturating_sub(pad),
            self.top.saturating_sub(pad),
            self.right.saturating_add(pad),
            self.bottom.saturating_add(pad),
        )
    }
}

/// Physical bounds & DPI metadata for one display monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorInfo {
    pub bounds: ScreenRect,
    pub work_area: ScreenRect,
    pub dpi: u32,
}

impl MonitorInfo {
    pub fn scale(&self) -> f32 {
        (self.dpi.max(96) as f32 / 96.0).clamp(1.0, 4.0)
    }
}

/// Selects the monitor containing `(x, y)`, falling back to the nearest monitor or `virtual_bounds`.
pub fn find_monitor_at(
    monitors: &[MonitorInfo],
    x: i32,
    y: i32,
    virtual_bounds: ScreenRect,
) -> MonitorInfo {
    if let Some(m) = monitors.iter().find(|m| m.bounds.contains(x, y)) {
        return *m;
    }
    if let Some(nearest) = monitors.iter().min_by_key(|m| {
        let cx = x.clamp(m.bounds.left, m.bounds.right);
        let cy = y.clamp(m.bounds.top, m.bounds.bottom);
        let dx = i64::from(x - cx);
        let dy = i64::from(y - cy);
        dx * dx + dy * dy
    }) {
        return *nearest;
    }
    MonitorInfo {
        bounds: virtual_bounds,
        work_area: virtual_bounds,
        dpi: 96,
    }
}

/// Finds the topmost candidate window containing `(x, y)` (in Z-order, front-to-back).
/// Falls back to the active monitor bounds when hovering the desktop background.
pub fn pick_snap_rect(
    window_rects_z_order: &[ScreenRect],
    monitors: &[MonitorInfo],
    x: i32,
    y: i32,
    virtual_bounds: ScreenRect,
) -> ScreenRect {
    for &rect in window_rects_z_order {
        if !rect.is_empty() && rect.contains(x, y) {
            let clipped = rect.intersect(virtual_bounds);
            if clipped.width() >= 16 && clipped.height() >= 16 {
                return clipped;
            }
        }
    }
    find_monitor_at(monitors, x, y, virtual_bounds).bounds
}

/// 8-direction resize handles on the selection rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeHandle {
    NorthWest,
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
}

impl ResizeHandle {
    pub const ALL: [ResizeHandle; 8] = [
        ResizeHandle::NorthWest,
        ResizeHandle::North,
        ResizeHandle::NorthEast,
        ResizeHandle::East,
        ResizeHandle::SouthEast,
        ResizeHandle::South,
        ResizeHandle::SouthWest,
        ResizeHandle::West,
    ];

    /// Center pixel coordinate of this handle on `rect`.
    pub fn anchor_point(&self, rect: ScreenRect) -> (i32, i32) {
        let mid_x = rect.left + rect.width() / 2;
        let mid_y = rect.top + rect.height() / 2;
        match self {
            ResizeHandle::NorthWest => (rect.left, rect.top),
            ResizeHandle::North => (mid_x, rect.top),
            ResizeHandle::NorthEast => (rect.right, rect.top),
            ResizeHandle::East => (rect.right, mid_y),
            ResizeHandle::SouthEast => (rect.right, rect.bottom),
            ResizeHandle::South => (mid_x, rect.bottom),
            ResizeHandle::SouthWest => (rect.left, rect.bottom),
            ResizeHandle::West => (rect.left, mid_y),
        }
    }
}

/// Hit-tests the 8 resize handles around `rect` (checks corners first, then edge midpoints).
pub fn hit_test_resize_handle(
    rect: ScreenRect,
    x: i32,
    y: i32,
    hit_radius: i32,
) -> Option<ResizeHandle> {
    let r = hit_radius.max(5);
    // Prioritize corners over edges for small selections.
    let order = [
        ResizeHandle::NorthWest,
        ResizeHandle::NorthEast,
        ResizeHandle::SouthEast,
        ResizeHandle::SouthWest,
        ResizeHandle::North,
        ResizeHandle::East,
        ResizeHandle::South,
        ResizeHandle::West,
    ];
    for handle in order {
        let (hx, hy) = handle.anchor_point(rect);
        if (x - hx).abs() <= r && (y - hy).abs() <= r {
            return Some(handle);
        }
    }
    None
}

/// Resizes `rect` by dragging `handle` to cursor position `(x, y)`, clamping to `bounds`
/// and keeping a minimum non-zero extent (`min_size`).
pub fn resize_rect_with_handle(
    orig: ScreenRect,
    handle: ResizeHandle,
    x: i32,
    y: i32,
    bounds: ScreenRect,
    min_size: i32,
) -> ScreenRect {
    let min_s = min_size.max(4);
    let cx = x.clamp(bounds.left, bounds.right);
    let cy = y.clamp(bounds.top, bounds.bottom);

    let mut left = orig.left;
    let mut top = orig.top;
    let mut right = orig.right;
    let mut bottom = orig.bottom;

    match handle {
        ResizeHandle::NorthWest => {
            left = cx;
            top = cy;
        }
        ResizeHandle::North => {
            top = cy;
        }
        ResizeHandle::NorthEast => {
            right = cx;
            top = cy;
        }
        ResizeHandle::East => {
            right = cx;
        }
        ResizeHandle::SouthEast => {
            right = cx;
            bottom = cy;
        }
        ResizeHandle::South => {
            bottom = cy;
        }
        ResizeHandle::SouthWest => {
            left = cx;
            bottom = cy;
        }
        ResizeHandle::West => {
            left = cx;
        }
    }

    // Normalize if the user dragged past the opposite edge.
    let mut out = ScreenRect::from_points(left, top, right, bottom);
    if out.width() < min_s {
        if out.left + min_s <= bounds.right {
            out.right = out.left + min_s;
        } else {
            out.left = (bounds.right - min_s).max(bounds.left);
            out.right = bounds.right;
        }
    }
    if out.height() < min_s {
        if out.top + min_s <= bounds.bottom {
            out.bottom = out.top + min_s;
        } else {
            out.top = (bounds.bottom - min_s).max(bounds.top);
            out.bottom = bounds.bottom;
        }
    }
    out.clamp_to(bounds)
}

// ---------------------------------------------------------------------------
// Floating Toolbar & Sub-palette Layout (4px / 8px strict spatial grid)
// ---------------------------------------------------------------------------

/// Toolbar action identifiers in exact AGENTS.md / Session 7B logical left-to-right order:
/// `[Rect | Arrow | Number | Text | Mosaic] | [Undo | Redo] | [Scroll | OCR | Pin] | [Send | Save | Cancel | Copy(Primary)]`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolbarAction {
    ToolRect,
    ToolArrow,
    ToolNumber,
    ToolText,
    ToolMosaic,
    Undo,
    Redo,
    ScrollCapture,
    Ocr,
    Pin,
    SendToChat,
    Save,
    Cancel,
    CopyPrimary,
}

impl ToolbarAction {
    pub fn tooltip(self) -> &'static str {
        match self {
            ToolbarAction::ToolRect => "矩形框 (R)",
            ToolbarAction::ToolArrow => "箭头标注 (A)",
            ToolbarAction::ToolNumber => "序号标记 (N)",
            ToolbarAction::ToolText => "文字标注 (T)",
            ToolbarAction::ToolMosaic => "马赛克 (M)",
            ToolbarAction::Undo => "撤销 (Ctrl+Z)",
            ToolbarAction::Redo => "重做 (Ctrl+Y)",
            ToolbarAction::ScrollCapture => "滚动长截屏 (L)",
            ToolbarAction::Ocr => "识别文字 OCR",
            ToolbarAction::Pin => "桌面贴图 (Ctrl+T)",
            ToolbarAction::SendToChat => "发送到当前聊天",
            ToolbarAction::Save => "保存图片 (Ctrl+S)",
            ToolbarAction::Cancel => "取消截图 (Esc)",
            ToolbarAction::CopyPrimary => "一键复制 (Enter)",
        }
    }

    pub fn is_primary(self) -> bool {
        matches!(self, ToolbarAction::CopyPrimary)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolbarButtonRect {
    pub action: ToolbarAction,
    pub rect: ScreenRect,
}

#[derive(Debug, Clone)]
pub struct ToolbarLayout {
    pub bar_rect: ScreenRect,
    pub buttons: Vec<ToolbarButtonRect>,
    /// X positions (in virtual desktop pixels) and vertical span `(top, bottom)` for 1px group dividers.
    pub dividers: Vec<(i32, i32, i32)>,
    pub scale: f32,
    pub placed_above: bool,
}

impl ToolbarLayout {
    /// Computes the DPI-scaled floating toolbar layout adhering strictly to the 4px/8px grid,
    /// anchored to `selection` and clamped inside `monitor.bounds`.
    pub fn compute(selection: ScreenRect, monitor: MonitorInfo) -> Self {
        let s = monitor.scale();
        let px = |v: f32| -> i32 { (v * s).round().max(1.0) as i32 };

        let pad_x = px(8.0);
        let pad_y = px(4.0);
        let btn_h = px(32.0);
        let btn_w = px(32.0);
        let primary_w = px(44.0);
        let btn_gap = px(4.0);
        let group_gap = px(8.0); // 4px + 1px divider + 4px visual rhythm
        let divider_w = px(1.0);
        let bar_margin = px(8.0);

        let groups: [&[ToolbarAction]; 4] = [
            &[
                ToolbarAction::ToolRect,
                ToolbarAction::ToolArrow,
                ToolbarAction::ToolNumber,
                ToolbarAction::ToolText,
                ToolbarAction::ToolMosaic,
            ],
            &[ToolbarAction::Undo, ToolbarAction::Redo],
            &[
                ToolbarAction::ScrollCapture,
                ToolbarAction::Ocr,
                ToolbarAction::Pin,
            ],
            &[
                ToolbarAction::SendToChat,
                ToolbarAction::Save,
                ToolbarAction::Cancel,
                ToolbarAction::CopyPrimary,
            ],
        ];

        // Measure total width.
        let mut total_w = pad_x * 2;
        for (gi, grp) in groups.iter().enumerate() {
            if gi > 0 {
                total_w += group_gap + divider_w + group_gap;
            }
            for (bi, &act) in grp.iter().enumerate() {
                if bi > 0 {
                    total_w += btn_gap;
                }
                total_w += if act.is_primary() { primary_w } else { btn_w };
            }
        }
        let total_h = pad_y * 2 + btn_h;

        // Vertical placement priority:
        // 1) Below selection with 8px gap
        // 2) Above selection with 8px gap
        // 3) Inside bottom-right of selection with 8px inset
        let mon = monitor.bounds;
        let below_top = selection.bottom + bar_margin;
        let above_top = selection.top - bar_margin - total_h;
        let (bar_top, placed_above) = if below_top + total_h <= mon.bottom - bar_margin {
            (below_top, false)
        } else if above_top >= mon.top + bar_margin {
            (above_top, true)
        } else {
            let inside = (selection.bottom - bar_margin - total_h).clamp(
                mon.top + bar_margin,
                (mon.bottom - bar_margin - total_h).max(mon.top + bar_margin),
            );
            (inside, false)
        };

        // Horizontal placement: right-aligned to selection, clamped strictly inside active monitor.
        let desired_left = selection.right - total_w;
        let min_left = mon.left + bar_margin;
        let max_left = (mon.right - bar_margin - total_w).max(min_left);
        let bar_left = desired_left.clamp(min_left, max_left);
        let bar_rect = ScreenRect::new(bar_left, bar_top, bar_left + total_w, bar_top + total_h);

        let mut buttons = Vec::with_capacity(14);
        let mut dividers = Vec::with_capacity(3);
        let mut cursor_x = bar_left + pad_x;
        let btn_top = bar_top + pad_y;
        let div_inset = px(6.0);

        for (gi, grp) in groups.iter().enumerate() {
            if gi > 0 {
                cursor_x += group_gap;
                dividers.push((cursor_x, btn_top + div_inset, btn_top + btn_h - div_inset));
                cursor_x += divider_w + group_gap;
            }
            for (bi, &act) in grp.iter().enumerate() {
                if bi > 0 {
                    cursor_x += btn_gap;
                }
                let w = if act.is_primary() { primary_w } else { btn_w };
                buttons.push(ToolbarButtonRect {
                    action: act,
                    rect: ScreenRect::new(cursor_x, btn_top, cursor_x + w, btn_top + btn_h),
                });
                cursor_x += w;
            }
        }

        Self {
            bar_rect,
            buttons,
            dividers,
            scale: s,
            placed_above,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<ToolbarAction> {
        self.buttons
            .iter()
            .find(|b| b.rect.contains(x, y))
            .map(|b| b.action)
    }
}

/// Interactive items in the secondary annotation style sub-bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubBarItem {
    SizeSmall,
    SizeMedium,
    SizeLarge,
    MosaicPixelate,
    MosaicBlur,
    Color(usize),
}

#[derive(Debug, Clone)]
pub struct SubBarLayout {
    pub bar_rect: ScreenRect,
    pub items: Vec<(SubBarItem, ScreenRect)>,
    pub value_rect: ScreenRect,
    pub divider: Option<(i32, i32, i32)>,
}

impl SubBarLayout {
    /// Computes the compact style sub-palette bar placed cleanly adjacent to the main toolbar,
    /// staying strictly within `monitor.bounds`.
    pub fn compute(
        toolbar: &ToolbarLayout,
        monitor: MonitorInfo,
        is_mosaic: bool,
        color_count: usize,
    ) -> Self {
        let s = monitor.scale();
        let px = |v: f32| -> i32 { (v * s).round().max(1.0) as i32 };

        let pad_x = px(8.0);
        let pad_y = px(4.0);
        let item_h = px(28.0);
        let size_w = px(26.0);
        let value_w = px(42.0);
        let mode_w = px(48.0);
        let color_w = px(24.0);
        let gap = px(4.0);
        let grp_gap = px(8.0);
        let div_w = px(1.0);
        let margin = px(6.0);

        let mut total_w = pad_x * 2 + size_w * 3 + gap * 2 + gap + value_w;
        if is_mosaic {
            total_w += grp_gap + div_w + grp_gap + mode_w * 2 + gap;
        } else if color_count > 0 {
            total_w += grp_gap
                + div_w
                + grp_gap
                + color_w * (color_count as i32)
                + gap * ((color_count as i32) - 1);
        }
        let total_h = pad_y * 2 + item_h;

        let mon = monitor.bounds;
        let bar_left = toolbar.bar_rect.left.clamp(
            mon.left + margin,
            (mon.right - margin - total_w).max(mon.left + margin),
        );

        let below_y = toolbar.bar_rect.bottom + margin;
        let above_y = toolbar.bar_rect.top - margin - total_h;
        let bar_top = if toolbar.placed_above {
            if above_y >= mon.top + margin {
                above_y
            } else {
                below_y.min((mon.bottom - margin - total_h).max(mon.top + margin))
            }
        } else if below_y + total_h <= mon.bottom - margin {
            below_y
        } else {
            above_y.max(mon.top + margin)
        };

        let bar_rect = ScreenRect::new(bar_left, bar_top, bar_left + total_w, bar_top + total_h);
        let mut items = Vec::new();
        let mut cx = bar_left + pad_x;
        let top = bar_top + pad_y;

        for (i, item) in [
            SubBarItem::SizeSmall,
            SubBarItem::SizeMedium,
            SubBarItem::SizeLarge,
        ]
        .iter()
        .enumerate()
        {
            if i > 0 {
                cx += gap;
            }
            items.push((*item, ScreenRect::new(cx, top, cx + size_w, top + item_h)));
            cx += size_w;
        }

        cx += gap;
        let value_rect = ScreenRect::new(cx, top, cx + value_w, top + item_h);
        cx += value_w;

        let mut divider = None;
        if is_mosaic {
            cx += grp_gap;
            divider = Some((cx, top + px(4.0), top + item_h - px(4.0)));
            cx += div_w + grp_gap;
            items.push((
                SubBarItem::MosaicPixelate,
                ScreenRect::new(cx, top, cx + mode_w, top + item_h),
            ));
            cx += mode_w + gap;
            items.push((
                SubBarItem::MosaicBlur,
                ScreenRect::new(cx, top, cx + mode_w, top + item_h),
            ));
        } else if color_count > 0 {
            cx += grp_gap;
            divider = Some((cx, top + px(4.0), top + item_h - px(4.0)));
            cx += div_w + grp_gap;
            for ci in 0..color_count {
                if ci > 0 {
                    cx += gap;
                }
                items.push((
                    SubBarItem::Color(ci),
                    ScreenRect::new(cx, top, cx + color_w, top + item_h),
                ));
                cx += color_w;
            }
        }

        Self {
            bar_rect,
            items,
            value_rect,
            divider,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<SubBarItem> {
        self.items
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(item, _)| *item)
    }
}

/// Computes the screen rect of the floating pixel-level magnifier near `(cursor_x, cursor_y)`
/// while avoiding overflowing outside `monitor.bounds`.
pub fn compute_magnifier_rect(cursor_x: i32, cursor_y: i32, monitor: MonitorInfo) -> ScreenRect {
    let s = monitor.scale();
    let px = |v: f32| -> i32 { (v * s).round().max(1.0) as i32 };
    let w = px(152.0);
    let h = px(162.0);
    let offset = px(20.0);
    let margin = px(8.0);
    let mon = monitor.bounds;

    let left = if cursor_x + offset + w <= mon.right - margin {
        cursor_x + offset
    } else {
        (cursor_x - offset - w).max(mon.left + margin)
    };
    let top = if cursor_y + offset + h <= mon.bottom - margin {
        cursor_y + offset
    } else {
        (cursor_y - offset - h).max(mon.top + margin)
    };

    ScreenRect::new(left, top, left + w, top + h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_rect_normalization_and_clamping() {
        let r = ScreenRect::from_points(500, 300, 100, 50);
        assert_eq!(r, ScreenRect::new(100, 50, 500, 300));
        assert_eq!(r.width(), 400);
        assert_eq!(r.height(), 250);
        assert!(r.contains(100, 50));
        assert!(!r.contains(500, 300));

        let bounds = ScreenRect::new(-1920, 0, 1920, 1080);
        let moved = r.move_clamped(-3000, 2000, bounds);
        assert_eq!(moved.left, -1920);
        assert_eq!(moved.width(), 400);
        assert_eq!(moved.bottom, 1080);
        assert_eq!(moved.height(), 250);
    }

    #[test]
    fn eight_handles_hit_test_and_resize_clamping() {
        let bounds = ScreenRect::new(0, 0, 1920, 1080);
        let orig = ScreenRect::new(200, 150, 600, 450);

        assert_eq!(
            hit_test_resize_handle(orig, 202, 148, 8),
            Some(ResizeHandle::NorthWest)
        );
        assert_eq!(
            hit_test_resize_handle(orig, 400, 452, 8),
            Some(ResizeHandle::South)
        );
        assert_eq!(hit_test_resize_handle(orig, 400, 300, 8), None);

        // Dragging SE corner past NW corner flips smoothly and respects minimum size.
        let flipped = resize_rect_with_handle(orig, ResizeHandle::SouthEast, 100, 100, bounds, 10);
        assert_eq!(flipped, ScreenRect::new(100, 100, 200, 150));

        // Dragging East handle beyond monitor right edge clamps cleanly.
        let clamped = resize_rect_with_handle(orig, ResizeHandle::East, 2500, 300, bounds, 10);
        assert_eq!(clamped.right, 1920);
        assert_eq!(clamped.left, 200);
    }

    #[test]
    fn smart_snap_prefers_topmost_window_and_falls_back_to_monitor() {
        let left_mon = MonitorInfo {
            bounds: ScreenRect::new(-1920, 0, 0, 1080),
            work_area: ScreenRect::new(-1920, 0, 0, 1040),
            dpi: 144,
        };
        let main_mon = MonitorInfo {
            bounds: ScreenRect::new(0, 0, 2560, 1440),
            work_area: ScreenRect::new(0, 0, 2560, 1400),
            dpi: 120,
        };
        let vbounds = ScreenRect::new(-1920, 0, 2560, 1440);
        let windows = vec![
            ScreenRect::new(100, 100, 800, 600), // top window
            ScreenRect::new(50, 50, 1200, 900),  // underlying window
        ];

        let snapped = pick_snap_rect(&windows, &[left_mon, main_mon], 300, 300, vbounds);
        assert_eq!(snapped, windows[0]);

        let snapped_second = pick_snap_rect(&windows, &[left_mon, main_mon], 1000, 700, vbounds);
        assert_eq!(snapped_second, windows[1]);

        let snapped_left_desktop =
            pick_snap_rect(&windows, &[left_mon, main_mon], -500, 500, vbounds);
        assert_eq!(snapped_left_desktop, left_mon.bounds);
    }

    #[test]
    fn toolbar_layout_never_overlaps_buttons_and_clamps_within_all_monitor_edges() {
        let monitors = [
            MonitorInfo {
                bounds: ScreenRect::new(0, 0, 1920, 1080),
                work_area: ScreenRect::new(0, 0, 1920, 1040),
                dpi: 96,
            },
            MonitorInfo {
                bounds: ScreenRect::new(-2560, 0, 0, 1440),
                work_area: ScreenRect::new(-2560, 0, 0, 1400),
                dpi: 144,
            },
        ];

        for mon in monitors {
            let edge_selections = [
                // Normal middle selection
                ScreenRect::new(mon.bounds.left + 200, 200, mon.bounds.left + 900, 600),
                // Bottom-right corner touching screen edge
                ScreenRect::new(
                    mon.bounds.right - 120,
                    mon.bounds.bottom - 80,
                    mon.bounds.right,
                    mon.bounds.bottom,
                ),
                // Top-left corner tiny selection
                ScreenRect::new(
                    mon.bounds.left,
                    mon.bounds.top,
                    mon.bounds.left + 60,
                    mon.bounds.top + 40,
                ),
                // Fullscreen selection
                mon.bounds,
            ];

            for sel in edge_selections {
                let layout = ToolbarLayout::compute(sel, mon);
                assert_eq!(layout.buttons.len(), 14);
                assert_eq!(layout.dividers.len(), 3);

                // Strictly inside monitor bounds (no overflow).
                assert!(layout.bar_rect.left >= mon.bounds.left);
                assert!(layout.bar_rect.right <= mon.bounds.right);
                assert!(layout.bar_rect.top >= mon.bounds.top);
                assert!(layout.bar_rect.bottom <= mon.bounds.bottom);

                // Buttons must have uniform height, stay inside bar_rect, and never overlap.
                let expected_h = layout.buttons[0].rect.height();
                for i in 0..layout.buttons.len() {
                    let b = layout.buttons[i].rect;
                    assert_eq!(b.height(), expected_h);
                    assert!(b.left >= layout.bar_rect.left && b.right <= layout.bar_rect.right);
                    assert!(b.top >= layout.bar_rect.top && b.bottom <= layout.bar_rect.bottom);
                    if i > 0 {
                        let prev = layout.buttons[i - 1].rect;
                        assert!(
                            prev.right < b.left,
                            "toolbar buttons {:?} and {:?} overlapped or touched",
                            layout.buttons[i - 1].action,
                            layout.buttons[i].action
                        );
                    }
                }

                // Sub-bar also clamps cleanly inside monitor bounds, including its numeric readout pill.
                let sub = SubBarLayout::compute(&layout, mon, false, 7);
                assert!(sub.bar_rect.left >= mon.bounds.left);
                assert!(sub.bar_rect.right <= mon.bounds.right);
                assert!(sub.bar_rect.top >= mon.bounds.top);
                assert!(sub.bar_rect.bottom <= mon.bounds.bottom);
                assert!(sub.value_rect.left >= sub.bar_rect.left);
                assert!(sub.value_rect.right <= sub.bar_rect.right);
                assert!(sub.value_rect.width() > 0 && sub.value_rect.height() > 0);
            }
        }
    }
}

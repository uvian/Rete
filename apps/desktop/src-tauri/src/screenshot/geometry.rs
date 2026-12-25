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

    /// Shrinks a non-empty rectangle inward by `pad` pixels on every side using saturating math.
    /// Returns an empty rectangle if shrinking collapses width or height to `<= 0`.
    #[cfg(test)]
    pub const fn deflate(&self, pad: i32) -> ScreenRect {
        if self.is_empty() || pad <= 0 {
            return *self;
        }
        let left = self.left.saturating_add(pad);
        let top = self.top.saturating_add(pad);
        let right = self.right.saturating_sub(pad);
        let bottom = self.bottom.saturating_sub(pad);
        if right <= left || bottom <= top {
            ScreenRect::new(0, 0, 0, 0)
        } else {
            ScreenRect::new(left, top, right, bottom)
        }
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

/// Toolbar action identifiers in exact Session 9 logical left-to-right 4-group order (16 buttons):
/// `[Shape | Arrow | Pen | Number | Mosaic | Text | Eraser]` | `[Undo | Redo]` | `[Scroll | OCR | Pin]` | `[Send | Save | Cancel | Copy(Primary)]`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolbarAction {
    ToolShape,
    ToolArrow,
    ToolPen,
    ToolNumber,
    ToolMosaic,
    ToolText,
    ToolEraser,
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
            ToolbarAction::ToolShape => "形状 (R)",
            ToolbarAction::ToolArrow => "箭头 (A)",
            ToolbarAction::ToolPen => "画笔 (P)",
            ToolbarAction::ToolNumber => "序号 (N)",
            ToolbarAction::ToolMosaic => "马赛克 (M)",
            ToolbarAction::ToolText => "文字 (T)",
            ToolbarAction::ToolEraser => "橡皮擦 (E)",
            ToolbarAction::Undo => "撤销 (Ctrl+Z)",
            ToolbarAction::Redo => "重做 (Ctrl+Y)",
            ToolbarAction::ScrollCapture => "滚动长截屏 (L)",
            ToolbarAction::Ocr => "识别文字 OCR",
            ToolbarAction::Pin => "桌面贴图 (Ctrl+T)",
            ToolbarAction::SendToChat => "发送到当前聊天",
            ToolbarAction::Save => "保存图片 (Ctrl+S)",
            ToolbarAction::Cancel => "取消截图 (Esc)",
            ToolbarAction::CopyPrimary => "复制完成 (Enter)",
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
        let primary_w = px(42.0);
        let btn_gap = px(4.0);
        let group_gap = px(8.0); // 8px + 1px divider + 8px clean visual rhythm
        let divider_w = px(1.0);
        let bar_margin = px(8.0);

        let groups: [&[ToolbarAction]; 4] = [
            &[
                ToolbarAction::ToolShape,
                ToolbarAction::ToolArrow,
                ToolbarAction::ToolPen,
                ToolbarAction::ToolNumber,
                ToolbarAction::ToolMosaic,
                ToolbarAction::ToolText,
                ToolbarAction::ToolEraser,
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

        let mut buttons = Vec::with_capacity(16);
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

    pub fn button_rect(&self, action: ToolbarAction) -> Option<ScreenRect> {
        self.buttons
            .iter()
            .find(|b| b.action == action)
            .map(|b| b.rect)
    }
}

/// Contextual sub-bar variant tailored to each active annotation tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubBarKind {
    Shape,
    Arrow,
    Pen,
    Number,
    Mosaic,
    Text,
    Eraser { brush_mode: bool },
}

/// Interactive items in the secondary annotation style sub-bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubBarItem {
    ShapeRect,
    ShapeEllipse,
    ShapeOutline,
    ShapeFilled,
    PenNormal,
    PenHighlighter,
    EraserBrush,
    EraserObject,
    SizeSmall,
    SizeMedium,
    SizeLarge,
    MosaicPixelate,
    MosaicBlur,
    TextBold,
    TextItalic,
    TextOutline,
    FontSizeMinus,
    FontSizePlus,
    Color(usize),
}

#[derive(Debug, Clone)]
pub struct SubBarLayout {
    pub bar_rect: ScreenRect,
    pub items: Vec<(SubBarItem, ScreenRect)>,
    /// Primary readout pill (`px` size/radius/font-size).
    pub value_rect: Option<ScreenRect>,
    /// Mosaic granularity/blur intensity slider track rect (hit area inflated slightly on interaction).
    pub slider_rect: Option<ScreenRect>,
    /// Real-time numeric readout next to the mosaic strength slider.
    pub secondary_value_rect: Option<ScreenRect>,
    /// 1px vertical group dividers `(x, top, bottom)`.
    pub dividers: Vec<(i32, i32, i32)>,
    /// Anchor X coordinate (center of the active main toolbar button) for the triangular pointer.
    pub pointer_x: i32,
    /// `true` when the sub-bar sits below the main toolbar (triangle points UP from top edge);
    /// `false` when it sits above (triangle points DOWN from bottom edge).
    pub pointer_on_top: bool,
    pub scale: f32,
}

impl SubBarLayout {
    /// Computes the contextual Snipaste-style secondary bar anchored directly to `anchor_action`,
    /// complete with a triangular pointer and strict monitor-bounds clamping.
    pub fn compute(
        toolbar: &ToolbarLayout,
        monitor: MonitorInfo,
        kind: SubBarKind,
        anchor_action: ToolbarAction,
        color_count: usize,
    ) -> Self {
        let s = monitor.scale();
        let px = |v: f32| -> i32 { (v * s).round().max(1.0) as i32 };

        let pad_x = px(8.0);
        let pad_y = px(4.0);
        let item_h = px(28.0);
        let icon_btn_w = px(28.0);
        let size_w = px(24.0);
        let value_w = px(38.0);
        let step_w = px(24.0);
        let font_val_w = px(54.0);
        let mode_btn_w = px(60.0);
        let mosaic_icon_w = px(28.0);
        let slider_w = px(108.0);
        let strength_val_w = px(36.0);
        let color_w = px(22.0);
        let gap = px(4.0);
        let grp_gap = px(8.0);
        let div_w = px(1.0);
        let margin = px(6.0);
        let pointer_gap = px(10.0);

        let palette_w = if color_count > 0 {
            color_w * (color_count as i32) + gap * ((color_count as i32) - 1)
        } else {
            0
        };
        let size_group_w = size_w * 3 + gap * 2 + gap + value_w;
        let sep_w = grp_gap + div_w + grp_gap;

        let content_w = match kind {
            SubBarKind::Shape => {
                (icon_btn_w * 2 + gap)
                    + sep_w
                    + (icon_btn_w * 2 + gap)
                    + sep_w
                    + size_group_w
                    + if palette_w > 0 { sep_w + palette_w } else { 0 }
            }
            SubBarKind::Pen => {
                (icon_btn_w * 2 + gap)
                    + sep_w
                    + size_group_w
                    + if palette_w > 0 { sep_w + palette_w } else { 0 }
            }
            SubBarKind::Arrow | SubBarKind::Number => {
                size_group_w + if palette_w > 0 { sep_w + palette_w } else { 0 }
            }
            SubBarKind::Mosaic => {
                size_group_w
                    + sep_w
                    + (mosaic_icon_w * 2 + gap)
                    + sep_w
                    + slider_w
                    + gap
                    + strength_val_w
            }
            SubBarKind::Text => {
                (icon_btn_w * 3 + gap * 2)
                    + sep_w
                    + (step_w + gap + font_val_w + gap + step_w)
                    + if palette_w > 0 { sep_w + palette_w } else { 0 }
            }
            SubBarKind::Eraser { brush_mode } => {
                (mode_btn_w * 2 + gap) + if brush_mode { sep_w + size_group_w } else { 0 }
            }
        };

        let total_w = pad_x * 2 + content_w;
        let total_h = pad_y * 2 + item_h;

        let mon = monitor.bounds;
        let anchor_btn = toolbar
            .button_rect(anchor_action)
            .unwrap_or(toolbar.bar_rect);
        let anchor_cx = anchor_btn.left + anchor_btn.width() / 2;

        // Center horizontally around active tool button, clamped cleanly inside monitor bounds.
        let desired_left = anchor_cx - total_w / 2;
        let min_left = mon.left + margin;
        let max_left = (mon.right - margin - total_w).max(min_left);
        let bar_left = desired_left.clamp(min_left, max_left);

        // Place opposite selection relative to main toolbar, avoiding screen edges.
        let below_y = toolbar.bar_rect.bottom + pointer_gap;
        let above_y = toolbar.bar_rect.top - pointer_gap - total_h;
        let (bar_top, pointer_on_top) = if toolbar.placed_above {
            if above_y >= mon.top + margin {
                (above_y, false)
            } else {
                (
                    below_y.min((mon.bottom - margin - total_h).max(mon.top + margin)),
                    true,
                )
            }
        } else if below_y + total_h <= mon.bottom - margin {
            (below_y, true)
        } else {
            (above_y.max(mon.top + margin), false)
        };

        let bar_rect = ScreenRect::new(bar_left, bar_top, bar_left + total_w, bar_top + total_h);
        let ptr_pad = px(14.0);
        let ptr_min = bar_rect.left + ptr_pad;
        let ptr_max = (bar_rect.right - ptr_pad).max(ptr_min);
        let pointer_x = anchor_cx.clamp(ptr_min, ptr_max);

        let mut items = Vec::with_capacity(18);
        let mut dividers = Vec::with_capacity(4);
        let mut value_rect = None;
        let mut slider_rect = None;
        let mut secondary_value_rect = None;
        let mut cx = bar_left + pad_x;
        let top = bar_top + pad_y;
        let div_inset = px(5.0);

        let push_divider = |cx: &mut i32, dividers: &mut Vec<(i32, i32, i32)>| {
            *cx += grp_gap;
            dividers.push((*cx, top + div_inset, top + item_h - div_inset));
            *cx += div_w + grp_gap;
        };

        let push_size_group = |cx: &mut i32,
                               items: &mut Vec<(SubBarItem, ScreenRect)>,
                               value_rect: &mut Option<ScreenRect>| {
            for (i, item) in [
                SubBarItem::SizeSmall,
                SubBarItem::SizeMedium,
                SubBarItem::SizeLarge,
            ]
            .iter()
            .enumerate()
            {
                if i > 0 {
                    *cx += gap;
                }
                items.push((*item, ScreenRect::new(*cx, top, *cx + size_w, top + item_h)));
                *cx += size_w;
            }
            *cx += gap;
            *value_rect = Some(ScreenRect::new(*cx, top, *cx + value_w, top + item_h));
            *cx += value_w;
        };

        let push_palette = |cx: &mut i32,
                            items: &mut Vec<(SubBarItem, ScreenRect)>,
                            dividers: &mut Vec<(i32, i32, i32)>| {
            if color_count == 0 {
                return;
            }
            push_divider(cx, dividers);
            for ci in 0..color_count {
                if ci > 0 {
                    *cx += gap;
                }
                items.push((
                    SubBarItem::Color(ci),
                    ScreenRect::new(*cx, top, *cx + color_w, top + item_h),
                ));
                *cx += color_w;
            }
        };

        match kind {
            SubBarKind::Shape => {
                items.push((
                    SubBarItem::ShapeRect,
                    ScreenRect::new(cx, top, cx + icon_btn_w, top + item_h),
                ));
                cx += icon_btn_w + gap;
                items.push((
                    SubBarItem::ShapeEllipse,
                    ScreenRect::new(cx, top, cx + icon_btn_w, top + item_h),
                ));
                cx += icon_btn_w;
                push_divider(&mut cx, &mut dividers);
                items.push((
                    SubBarItem::ShapeOutline,
                    ScreenRect::new(cx, top, cx + icon_btn_w, top + item_h),
                ));
                cx += icon_btn_w + gap;
                items.push((
                    SubBarItem::ShapeFilled,
                    ScreenRect::new(cx, top, cx + icon_btn_w, top + item_h),
                ));
                cx += icon_btn_w;
                push_divider(&mut cx, &mut dividers);
                push_size_group(&mut cx, &mut items, &mut value_rect);
                push_palette(&mut cx, &mut items, &mut dividers);
            }
            SubBarKind::Pen => {
                items.push((
                    SubBarItem::PenNormal,
                    ScreenRect::new(cx, top, cx + icon_btn_w, top + item_h),
                ));
                cx += icon_btn_w + gap;
                items.push((
                    SubBarItem::PenHighlighter,
                    ScreenRect::new(cx, top, cx + icon_btn_w, top + item_h),
                ));
                cx += icon_btn_w;
                push_divider(&mut cx, &mut dividers);
                push_size_group(&mut cx, &mut items, &mut value_rect);
                push_palette(&mut cx, &mut items, &mut dividers);
            }
            SubBarKind::Arrow | SubBarKind::Number => {
                push_size_group(&mut cx, &mut items, &mut value_rect);
                push_palette(&mut cx, &mut items, &mut dividers);
            }
            SubBarKind::Mosaic => {
                push_size_group(&mut cx, &mut items, &mut value_rect);
                push_divider(&mut cx, &mut dividers);
                items.push((
                    SubBarItem::MosaicPixelate,
                    ScreenRect::new(cx, top, cx + mosaic_icon_w, top + item_h),
                ));
                cx += mosaic_icon_w + gap;
                items.push((
                    SubBarItem::MosaicBlur,
                    ScreenRect::new(cx, top, cx + mosaic_icon_w, top + item_h),
                ));
                cx += mosaic_icon_w;
                push_divider(&mut cx, &mut dividers);
                slider_rect = Some(ScreenRect::new(cx, top, cx + slider_w, top + item_h));
                cx += slider_w + gap;
                secondary_value_rect =
                    Some(ScreenRect::new(cx, top, cx + strength_val_w, top + item_h));
            }
            SubBarKind::Text => {
                for (i, item) in [
                    SubBarItem::TextBold,
                    SubBarItem::TextItalic,
                    SubBarItem::TextOutline,
                ]
                .iter()
                .enumerate()
                {
                    if i > 0 {
                        cx += gap;
                    }
                    items.push((
                        *item,
                        ScreenRect::new(cx, top, cx + icon_btn_w, top + item_h),
                    ));
                    cx += icon_btn_w;
                }
                push_divider(&mut cx, &mut dividers);
                items.push((
                    SubBarItem::FontSizeMinus,
                    ScreenRect::new(cx, top, cx + step_w, top + item_h),
                ));
                cx += step_w + gap;
                value_rect = Some(ScreenRect::new(cx, top, cx + font_val_w, top + item_h));
                cx += font_val_w + gap;
                items.push((
                    SubBarItem::FontSizePlus,
                    ScreenRect::new(cx, top, cx + step_w, top + item_h),
                ));
                cx += step_w;
                push_palette(&mut cx, &mut items, &mut dividers);
            }
            SubBarKind::Eraser { brush_mode } => {
                items.push((
                    SubBarItem::EraserBrush,
                    ScreenRect::new(cx, top, cx + mode_btn_w, top + item_h),
                ));
                cx += mode_btn_w + gap;
                items.push((
                    SubBarItem::EraserObject,
                    ScreenRect::new(cx, top, cx + mode_btn_w, top + item_h),
                ));
                cx += mode_btn_w;
                if brush_mode {
                    push_divider(&mut cx, &mut dividers);
                    push_size_group(&mut cx, &mut items, &mut value_rect);
                }
            }
        }

        Self {
            bar_rect,
            items,
            value_rect,
            slider_rect,
            secondary_value_rect,
            dividers,
            pointer_x,
            pointer_on_top,
            scale: s,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<SubBarItem> {
        self.items
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(item, _)| *item)
    }

    /// Maps an X coordinate onto normalized slider ratio `0.0..=1.0` inside `slider_rect`.
    pub fn slider_ratio_for_x(&self, x: i32) -> Option<f32> {
        let sr = self.slider_rect?;
        let pad = (7.0 * self.scale).round() as i32;
        let track_left = sr.left + pad;
        let track_right = (sr.right - pad).max(track_left + 1);
        let t = (x - track_left) as f32 / (track_right - track_left) as f32;
        Some(t.clamp(0.0, 1.0))
    }

    /// Returns the horizontal center of the slider thumb for a normalized ratio `0.0..=1.0`.
    pub fn slider_thumb_x(&self, ratio: f32) -> Option<f32> {
        let sr = self.slider_rect?;
        let pad = (7.0 * self.scale).round();
        let track_left = sr.left as f32 + pad;
        let track_right = (sr.right as f32 - pad).max(track_left + 1.0);
        Some(track_left + ratio.clamp(0.0, 1.0) * (track_right - track_left))
    }

    /// Returns true if `(x, y)` hits the mosaic strength slider track area (with gentle padding).
    pub fn hit_test_slider(&self, x: i32, y: i32) -> bool {
        let Some(sr) = self.slider_rect else {
            return false;
        };
        sr.inflate((4.0 * self.scale).round() as i32).contains(x, y)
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
                assert_eq!(layout.buttons.len(), 16);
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

                // Every contextual sub-bar variant clamps cleanly inside monitor bounds with no overlaps.
                let sub_cases = [
                    (SubBarKind::Shape, ToolbarAction::ToolShape),
                    (SubBarKind::Arrow, ToolbarAction::ToolArrow),
                    (SubBarKind::Pen, ToolbarAction::ToolPen),
                    (SubBarKind::Number, ToolbarAction::ToolNumber),
                    (SubBarKind::Mosaic, ToolbarAction::ToolMosaic),
                    (SubBarKind::Text, ToolbarAction::ToolText),
                    (
                        SubBarKind::Eraser { brush_mode: true },
                        ToolbarAction::ToolEraser,
                    ),
                    (
                        SubBarKind::Eraser { brush_mode: false },
                        ToolbarAction::ToolEraser,
                    ),
                ];
                for (kind, anchor) in sub_cases {
                    let sub = SubBarLayout::compute(&layout, mon, kind, anchor, 9);
                    assert!(sub.bar_rect.left >= mon.bounds.left);
                    assert!(sub.bar_rect.right <= mon.bounds.right);
                    assert!(sub.bar_rect.top >= mon.bounds.top);
                    assert!(sub.bar_rect.bottom <= mon.bounds.bottom);
                    assert!(sub.pointer_x >= sub.bar_rect.left);
                    assert!(sub.pointer_x <= sub.bar_rect.right);
                    for i in 0..sub.items.len() {
                        let r = sub.items[i].1;
                        assert!(r.left >= sub.bar_rect.left && r.right <= sub.bar_rect.right);
                        assert!(r.top >= sub.bar_rect.top && r.bottom <= sub.bar_rect.bottom);
                        if i > 0 {
                            let prev = sub.items[i - 1].1;
                            assert!(
                                prev.right < r.left,
                                "subbar items {:?} and {:?} overlapped in {:?}",
                                sub.items[i - 1].0,
                                sub.items[i].0,
                                kind
                            );
                        }
                    }
                    if let Some(vr) = sub.value_rect {
                        assert!(vr.left >= sub.bar_rect.left && vr.right <= sub.bar_rect.right);
                        assert!(vr.width() > 0 && vr.height() > 0);
                    }
                    if let Some(sr) = sub.slider_rect {
                        assert!(sr.left >= sub.bar_rect.left && sr.right <= sub.bar_rect.right);
                        assert!(sr.width() > 20 && sr.height() > 0);
                        assert_eq!(sub.slider_ratio_for_x(sr.left - 50), Some(0.0));
                        assert_eq!(sub.slider_ratio_for_x(sr.right + 50), Some(1.0));
                    }
                }
            }
        }
    }

    #[test]
    fn screen_rect_deflate_shrinks_and_collapses_cleanly() {
        let r = ScreenRect::new(100, 80, 300, 220);
        assert_eq!(r.deflate(12), ScreenRect::new(112, 92, 288, 208));
        assert_eq!(r.deflate(0), r);
        assert_eq!(r.deflate(-5), r);
        assert!(r.deflate(70).is_empty());
        assert!(r.deflate(100).is_empty());
        assert!(ScreenRect::default().deflate(10).is_empty());
    }
}

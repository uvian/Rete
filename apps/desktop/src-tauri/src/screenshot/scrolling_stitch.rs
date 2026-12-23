//! Pure-Rust anti-ghosting scrolling screenshot stitching engine (Session 7C).
//!
//! Key capabilities:
//! 1. Automatic Sticky Header & Sticky Footer detection and removal:
//!    Compares Frame 0 against the first scrolled frame to isolate zero-change top/bottom fixed
//!    bars. Keeps the sticky header once at the top of Frame 0, crops both fixed bars from all
//!    intermediate frames, and appends the sticky footer once at finalization — zero duplicate
//!    navigation bars or ghosting.
//! 2. Gradient-Weighted Normalized Cross-Correlation (NCC) template matching:
//!    Extracts a bottom strip (64–96px, with automatic upward fallback on blank/white gaps) from
//!    the previous frame's effective region and locates the precise vertical displacement `dy`
//!    in the next frame using coarse-to-fine gradient-weighted NCC, RGB MAE verification, and
//!    full-overlap disambiguation for repetitive rows.
//! 3. Light seam feathering, automatic end-of-scroll detection (2 consecutive unchanged frames),
//!    duplicate frame filtering, and strict canvas height / pixel memory protection.

/// Configuration parameters for [`ScrollingStitcher`].
#[derive(Debug, Clone)]
pub struct StitchConfig {
    /// Hard maximum height (in physical pixels) of the final stitched image.
    pub max_canvas_height: u32,
    /// Hard maximum total pixel count (`width * height`) to bound memory on ultra-wide captures.
    pub max_total_pixels: usize,
    /// Minimum template strip height (pixels) for NCC matching.
    pub strip_height_min: u32,
    /// Maximum template strip height (pixels) for NCC matching.
    pub strip_height_max: u32,
    /// Number of overlap rows gently feathered across each stitch seam.
    pub feather_rows: u32,
    /// Number of consecutive unchanged frames required to declare automatic end-of-scroll.
    pub end_of_scroll_frames: u32,
    /// Minimum acceptable gradient-weighted NCC score in `[-1.0, 1.0]`.
    pub min_ncc_confidence: f64,
    /// Maximum acceptable mean absolute RGB error (0..255) on the matched strip.
    pub max_rgb_mae: f64,
    /// Maximum acceptable mean absolute RGB error (0..255) across the wider overlap check.
    pub max_overlap_mae: f64,
    /// Per-channel tolerance when identifying zero-change sticky header / footer rows.
    pub static_pixel_tolerance: u8,
    /// Maximum fraction of frame height allowed to be classified as sticky header.
    pub max_sticky_top_ratio: f32,
    /// Maximum fraction of frame height allowed to be classified as sticky footer.
    pub max_sticky_bottom_ratio: f32,
}

impl Default for StitchConfig {
    fn default() -> Self {
        Self {
            max_canvas_height: 16_384,
            max_total_pixels: 32_000_000, // ~128 MB RGBA hard ceiling
            strip_height_min: 64,
            strip_height_max: 96,
            feather_rows: 4,
            end_of_scroll_frames: 2,
            min_ncc_confidence: 0.78,
            max_rgb_mae: 18.0,
            max_overlap_mae: 24.0,
            static_pixel_tolerance: 4,
            max_sticky_top_ratio: 0.38,
            max_sticky_bottom_ratio: 0.30,
        }
    }
}

/// Outcome of processing a single captured viewport frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StitchStepOutcome {
    /// First frame accepted to initialize the canvas.
    InitialFrame,
    /// Frame matched and stitched downward by `dy` pixels.
    Stitched { dy: u32, confidence: f64 },
    /// Effective scrollable region showed no change (below end-of-scroll threshold).
    DuplicateIgnored { consecutive_unchanged: u32 },
    /// Frame could not be reliably matched (e.g., blank white screen, upward scroll, or jump too large).
    LowConfidence { best_ncc: f64 },
    /// Effective scrollable region remained unchanged for `end_of_scroll_frames` consecutive frames.
    ReachedEnd,
    /// Stitched canvas reached the configured maximum height / memory cap.
    MaxHeightReached { appended_rows: u32 },
}

/// Rich status report returned after each [`ScrollingStitcher::push_frame`] call.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StitchStepReport {
    pub outcome: StitchStepOutcome,
    pub total_height: u32,
    pub frames_stitched: u32,
    pub sticky_top: u32,
    pub sticky_bottom: u32,
}

/// Pure-Rust stateful scrolling screenshot stitcher.
pub struct ScrollingStitcher {
    config: StitchConfig,
    width: u32,
    frame_height: u32,
    /// Stitched canvas rows (`sticky_top` from Frame 0 + stitched effective content).
    /// Sticky footer rows are kept separately in `sticky_footer_rgba` to prevent mid-canvas ghosts.
    canvas_rgba: Vec<u8>,
    canvas_height: u32,
    prev_frame: Vec<u8>,
    sticky_detected: bool,
    sticky_top: u32,
    sticky_bottom: u32,
    sticky_footer_rgba: Vec<u8>,
    frames_stitched: u32,
    consecutive_unchanged: u32,
    last_dy: Option<u32>,
    capped: bool,
}

impl ScrollingStitcher {
    pub fn new(config: StitchConfig) -> Self {
        Self {
            config,
            width: 0,
            frame_height: 0,
            canvas_rgba: Vec::new(),
            canvas_height: 0,
            prev_frame: Vec::new(),
            sticky_detected: false,
            sticky_top: 0,
            sticky_bottom: 0,
            sticky_footer_rgba: Vec::new(),
            frames_stitched: 0,
            consecutive_unchanged: 0,
            last_dy: None,
            capped: false,
        }
    }

    pub fn with_default_config() -> Self {
        Self::new(StitchConfig::default())
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn total_height(&self) -> u32 {
        self.canvas_height.saturating_add(self.sticky_bottom)
    }

    pub fn frames_stitched(&self) -> u32 {
        self.frames_stitched
    }

    #[cfg(test)]
    pub fn sticky_top(&self) -> u32 {
        self.sticky_top
    }

    #[cfg(test)]
    pub fn sticky_bottom(&self) -> u32 {
        self.sticky_bottom
    }

    pub fn is_initialized(&self) -> bool {
        self.width > 0 && self.frame_height > 0
    }

    #[cfg(test)]
    pub fn is_capped(&self) -> bool {
        self.capped
    }

    /// Resets the consecutive-unchanged counter (useful when switching from auto-scroll to manual).
    pub fn reset_unchanged_counter(&mut self) {
        self.consecutive_unchanged = 0;
    }

    /// Returns the effective maximum stitched height taking both `max_canvas_height` and
    /// `max_total_pixels` into account.
    pub fn effective_max_height(&self) -> u32 {
        if self.width == 0 {
            return self.config.max_canvas_height;
        }
        let pixel_cap_h =
            (self.config.max_total_pixels / (self.width as usize)).min(u32::MAX as usize) as u32;
        self.config
            .max_canvas_height
            .min(pixel_cap_h.max(self.frame_height))
    }

    /// Feeds the next captured viewport frame (straight RGBA8, `width * height * 4` bytes)
    /// into the stitching engine.
    pub fn push_frame(
        &mut self,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<StitchStepReport, String> {
        if width == 0 || height == 0 {
            return Err("抓帧尺寸无效（宽或高为 0）".to_string());
        }
        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| "抓帧字节长度溢出".to_string())?;
        if rgba.len() != expected_len {
            return Err(format!(
                "抓帧 RGBA 长度不匹配：期望 {expected_len}，实际 {}",
                rgba.len()
            ));
        }

        // First frame initializes geometry and baseline canvas.
        if !self.is_initialized() {
            self.width = width;
            self.frame_height = height;
            let eff_max = self.effective_max_height();
            let initial_h = height.min(eff_max);
            let initial_bytes = (width as usize)
                .checked_mul(initial_h as usize)
                .and_then(|n| n.checked_mul(4))
                .ok_or_else(|| "初始长图画布字节长度溢出".to_string())?;
            self.canvas_rgba = rgba[..initial_bytes].to_vec();
            self.canvas_height = initial_h;
            self.prev_frame = rgba.to_vec();
            self.frames_stitched = 1;
            self.consecutive_unchanged = 0;
            self.capped = initial_h >= eff_max;
            return Ok(self.report(StitchStepOutcome::InitialFrame));
        }

        if width != self.width || height != self.frame_height {
            return Err(format!(
                "抓帧尺寸变化：期望 {}×{}，实际 {}×{}",
                self.width, self.frame_height, width, height
            ));
        }

        if self.capped {
            return Ok(self.report(StitchStepOutcome::MaxHeightReached { appended_rows: 0 }));
        }

        let (roi_x0, roi_x1) = matching_roi_x(self.width);

        // Quick duplicate/unchanged check over current effective region before heavy matching.
        let check_top = if self.sticky_detected {
            self.sticky_top
        } else {
            0
        };
        let check_bot = if self.sticky_detected {
            self.frame_height.saturating_sub(self.sticky_bottom)
        } else {
            self.frame_height
        };

        let (mean_diff, changed_ratio) = region_change_metrics(
            &self.prev_frame,
            rgba,
            self.width,
            check_top,
            check_bot,
            roi_x0,
            roi_x1,
        );
        if mean_diff < 1.2 && changed_ratio < 0.004 {
            self.consecutive_unchanged = self.consecutive_unchanged.saturating_add(1);
            let outcome = if self.consecutive_unchanged >= self.config.end_of_scroll_frames.max(1) {
                StitchStepOutcome::ReachedEnd
            } else {
                StitchStepOutcome::DuplicateIgnored {
                    consecutive_unchanged: self.consecutive_unchanged,
                }
            };
            return Ok(self.report(outcome));
        }

        // On the first frame with actual scroll motion, automatically identify Sticky Header / Footer.
        let newly_detected_sticky = if !self.sticky_detected {
            let (st_top, st_bot) = detect_sticky_bars(
                &self.prev_frame,
                rgba,
                self.width,
                self.frame_height,
                roi_x0,
                roi_x1,
                &self.config,
            );
            Some((st_top, st_bot))
        } else {
            None
        };

        let eff_top = newly_detected_sticky.map_or(self.sticky_top, |(t, _)| t);
        let eff_bot = self
            .frame_height
            .saturating_sub(newly_detected_sticky.map_or(self.sticky_bottom, |(_, b)| b));

        // Re-check effective region change if sticky bars narrowed the region.
        if let Some((st_top, st_bot)) = newly_detected_sticky
            && (st_top > 0 || st_bot > 0)
        {
            let (eff_diff, eff_changed) = region_change_metrics(
                &self.prev_frame,
                rgba,
                self.width,
                eff_top,
                eff_bot,
                roi_x0,
                roi_x1,
            );
            if eff_diff < 1.2 && eff_changed < 0.004 {
                self.consecutive_unchanged = self.consecutive_unchanged.saturating_add(1);
                let outcome =
                    if self.consecutive_unchanged >= self.config.end_of_scroll_frames.max(1) {
                        StitchStepOutcome::ReachedEnd
                    } else {
                        StitchStepOutcome::DuplicateIgnored {
                            consecutive_unchanged: self.consecutive_unchanged,
                        }
                    };
                return Ok(self.report(outcome));
            }
        }

        // Run Gradient-Weighted NCC template matching inside the effective scrollable region.
        let match_res = find_scroll_displacement(
            &self.prev_frame,
            rgba,
            self.width,
            eff_top,
            eff_bot,
            roi_x0,
            roi_x1,
            self.last_dy,
            &self.config,
        );

        let MatchResult::Matched { dy, confidence } = match_res else {
            return match match_res {
                MatchResult::Unchanged => {
                    self.consecutive_unchanged = self.consecutive_unchanged.saturating_add(1);
                    let outcome =
                        if self.consecutive_unchanged >= self.config.end_of_scroll_frames.max(1) {
                            StitchStepOutcome::ReachedEnd
                        } else {
                            StitchStepOutcome::DuplicateIgnored {
                                consecutive_unchanged: self.consecutive_unchanged,
                            }
                        };
                    Ok(self.report(outcome))
                }
                MatchResult::LowConfidence { best_ncc } => {
                    Ok(self.report(StitchStepOutcome::LowConfidence { best_ncc }))
                }
                MatchResult::Matched { .. } => {
                    Ok(self.report(StitchStepOutcome::LowConfidence { best_ncc: 0.0 }))
                }
            };
        };

        // Commit sticky bar boundaries on the first successful stitch!
        if let Some((st_top, st_bot)) = newly_detected_sticky {
            self.sticky_detected = true;
            self.sticky_top = st_top;
            self.sticky_bottom = st_bot;
            if st_bot > 0 && self.canvas_height > st_bot {
                let row_bytes = (self.width as usize) * 4;
                // Trim Frame 0's sticky footer from canvas body so it never causes a mid-image ghost,
                // and immediately populate `sticky_footer_rgba` so `total_height()` == `finalize()` always.
                let footer_start = ((self.frame_height - st_bot) as usize) * row_bytes;
                if let Some(footer_slice) = self.prev_frame.get(footer_start..) {
                    self.sticky_footer_rgba.clear();
                    self.sticky_footer_rgba.extend_from_slice(footer_slice);
                    self.canvas_height -= st_bot;
                    self.canvas_rgba
                        .truncate((self.canvas_height as usize) * row_bytes);
                } else {
                    self.sticky_bottom = 0;
                }
            } else if st_bot > 0 {
                self.sticky_bottom = 0;
            }
        }

        // Enforce maximum height / pixel memory cap before appending new rows.
        let max_total_h = self.effective_max_height();
        let max_body_h = max_total_h.saturating_sub(self.sticky_bottom);
        let remaining_h = max_body_h.saturating_sub(self.canvas_height);
        if remaining_h == 0 {
            self.capped = true;
            return Ok(self.report(StitchStepOutcome::MaxHeightReached { appended_rows: 0 }));
        }

        let append_rows = dy.min(remaining_h);
        let hit_cap = append_rows < dy || self.canvas_height + append_rows >= max_body_h;

        // Apply light seam feathering across the overlap boundary right above the newly appended rows.
        let new_start_row = eff_bot.saturating_sub(dy);
        let max_feather = self
            .config
            .feather_rows
            .min(append_rows)
            .min(self.canvas_height.saturating_sub(self.sticky_top))
            .min(new_start_row.saturating_sub(eff_top));

        if max_feather > 0 {
            feather_seam(
                &mut self.canvas_rgba,
                self.canvas_height,
                rgba,
                new_start_row,
                self.width,
                max_feather,
            );
        }

        // Append newly revealed rows `[new_start_row .. new_start_row + append_rows)` to canvas body.
        let row_bytes = (self.width as usize) * 4;
        let src_start = (new_start_row as usize) * row_bytes;
        let src_end = ((new_start_row + append_rows) as usize) * row_bytes;
        self.canvas_rgba
            .extend_from_slice(&rgba[src_start..src_end]);
        self.canvas_height += append_rows;

        // Keep sticky footer updated from the latest frame's bottom rows.
        if self.sticky_bottom > 0 {
            let footer_start = ((self.frame_height - self.sticky_bottom) as usize) * row_bytes;
            self.sticky_footer_rgba.clear();
            self.sticky_footer_rgba
                .extend_from_slice(&rgba[footer_start..]);
        }

        self.prev_frame.copy_from_slice(rgba);
        self.frames_stitched = self.frames_stitched.saturating_add(1);
        self.consecutive_unchanged = 0;
        self.last_dy = Some(dy);

        if hit_cap {
            self.capped = true;
            Ok(self.report(StitchStepOutcome::MaxHeightReached {
                appended_rows: append_rows,
            }))
        } else {
            Ok(self.report(StitchStepOutcome::Stitched { dy, confidence }))
        }
    }

    /// Produces a fast, aspect-ratio-preserving RGBA8 thumbnail `(rgba, thumb_w, thumb_h)` of the
    /// live stitched canvas (including sticky footer if detected) for the side preview strip.
    pub fn build_thumbnail(&self, max_w: u32, max_h: u32) -> Option<(Vec<u8>, u32, u32)> {
        let total_h = self.total_height();
        if self.width == 0 || total_h == 0 || max_w == 0 || max_h == 0 {
            return None;
        }

        let scale_w = (max_w as f64) / (self.width as f64);
        let scale_h = (max_h as f64) / (total_h as f64);
        let scale = scale_w.min(scale_h).min(1.0);
        let out_w = ((self.width as f64) * scale)
            .round()
            .clamp(1.0, max_w as f64) as u32;
        let out_h = ((total_h as f64) * scale).round().clamp(1.0, max_h as f64) as u32;

        let out_bytes = (out_w as usize)
            .checked_mul(out_h as usize)
            .and_then(|n| n.checked_mul(4))?;
        let mut out = vec![0u8; out_bytes];
        let src_w = self.width as usize;
        let row_bytes = src_w * 4;

        for ty in 0..out_h {
            // Map output row to source row range and average up to 2x2 taps for clean anti-aliased preview.
            let sy0 = ((u64::from(ty) * u64::from(total_h)) / u64::from(out_h)) as u32;
            let sy1 = ((((u64::from(ty) + 1) * u64::from(total_h)) / u64::from(out_h)) as u32)
                .saturating_sub(1)
                .max(sy0)
                .min(total_h - 1);
            let sy_mid = (sy0 + sy1) / 2;

            let row_a = self.row_slice(sy0, row_bytes)?;
            let row_b = self.row_slice(sy_mid, row_bytes)?;

            for tx in 0..out_w {
                let sx0 = ((u64::from(tx) * u64::from(self.width)) / u64::from(out_w)) as usize;
                let sx1 = ((((u64::from(tx) + 1) * u64::from(self.width)) / u64::from(out_w))
                    as usize)
                    .saturating_sub(1)
                    .max(sx0)
                    .min(src_w - 1);
                let sx_mid = (sx0 + sx1) / 2;

                let p0 = sx0 * 4;
                let p1 = sx_mid * 4;
                let r = (u16::from(row_a[p0])
                    + u16::from(row_a[p1])
                    + u16::from(row_b[p0])
                    + u16::from(row_b[p1])
                    + 2)
                    / 4;
                let g = (u16::from(row_a[p0 + 1])
                    + u16::from(row_a[p1 + 1])
                    + u16::from(row_b[p0 + 1])
                    + u16::from(row_b[p1 + 1])
                    + 2)
                    / 4;
                let b = (u16::from(row_a[p0 + 2])
                    + u16::from(row_a[p1 + 2])
                    + u16::from(row_b[p0 + 2])
                    + u16::from(row_b[p1 + 2])
                    + 2)
                    / 4;

                let dst_idx = ((ty as usize) * (out_w as usize) + (tx as usize)) * 4;
                out[dst_idx] = r as u8;
                out[dst_idx + 1] = g as u8;
                out[dst_idx + 2] = b as u8;
                out[dst_idx + 3] = 255;
            }
        }

        Some((out, out_w, out_h))
    }

    /// Exports the final straight RGBA8 stitched long image `(rgba, width, height)`.
    pub fn finalize(&self) -> Result<(Vec<u8>, u32, u32), String> {
        let total_h = self.total_height();
        if self.width == 0 || total_h == 0 {
            return Err("尚未捕获任何长截图画面".to_string());
        }
        let footer_bytes = if self.sticky_bottom > 0 && !self.sticky_footer_rgba.is_empty() {
            self.sticky_footer_rgba.len()
        } else {
            0
        };
        let cap = self
            .canvas_rgba
            .len()
            .checked_add(footer_bytes)
            .ok_or_else(|| "导出长图字节长度溢出".to_string())?;
        let mut out = Vec::with_capacity(cap);
        out.extend_from_slice(&self.canvas_rgba);
        if footer_bytes > 0 {
            out.extend_from_slice(&self.sticky_footer_rgba);
        }
        Ok((out, self.width, total_h))
    }

    fn row_slice(&self, y: u32, row_bytes: usize) -> Option<&[u8]> {
        if y < self.canvas_height {
            let off = (y as usize) * row_bytes;
            self.canvas_rgba.get(off..off + row_bytes)
        } else {
            let fy = y - self.canvas_height;
            let off = (fy as usize) * row_bytes;
            self.sticky_footer_rgba.get(off..off + row_bytes)
        }
    }

    fn report(&self, outcome: StitchStepOutcome) -> StitchStepReport {
        StitchStepReport {
            outcome,
            total_height: self.total_height(),
            frames_stitched: self.frames_stitched,
            sticky_top: self.sticky_top,
            sticky_bottom: self.sticky_bottom,
        }
    }
}

/// Excludes a narrow rightmost scrollbar column on wide windows (`>= 200px`) during sticky-bar
/// detection and NCC matching so moving scrollbar thumbs never distort displacement calculation.
fn matching_roi_x(width: u32) -> (u32, u32) {
    if width >= 200 {
        let scrollbar_guard = (width / 20).clamp(16, 22);
        (0, width.saturating_sub(scrollbar_guard))
    } else {
        (0, width)
    }
}

/// Computes `(mean_rgb_diff, changed_pixel_ratio)` between two frames over `[y_start..y_end)`
/// and `[x_start..x_end)` using 2x2 strided sampling for real-time speed.
fn region_change_metrics(
    a: &[u8],
    b: &[u8],
    width: u32,
    y_start: u32,
    y_end: u32,
    x_start: u32,
    x_end: u32,
) -> (f64, f64) {
    if y_start >= y_end || x_start >= x_end {
        return (0.0, 0.0);
    }
    let w = width as usize;
    let step_y = if y_end - y_start >= 64 { 2 } else { 1 };
    let step_x = if x_end - x_start >= 64 { 2 } else { 1 };

    let mut total_diff = 0u64;
    let mut changed_px = 0u64;
    let mut samples = 0u64;

    let mut y = y_start;
    while y < y_end {
        let row = (y as usize) * w;
        let mut x = x_start;
        while x < x_end {
            let idx = (row + (x as usize)) * 4;
            let dr = a[idx].abs_diff(b[idx]);
            let dg = a[idx + 1].abs_diff(b[idx + 1]);
            let db = a[idx + 2].abs_diff(b[idx + 2]);
            total_diff += u64::from(dr) + u64::from(dg) + u64::from(db);
            if dr.max(dg).max(db) > 6 {
                changed_px += 1;
            }
            samples += 1;
            x += step_x;
        }
        y += step_y;
    }

    if samples == 0 {
        return (0.0, 0.0);
    }
    let mean_rgb = (total_diff as f64) / ((samples as f64) * 3.0);
    let ratio = (changed_px as f64) / (samples as f64);
    (mean_rgb, ratio)
}

/// Computes the fraction of pixels in row `y` across `[x_start..x_end)` whose per-channel RGB
/// difference between `prev` and `next` stays within `tolerance`.
fn row_static_ratio(
    prev: &[u8],
    next: &[u8],
    width: u32,
    y: u32,
    x_start: u32,
    x_end: u32,
    tolerance: u8,
) -> f64 {
    if x_start >= x_end {
        return 0.0;
    }
    let row_base = (y as usize) * (width as usize);
    let mut same = 0u32;
    let count = x_end - x_start;
    for x in x_start..x_end {
        let idx = (row_base + (x as usize)) * 4;
        let dr = prev[idx].abs_diff(next[idx]);
        let dg = prev[idx + 1].abs_diff(next[idx + 1]);
        let db = prev[idx + 2].abs_diff(next[idx + 2]);
        if dr <= tolerance && dg <= tolerance && db <= tolerance {
            same += 1;
        }
    }
    f64::from(same) / f64::from(count)
}

/// Identifies contiguous zero-change Sticky Header (`top`) and Sticky Footer (`bottom`) bands
/// by comparing Frame 0 with the first scrolled frame.
fn detect_sticky_bars(
    prev: &[u8],
    next: &[u8],
    width: u32,
    height: u32,
    x_start: u32,
    x_end: u32,
    config: &StitchConfig,
) -> (u32, u32) {
    let max_top = ((height as f32) * config.max_sticky_top_ratio).floor() as u32;
    let max_bot = ((height as f32) * config.max_sticky_bottom_ratio).floor() as u32;
    let tol = config.static_pixel_tolerance;

    let mut top = 0u32;
    while top < max_top {
        if row_static_ratio(prev, next, width, top, x_start, x_end, tol) >= 0.985 {
            top += 1;
        } else {
            break;
        }
    }
    if top < 4 {
        top = 0;
    }

    let mut bot = 0u32;
    while bot < max_bot {
        let y = height - 1 - bot;
        if y <= top {
            break;
        }
        if row_static_ratio(prev, next, width, y, x_start, x_end, tol) >= 0.985 {
            bot += 1;
        } else {
            break;
        }
    }
    if bot < 4 {
        bot = 0;
    }

    // Ensure the remaining scrollable viewport stays comfortably large for NCC matching.
    let min_eff_h = (height / 3).max(80).min(height);
    if top + bot + min_eff_h > height {
        let budget = height.saturating_sub(min_eff_h);
        if top > budget {
            top = budget;
            bot = 0;
        } else {
            bot = budget - top;
        }
    }

    (top, bot)
}

#[derive(Debug, Clone, Copy)]
enum MatchResult {
    Matched { dy: u32, confidence: f64 },
    Unchanged,
    LowConfidence { best_ncc: f64 },
}

/// Computes integer luma `(0..=255)` for an RGB pixel.
#[inline]
fn rgb_luma(r: u8, g: u8, b: u8) -> f64 {
    f64::from((77u32 * u32::from(r) + 150u32 * u32::from(g) + 29u32 * u32::from(b)) >> 8)
}

/// Extracts subsampled luma planes for `[eff_top..eff_bot)` across `[x_start..x_end)`.
fn extract_luma_plane(
    rgba: &[u8],
    width: u32,
    eff_top: u32,
    eff_bot: u32,
    x_start: u32,
    x_end: u32,
    x_step: u32,
) -> (Vec<f64>, usize, usize) {
    let eff_h = (eff_bot - eff_top) as usize;
    let sample_w = ((x_end - x_start) as usize).div_ceil(x_step as usize);
    let mut plane = Vec::with_capacity(eff_h * sample_w);
    let w = width as usize;

    for y in eff_top..eff_bot {
        let row = (y as usize) * w;
        let mut x = x_start;
        while x < x_end {
            let idx = (row + (x as usize)) * 4;
            plane.push(rgb_luma(rgba[idx], rgba[idx + 1], rgba[idx + 2]));
            x += x_step;
        }
    }
    (plane, sample_w, eff_h)
}

struct WeightedTemplate {
    strip_rel_top: usize,
    strip_h: usize,
    row_step: usize,
    /// Centered template values `T - mu_T` for each sampled cell.
    centered: Vec<f64>,
    /// Gradient weight `w = 1 + 0.25 * grad` for each sampled cell.
    weights: Vec<f64>,
    weight_sum: f64,
    weighted_var: f64,
}

impl WeightedTemplate {
    fn build(
        luma: &[f64],
        sample_w: usize,
        eff_h: usize,
        strip_rel_top: usize,
        strip_h: usize,
        row_step: usize,
    ) -> Option<Self> {
        if strip_rel_top + strip_h > eff_h || sample_w < 3 || strip_h < 4 {
            return None;
        }

        let mut raw = Vec::with_capacity((strip_h / row_step + 1) * sample_w);
        let mut weights = Vec::with_capacity((strip_h / row_step + 1) * sample_w);
        let mut w_sum = 0.0f64;
        let mut w_val_sum = 0.0f64;

        let mut r = 0usize;
        while r < strip_h {
            let y = strip_rel_top + r;
            let y_up = y.saturating_sub(1);
            let y_dn = (y + 1).min(eff_h - 1);
            let row_off = y * sample_w;
            let up_off = y_up * sample_w;
            let dn_off = y_dn * sample_w;

            for x in 0..sample_w {
                let v = luma[row_off + x];
                let xl = x.saturating_sub(1);
                let xr = (x + 1).min(sample_w - 1);
                let gx = (luma[row_off + xr] - luma[row_off + xl]).abs();
                let gy = (luma[dn_off + x] - luma[up_off + x]).abs();
                let grad = (gx + gy).min(120.0);
                let w = 1.0 + 0.25 * grad;

                raw.push(v);
                weights.push(w);
                w_sum += w;
                w_val_sum += w * v;
            }
            r += row_step;
        }

        if w_sum <= 1e-6 {
            return None;
        }
        let mu = w_val_sum / w_sum;
        let mut centered = Vec::with_capacity(raw.len());
        let mut var = 0.0f64;
        for (&v, &w) in raw.iter().zip(weights.iter()) {
            let d = v - mu;
            centered.push(d);
            var += w * d * d;
        }

        Some(Self {
            strip_rel_top,
            strip_h,
            row_step,
            centered,
            weights,
            weight_sum: w_sum,
            weighted_var: var,
        })
    }

    /// Mean weighted variance per unit weight (`sigma^2`). Very low values mean flat/blank area.
    fn normalized_variance(&self) -> f64 {
        self.weighted_var / self.weight_sum.max(1.0)
    }

    /// Evaluates gradient-weighted NCC against candidate strip at `cand_rel_top` in `next_luma`.
    fn score_at(&self, next_luma: &[f64], sample_w: usize, cand_rel_top: usize) -> f64 {
        if self.weighted_var <= 1e-6 {
            return 0.0;
        }

        // Weighted mean of candidate patch.
        let mut w_c_sum = 0.0f64;
        let mut idx = 0usize;
        let mut r = 0usize;
        while r < self.strip_h {
            let row_off = (cand_rel_top + r) * sample_w;
            for x in 0..sample_w {
                w_c_sum += self.weights[idx] * next_luma[row_off + x];
                idx += 1;
            }
            r += self.row_step;
        }
        let mu_c = w_c_sum / self.weight_sum;

        // Weighted covariance and candidate variance.
        let mut cov = 0.0f64;
        let mut var_c = 0.0f64;
        idx = 0;
        r = 0;
        while r < self.strip_h {
            let row_off = (cand_rel_top + r) * sample_w;
            for x in 0..sample_w {
                let dc = next_luma[row_off + x] - mu_c;
                let w = self.weights[idx];
                cov += w * self.centered[idx] * dc;
                var_c += w * dc * dc;
                idx += 1;
            }
            r += self.row_step;
        }

        let denom = (self.weighted_var * var_c).sqrt();
        if denom <= 1e-6 { 0.0 } else { cov / denom }
    }
}

/// Computes mean absolute RGB difference between `prev` at `[prev_top .. prev_top + rows)` and
/// `next` at `[next_top .. next_top + rows)` across `[x_start..x_end)`.
#[allow(clippy::too_many_arguments)]
fn strip_rgb_mae(
    prev: &[u8],
    next: &[u8],
    width: u32,
    prev_top: u32,
    next_top: u32,
    rows: u32,
    x_start: u32,
    x_end: u32,
    row_stride: u32,
    x_stride: u32,
) -> f64 {
    if rows == 0 || x_start >= x_end {
        return 255.0;
    }
    let w = width as usize;
    let mut total = 0u64;
    let mut count = 0u64;
    let mut r = 0u32;
    while r < rows {
        let p_row = ((prev_top + r) as usize) * w;
        let n_row = ((next_top + r) as usize) * w;
        let mut x = x_start;
        while x < x_end {
            let pi = (p_row + (x as usize)) * 4;
            let ni = (n_row + (x as usize)) * 4;
            total += u64::from(prev[pi].abs_diff(next[ni]))
                + u64::from(prev[pi + 1].abs_diff(next[ni + 1]))
                + u64::from(prev[pi + 2].abs_diff(next[ni + 2]));
            count += 1;
            x += x_stride;
        }
        r += row_stride;
    }
    if count == 0 {
        255.0
    } else {
        (total as f64) / ((count as f64) * 3.0)
    }
}

/// Locates vertical downward scroll displacement `dy` using coarse-to-fine gradient-weighted NCC,
/// blank-strip fallback, RGB MAE verification, and full-overlap disambiguation.
#[allow(clippy::too_many_arguments)]
fn find_scroll_displacement(
    prev: &[u8],
    next: &[u8],
    width: u32,
    eff_top: u32,
    eff_bot: u32,
    x_start: u32,
    x_end: u32,
    last_dy: Option<u32>,
    config: &StitchConfig,
) -> MatchResult {
    let eff_h = eff_bot.saturating_sub(eff_top);
    let roi_w = x_end.saturating_sub(x_start);
    if eff_h < 48 || roi_w < 16 {
        return MatchResult::LowConfidence { best_ncc: 0.0 };
    }

    let strip_h = if eff_h >= 160 {
        let min_s = config.strip_height_min.min(config.strip_height_max);
        let max_s = config.strip_height_min.max(config.strip_height_max);
        (eff_h / 4).clamp(min_s, max_s)
    } else {
        (eff_h / 3).clamp(
            24,
            config.strip_height_min.min(eff_h.saturating_sub(8)).max(24),
        )
    } as usize;

    // Coarse horizontal subsampling (~240 samples/row) for ~2ms search speed.
    let coarse_x_step = (roi_w / 240).max(1);
    let (prev_coarse, cw, ch) =
        extract_luma_plane(prev, width, eff_top, eff_bot, x_start, x_end, coarse_x_step);
    let (next_coarse, _, _) =
        extract_luma_plane(next, width, eff_top, eff_bot, x_start, x_end, coarse_x_step);

    // Adaptive strip selection: prefer the bottommost `strip_h` rows; if blank/pure white,
    // step upward within the bottom ~65% of the effective viewport to find textured content.
    let min_allowed_rel_top = ch / 3;
    let mut chosen_rel_top = ch.saturating_sub(strip_h);
    let mut coarse_template: Option<WeightedTemplate> = None;
    let step_up = (strip_h / 2).max(16);

    loop {
        if let Some(tpl) = WeightedTemplate::build(&prev_coarse, cw, ch, chosen_rel_top, strip_h, 2)
            && tpl.normalized_variance() >= 8.0
        {
            coarse_template = Some(tpl);
            break;
        }
        if chosen_rel_top <= min_allowed_rel_top + step_up {
            break;
        }
        chosen_rel_top -= step_up;
    }

    let Some(coarse_tpl) = coarse_template else {
        return MatchResult::LowConfidence { best_ncc: 0.0 };
    };

    let min_dy = 2usize;
    if coarse_tpl.strip_rel_top < min_dy {
        return MatchResult::LowConfidence { best_ncc: 0.0 };
    }
    let max_cand = coarse_tpl.strip_rel_top - min_dy;

    // Coarse vertical scan (every 2px).
    let mut coarse_scores: Vec<(usize, f64)> = Vec::with_capacity(max_cand / 2 + 2);
    let mut y_cand = 0usize;
    while y_cand <= max_cand {
        let s = coarse_tpl.score_at(&next_coarse, cw, y_cand);
        coarse_scores.push((y_cand, s));
        y_cand += 2;
    }
    if !max_cand.is_multiple_of(2) {
        let s = coarse_tpl.score_at(&next_coarse, cw, max_cand);
        coarse_scores.push((max_cand, s));
    }

    // Pick top 6 distinct peaks (at least 6px apart) for high-precision refinement.
    coarse_scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut peaks: Vec<usize> = Vec::with_capacity(6);
    for &(cand_y, score) in &coarse_scores {
        if peaks.len() >= 6 {
            break;
        }
        if !peaks.is_empty() && score < config.min_ncc_confidence - 0.25 {
            break;
        }
        if peaks.iter().all(|&p| p.abs_diff(cand_y) >= 6) {
            peaks.push(cand_y);
        }
    }
    if peaks.is_empty() {
        return MatchResult::LowConfidence { best_ncc: 0.0 };
    }

    // Fine pass: higher horizontal resolution + every single row (`row_step = 1`).
    let fine_x_step = (roi_w / 480).max(1);
    let (prev_fine, fw, fh) =
        extract_luma_plane(prev, width, eff_top, eff_bot, x_start, x_end, fine_x_step);
    let (next_fine, _, _) =
        extract_luma_plane(next, width, eff_top, eff_bot, x_start, x_end, fine_x_step);

    let Some(fine_tpl) =
        WeightedTemplate::build(&prev_fine, fw, fh, coarse_tpl.strip_rel_top, strip_h, 1)
    else {
        return MatchResult::LowConfidence { best_ncc: 0.0 };
    };

    #[derive(Clone, Copy)]
    struct CandidateEval {
        dy: u32,
        ncc: f64,
        o_mae: f64,
        combined: f64,
    }

    let mut best_raw_ncc = f64::NEG_INFINITY;
    let mut verified: Vec<CandidateEval> = Vec::new();
    let mut evaluated_ys: Vec<usize> = Vec::new();

    for peak in peaks {
        let lo = peak.saturating_sub(3);
        let hi = (peak + 3).min(max_cand);
        for y in lo..=hi {
            if evaluated_ys.contains(&y) {
                continue;
            }
            evaluated_ys.push(y);

            let ncc = fine_tpl.score_at(&next_fine, fw, y);
            if ncc > best_raw_ncc {
                best_raw_ncc = ncc;
            }
            if ncc < config.min_ncc_confidence {
                continue;
            }

            let dy = (fine_tpl.strip_rel_top - y) as u32;
            let s_mae = strip_rgb_mae(
                prev,
                next,
                width,
                eff_top + (fine_tpl.strip_rel_top as u32),
                eff_top + (y as u32),
                strip_h as u32,
                x_start,
                x_end,
                2,
                fine_x_step.max(2),
            );
            if s_mae > config.max_rgb_mae {
                continue;
            }

            // Extended full-overlap verification to disambiguate repetitive rows / tables.
            let overlap_h = eff_h.saturating_sub(dy);
            let overlap_stride = (overlap_h / 48).max(1);
            let o_mae = strip_rgb_mae(
                prev,
                next,
                width,
                eff_top + dy,
                eff_top,
                overlap_h,
                x_start,
                x_end,
                overlap_stride,
                fine_x_step.max(2),
            );
            if o_mae > config.max_overlap_mae {
                continue;
            }

            let combined = ncc - (o_mae / 255.0) * 0.65 - (s_mae / 255.0) * 0.35;
            verified.push(CandidateEval {
                dy,
                ncc,
                o_mae,
                combined,
            });
        }
    }

    if verified.is_empty() {
        return MatchResult::LowConfidence {
            best_ncc: if best_raw_ncc.is_finite() {
                best_raw_ncc
            } else {
                0.0
            },
        };
    }

    verified.sort_by(|a, b| b.combined.total_cmp(&a.combined));
    let top_score = verified[0].combined;

    // Among near-identical candidates (within 0.005 score, e.g. strictly periodic stripes),
    // prefer the displacement closest to the previous scroll step (or smaller conservative `dy`).
    let mut best = verified[0];
    let mut best_o_mae = verified[0].o_mae;
    let near_ties: Vec<CandidateEval> = verified
        .into_iter()
        .filter(|c| top_score - c.combined <= 0.005)
        .collect();
    if near_ties.len() > 1 {
        if let Some(prev_dy) = last_dy {
            if let Some(&closest) = near_ties.iter().min_by_key(|c| c.dy.abs_diff(prev_dy)) {
                best = closest;
                best_o_mae = closest.o_mae;
            }
        } else if let Some(&smallest) = near_ties.iter().min_by_key(|c| c.dy) {
            best = smallest;
            best_o_mae = smallest.o_mae;
        }
    }

    // Guard against strictly periodic / repeating tables where a tiny non-scroll animation (e.g.
    // blinking badge or clock) passes `region_change_metrics` and would otherwise phantom-stitch
    // duplicate rows at `dy = period` forever. If zero displacement fits the effective region as
    // well as or better than `best.dy` with very small absolute error, treat as unchanged.
    let zero_stride = (eff_h / 48).max(1);
    let zero_mae = strip_rgb_mae(
        prev,
        next,
        width,
        eff_top,
        eff_top,
        eff_h,
        x_start,
        x_end,
        zero_stride,
        fine_x_step.max(2),
    );
    if zero_mae < 12.0 && zero_mae <= best_o_mae + 0.5 {
        return MatchResult::Unchanged;
    }

    MatchResult::Matched {
        dy: best.dy,
        confidence: best.ncc,
    }
}

/// Applies gentle linear seam feathering across the bottom `feather_rows` of `canvas_rgba`
/// against the corresponding overlap rows right above `new_start_row` in `next_frame`.
///
/// When overlapping pixels match identically, linear interpolation preserves bit-exact color.
fn feather_seam(
    canvas_rgba: &mut [u8],
    canvas_height: u32,
    next_frame: &[u8],
    new_start_row: u32,
    width: u32,
    feather_rows: u32,
) {
    let row_bytes = (width as usize) * 4;
    let denom = f64::from(feather_rows) + 1.0;
    for k in 0..feather_rows {
        let t = ((f64::from(k) + 1.0) / denom) as f32;
        let inv = 1.0 - t;
        let dst_row = ((canvas_height - feather_rows + k) as usize) * row_bytes;
        let src_row = ((new_start_row - feather_rows + k) as usize) * row_bytes;

        for x in 0..(width as usize) {
            let di = dst_row + x * 4;
            let si = src_row + x * 4;
            canvas_rgba[di] =
                (f32::from(canvas_rgba[di]) * inv + f32::from(next_frame[si]) * t).round() as u8;
            canvas_rgba[di + 1] = (f32::from(canvas_rgba[di + 1]) * inv
                + f32::from(next_frame[si + 1]) * t)
                .round() as u8;
            canvas_rgba[di + 2] = (f32::from(canvas_rgba[di + 2]) * inv
                + f32::from(next_frame[si + 2]) * t)
                .round() as u8;
            canvas_rgba[di + 3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Generates a rich deterministic synthetic document (like a webpage/report with headings,
    /// distinct colored badges, horizontal rules, and textured text-like blocks) so every row
    /// has realistic gradients and unique content.
    fn make_synthetic_document(width: u32, height: u32) -> Vec<u8> {
        let mut buf = vec![255u8; (width as usize) * (height as usize) * 4];
        for y in 0..height {
            let band = y / 36;
            let local_y = y % 36;
            for x in 0..width {
                let idx = ((y * width + x) * 4) as usize;
                // Subtle alternating light paper background
                let mut r = if band % 2 == 0 { 250u8 } else { 244u8 };
                let mut g = if band % 2 == 0 { 251u8 } else { 247u8 };
                let mut b = 253u8;

                // Divider line at bottom of each band
                if local_y == 35 {
                    r = 215;
                    g = 222;
                    b = 232;
                }

                // Unique per-band accent avatar/icon pill on the left
                if (16..44).contains(&x) && (6..30).contains(&local_y) {
                    r = ((band * 67 + 40) % 210) as u8;
                    g = ((band * 113 + 70) % 210) as u8;
                    b = ((band * 173 + 90) % 210) as u8;
                }

                // Pseudo-text glyph strokes with unique per-band hash patterns
                if x >= 56 && x + 28 < width && (8..26).contains(&local_y) {
                    let seed = (band
                        .wrapping_mul(2_654_435_761)
                        .wrapping_add((x / 5).wrapping_mul(224_682_251))
                        .wrapping_add((local_y / 3).wrapping_mul(326_648_991)))
                        >> 24;
                    let line_len = 80 + ((band * 53) % (width.saturating_sub(140).max(1)));
                    if x - 56 < line_len && (seed & 3) == 0 {
                        r = 30;
                        g = 41;
                        b = 59;
                    }
                }

                buf[idx] = r;
                buf[idx + 1] = g;
                buf[idx + 2] = b;
                buf[idx + 3] = 255;
            }
        }
        buf
    }

    /// Slices a viewport of height `view_h` at `scroll_y` from `doc`, optionally overlaying a
    /// persistent Sticky Header (`0..sticky_top`) and Sticky Footer (`view_h-sticky_bot..view_h`)
    /// plus a moving scrollbar thumb on the right edge.
    #[allow(clippy::too_many_arguments)]
    fn capture_viewport(
        doc: &[u8],
        width: u32,
        doc_h: u32,
        view_h: u32,
        scroll_y: u32,
        sticky_top: u32,
        sticky_bot: u32,
        simulate_scrollbar: bool,
    ) -> Vec<u8> {
        let mut frame = vec![255u8; (width as usize) * (view_h as usize) * 4];
        let row_bytes = (width as usize) * 4;
        let max_scroll = doc_h.saturating_sub(view_h);
        let sy = scroll_y.min(max_scroll);

        for y in 0..view_h {
            let dst_off = (y as usize) * row_bytes;
            if y < sticky_top {
                // Sticky navigation bar (dark slate header with bright logo & bottom border)
                for x in 0..width {
                    let i = dst_off + (x as usize) * 4;
                    let (r, g, b) = if y == sticky_top - 1
                        || ((16..52).contains(&x) && y >= 10 && y + 10 < sticky_top)
                    {
                        (51, 112, 255)
                    } else if (68..140).contains(&x) && y >= 14 && y + 14 < sticky_top {
                        (241, 245, 249)
                    } else {
                        (30, 41, 59)
                    };
                    frame[i] = r;
                    frame[i + 1] = g;
                    frame[i + 2] = b;
                    frame[i + 3] = 255;
                }
            } else if y >= view_h - sticky_bot {
                // Sticky footer bar (fixed bottom action bar)
                for x in 0..width {
                    let i = dst_off + (x as usize) * 4;
                    let (r, g, b) = if y == view_h - sticky_bot {
                        (203, 213, 225)
                    } else if (width / 2 - 40..width / 2 + 40).contains(&x) {
                        (16, 185, 129)
                    } else {
                        (241, 245, 249)
                    };
                    frame[i] = r;
                    frame[i + 1] = g;
                    frame[i + 2] = b;
                    frame[i + 3] = 255;
                }
            } else {
                let doc_y = sy + y;
                let src_off = (doc_y as usize) * row_bytes;
                frame[dst_off..dst_off + row_bytes]
                    .copy_from_slice(&doc[src_off..src_off + row_bytes]);
            }
        }

        // Optionally draw a moving Windows-style right scrollbar track + thumb.
        if simulate_scrollbar && width >= 220 {
            let track_x0 = width - 14;
            let thumb_h = 48u32.min(view_h / 3);
            let thumb_y = if max_scroll == 0 {
                0
            } else {
                ((u64::from(sy) * u64::from(view_h - thumb_h)) / u64::from(max_scroll)) as u32
            };
            for y in 0..view_h {
                let in_thumb = y >= thumb_y && y < thumb_y + thumb_h;
                let (r, g, b) = if in_thumb {
                    (148, 163, 184)
                } else {
                    (241, 245, 249)
                };
                for x in track_x0..width {
                    let i = ((y * width + x) * 4) as usize;
                    frame[i] = r;
                    frame[i + 1] = g;
                    frame[i + 2] = b;
                    frame[i + 3] = 255;
                }
            }
        }

        frame
    }

    #[test]
    fn stitches_smooth_scrolling_frames_accurately() {
        let width = 320;
        let doc_h = 1000;
        let view_h = 360;
        let doc = make_synthetic_document(width, doc_h);

        let mut stitcher = ScrollingStitcher::with_default_config();
        let scroll_positions = [0u32, 110, 235, 370, 510, 640];

        for (i, &sy) in scroll_positions.iter().enumerate() {
            let frame = capture_viewport(&doc, width, doc_h, view_h, sy, 0, 0, true);
            let rep = stitcher.push_frame(&frame, width, view_h).expect("push");
            if i == 0 {
                assert_eq!(rep.outcome, StitchStepOutcome::InitialFrame);
            } else {
                let expected_dy = sy - scroll_positions[i - 1];
                match rep.outcome {
                    StitchStepOutcome::Stitched { dy, confidence } => {
                        assert_eq!(dy, expected_dy, "step {i} dy mismatch");
                        assert!(confidence > 0.98, "expected high NCC, got {confidence}");
                    }
                    other => panic!("step {i}: expected Stitched, got {other:?}"),
                }
            }
        }

        let (stitched, out_w, out_h) = stitcher.finalize().expect("finalize");
        assert_eq!(out_w, width);
        assert_eq!(out_h, doc_h);
        assert_eq!(stitcher.sticky_top(), 0);
        assert_eq!(stitcher.sticky_bottom(), 0);

        // Verify content pixels (excluding the simulated moving scrollbar strip) match source ground truth!
        let check_w = width - 20;
        let mut total_err = 0u64;
        for y in 0..doc_h {
            for x in 0..check_w {
                let idx = ((y * width + x) * 4) as usize;
                total_err += u64::from(stitched[idx].abs_diff(doc[idx]))
                    + u64::from(stitched[idx + 1].abs_diff(doc[idx + 1]))
                    + u64::from(stitched[idx + 2].abs_diff(doc[idx + 2]));
            }
        }
        let mean_err = (total_err as f64) / ((doc_h * check_w * 3) as f64);
        assert!(
            mean_err < 0.05,
            "stitched pixels should be virtually bit-exact, mean_err={mean_err}"
        );
    }

    #[test]
    fn removes_sticky_header_and_sticky_footer_with_zero_ghosting() {
        let width = 360;
        let doc_h = 1100;
        let view_h = 420;
        let sticky_top = 48;
        let sticky_bot = 36;
        let doc = make_synthetic_document(width, doc_h);

        let mut stitcher = ScrollingStitcher::with_default_config();
        let scroll_positions = [0u32, 130, 270, 410, 550, 680];

        for (i, &sy) in scroll_positions.iter().enumerate() {
            let frame =
                capture_viewport(&doc, width, doc_h, view_h, sy, sticky_top, sticky_bot, true);
            let rep = stitcher.push_frame(&frame, width, view_h).expect("push");
            if i == 0 {
                assert_eq!(rep.outcome, StitchStepOutcome::InitialFrame);
            } else {
                let expected_dy = sy - scroll_positions[i - 1];
                match rep.outcome {
                    StitchStepOutcome::Stitched { dy, confidence } => {
                        assert_eq!(dy, expected_dy, "step {i} dy mismatch");
                        assert!(confidence > 0.98);
                    }
                    other => panic!("step {i}: expected Stitched, got {other:?}"),
                }
            }
        }

        assert_eq!(stitcher.sticky_top(), sticky_top);
        assert_eq!(stitcher.sticky_bottom(), sticky_bot);

        let (stitched, out_w, out_h) = stitcher.finalize().expect("finalize");
        assert_eq!(out_w, width);
        assert_eq!(out_h, doc_h);

        // Verify:
        // 1. Sticky header appears ONCE at the very top [0..sticky_top)
        // 2. Scrollable body [sticky_top..doc_h - sticky_bot) matches source document with ZERO header/footer ghosts!
        // 3. Sticky footer appears ONCE at the very bottom [doc_h - sticky_bot..doc_h)
        let header_probe_x = 80usize;
        let top_idx = (16 * (width as usize) + header_probe_x) * 4;
        assert_eq!(&stitched[top_idx..top_idx + 3], &[241, 245, 249]);

        // Count how many rows contain the distinctive sticky-header bottom blue accent line (51,112,255)
        let mut header_line_rows = 0u32;
        for y in 0..out_h {
            let i = ((y * width + 180) * 4) as usize;
            if stitched[i] == 51 && stitched[i + 1] == 112 && stitched[i + 2] == 255 {
                header_line_rows += 1;
            }
        }
        assert_eq!(
            header_line_rows, 1,
            "sticky header accent line must appear exactly once (zero ghosting)"
        );

        // Verify body matches ground truth document across [sticky_top .. doc_h - sticky_bot)
        let check_w = width - 20;
        let mut body_err = 0u64;
        let mut body_samples = 0u64;
        for y in sticky_top..(doc_h - sticky_bot) {
            for x in 0..check_w {
                let idx = ((y * width + x) * 4) as usize;
                body_err += u64::from(stitched[idx].abs_diff(doc[idx]))
                    + u64::from(stitched[idx + 1].abs_diff(doc[idx + 1]))
                    + u64::from(stitched[idx + 2].abs_diff(doc[idx + 2]));
                body_samples += 3;
            }
        }
        let mean_body_err = (body_err as f64) / (body_samples as f64);
        assert!(
            mean_body_err < 0.05,
            "body should be completely free of sticky ghosts, mean_body_err={mean_body_err}"
        );

        // Verify sticky footer appears at the bottom
        let footer_y = out_h - sticky_bot / 2;
        let fi = ((footer_y * width + width / 2) * 4) as usize;
        assert_eq!(&stitched[fi..fi + 3], &[16, 185, 129]);
    }

    #[test]
    fn detects_end_of_scroll_after_two_unchanged_frames_and_ignores_duplicates() {
        let width = 300;
        let doc_h = 600;
        let view_h = 360;
        let doc = make_synthetic_document(width, doc_h);

        let mut stitcher = ScrollingStitcher::with_default_config();
        let f0 = capture_viewport(&doc, width, doc_h, view_h, 0, 0, 0, false);
        let f1 = capture_viewport(&doc, width, doc_h, view_h, 120, 0, 0, false);
        let f2 = capture_viewport(&doc, width, doc_h, view_h, 240, 0, 0, false);

        assert_eq!(
            stitcher.push_frame(&f0, width, view_h).unwrap().outcome,
            StitchStepOutcome::InitialFrame
        );
        // Duplicate of Frame 0 before scrolling: ignored once, does not corrupt canvas.
        assert_eq!(
            stitcher.push_frame(&f0, width, view_h).unwrap().outcome,
            StitchStepOutcome::DuplicateIgnored {
                consecutive_unchanged: 1
            }
        );
        assert_eq!(stitcher.total_height(), view_h);

        // Real scroll resets unchanged counter.
        assert!(matches!(
            stitcher.push_frame(&f1, width, view_h).unwrap().outcome,
            StitchStepOutcome::Stitched { dy: 120, .. }
        ));
        assert!(matches!(
            stitcher.push_frame(&f2, width, view_h).unwrap().outcome,
            StitchStepOutcome::Stitched { dy: 120, .. }
        ));
        assert_eq!(stitcher.total_height(), doc_h);

        // At bottom: 1st unchanged frame -> DuplicateIgnored; 2nd consecutive -> ReachedEnd!
        assert_eq!(
            stitcher.push_frame(&f2, width, view_h).unwrap().outcome,
            StitchStepOutcome::DuplicateIgnored {
                consecutive_unchanged: 1
            }
        );
        assert_eq!(
            stitcher.push_frame(&f2, width, view_h).unwrap().outcome,
            StitchStepOutcome::ReachedEnd
        );
        assert_eq!(stitcher.total_height(), doc_h);
    }

    #[test]
    fn enforces_max_canvas_height_cap_safely() {
        let width = 300;
        let doc_h = 1200;
        let view_h = 340;
        let doc = make_synthetic_document(width, doc_h);

        let cfg = StitchConfig {
            max_canvas_height: 500,
            ..StitchConfig::default()
        };
        let mut stitcher = ScrollingStitcher::new(cfg);

        let f0 = capture_viewport(&doc, width, doc_h, view_h, 0, 0, 0, false);
        let f1 = capture_viewport(&doc, width, doc_h, view_h, 100, 0, 0, false);
        let f2 = capture_viewport(&doc, width, doc_h, view_h, 220, 0, 0, false);
        let f3 = capture_viewport(&doc, width, doc_h, view_h, 340, 0, 0, false);

        stitcher.push_frame(&f0, width, view_h).unwrap();
        assert_eq!(stitcher.total_height(), 340);

        let r1 = stitcher.push_frame(&f1, width, view_h).unwrap();
        assert!(matches!(
            r1.outcome,
            StitchStepOutcome::Stitched { dy: 100, .. }
        ));
        assert_eq!(r1.total_height, 440);

        // Next scroll of +120 would reach 560, must clamp cleanly at 500 (+60 rows) and report MaxHeightReached!
        let r2 = stitcher.push_frame(&f2, width, view_h).unwrap();
        assert_eq!(
            r2.outcome,
            StitchStepOutcome::MaxHeightReached { appended_rows: 60 }
        );
        assert_eq!(r2.total_height, 500);
        assert!(stitcher.is_capped());

        // Subsequent pushes do not grow memory further.
        let r3 = stitcher.push_frame(&f3, width, view_h).unwrap();
        assert_eq!(
            r3.outcome,
            StitchStepOutcome::MaxHeightReached { appended_rows: 0 }
        );
        let (final_rgba, out_w, out_h) = stitcher.finalize().unwrap();
        assert_eq!((out_w, out_h), (width, 500));
        assert_eq!(final_rgba.len(), (width as usize) * 500 * 4);
    }

    #[test]
    fn handles_blank_white_bottom_gap_via_adaptive_strip_fallback_and_builds_thumbnail() {
        let width = 300;
        let doc_h = 800;
        let view_h = 380;
        let mut doc = make_synthetic_document(width, doc_h);

        // Paint a large pure-white gap across rows 260..390 (right across Frame 0's bottom strip!).
        for y in 260..390 {
            for x in 0..width {
                let idx = ((y * width + x) * 4) as usize;
                doc[idx] = 255;
                doc[idx + 1] = 255;
                doc[idx + 2] = 255;
                doc[idx + 3] = 255;
            }
        }

        let mut stitcher = ScrollingStitcher::with_default_config();
        let f0 = capture_viewport(&doc, width, doc_h, view_h, 0, 0, 0, false);
        let f1 = capture_viewport(&doc, width, doc_h, view_h, 110, 0, 0, false);

        stitcher.push_frame(&f0, width, view_h).unwrap();
        let r1 = stitcher.push_frame(&f1, width, view_h).unwrap();
        match r1.outcome {
            StitchStepOutcome::Stitched { dy, confidence } => {
                assert_eq!(dy, 110);
                assert!(confidence > 0.95);
            }
            other => panic!("adaptive strip fallback should stitch cleanly, got {other:?}"),
        }

        // Verify live thumbnail generation preserves aspect ratio and valid RGBA size.
        let (thumb, tw, th) = stitcher
            .build_thumbnail(140, 260)
            .expect("thumbnail should build");
        assert!(tw <= 140 && th <= 260 && tw > 0 && th > 0);
        assert_eq!(thumb.len(), (tw as usize) * (th as usize) * 4);
    }

    #[test]
    fn rejects_mismatched_dimensions_and_pure_blank_frames_gracefully() {
        let mut stitcher = ScrollingStitcher::with_default_config();
        assert!(stitcher.push_frame(&[], 0, 100).is_err());

        let blank_a = vec![255u8; 240 * 300 * 4];
        stitcher.push_frame(&blank_a, 240, 300).unwrap();

        // Dimension mismatch returns typed Err instead of panicking.
        let wrong = vec![255u8; 200 * 300 * 4];
        assert!(stitcher.push_frame(&wrong, 200, 300).is_err());

        // Blank frame with slightly different uniform gray cannot be matched -> LowConfidence (never corrupts).
        let mut blank_b = vec![240u8; 240 * 300 * 4];
        for px in blank_b.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        let rep = stitcher.push_frame(&blank_b, 240, 300).unwrap();
        assert!(matches!(
            rep.outcome,
            StitchStepOutcome::LowConfidence { .. }
        ));
        assert_eq!(stitcher.total_height(), 300);
    }

    #[test]
    fn pure_white_and_repeating_table_with_minor_animation_stop_instead_of_looping() {
        let width = 300u32;
        let view_h = 360u32;

        // 1) Pure white unscrollable page -> DuplicateIgnored then ReachedEnd.
        let white = vec![255u8; (width as usize) * (view_h as usize) * 4];
        let mut s_white = ScrollingStitcher::with_default_config();
        assert_eq!(
            s_white.push_frame(&white, width, view_h).unwrap().outcome,
            StitchStepOutcome::InitialFrame
        );
        assert_eq!(
            s_white.push_frame(&white, width, view_h).unwrap().outcome,
            StitchStepOutcome::DuplicateIgnored {
                consecutive_unchanged: 1
            }
        );
        assert_eq!(
            s_white.push_frame(&white, width, view_h).unwrap().outcome,
            StitchStepOutcome::ReachedEnd
        );
        assert_eq!(s_white.total_height(), view_h);

        // 2) Strictly periodic repeating table (period = 40px) with a small blinking badge/toast
        //    that exceeds `region_change_metrics` (changed_ratio > 0.004) without actually scrolling.
        let make_periodic_table = |toggle_badge: bool| -> Vec<u8> {
            let mut buf = vec![255u8; (width as usize) * (view_h as usize) * 4];
            for y in 0..view_h {
                let ly = y % 40;
                for x in 0..width {
                    let i = ((y * width + x) * 4) as usize;
                    let (mut r, mut g, mut b) = if ly == 39 {
                        (180u8, 190, 205)
                    } else if (20..120).contains(&x) && (12..24).contains(&ly) {
                        (30, 41, 59)
                    } else {
                        (250, 251, 253)
                    };
                    if toggle_badge && (210..248).contains(&x) && (148..178).contains(&y) {
                        r = 220;
                        g = 38;
                        b = 38;
                    }
                    buf[i] = r;
                    buf[i + 1] = g;
                    buf[i + 2] = b;
                    buf[i + 3] = 255;
                }
            }
            buf
        };

        let table_a = make_periodic_table(false);
        let table_b = make_periodic_table(true);
        let mut s_table = ScrollingStitcher::with_default_config();
        assert_eq!(
            s_table.push_frame(&table_a, width, view_h).unwrap().outcome,
            StitchStepOutcome::InitialFrame
        );
        assert_eq!(
            s_table.push_frame(&table_b, width, view_h).unwrap().outcome,
            StitchStepOutcome::DuplicateIgnored {
                consecutive_unchanged: 1
            }
        );
        assert_eq!(
            s_table.push_frame(&table_b, width, view_h).unwrap().outcome,
            StitchStepOutcome::ReachedEnd
        );
        assert_eq!(
            s_table.total_height(),
            view_h,
            "periodic table with small animation must not phantom-stitch duplicate rows"
        );

        // 3) Same periodic table WITH a unique row badge that genuinely scrolls upward by 40px
        //    must still stitch cleanly at `dy = 40`.
        let make_periodic_with_badge_at = |badge_y: u32| -> Vec<u8> {
            let mut buf = make_periodic_table(false);
            for y in badge_y..(badge_y + 24).min(view_h) {
                for x in 210..248 {
                    let i = ((y * width + x) * 4) as usize;
                    buf[i] = 220;
                    buf[i + 1] = 38;
                    buf[i + 2] = 38;
                    buf[i + 3] = 255;
                }
            }
            buf
        };
        let mut s_real = ScrollingStitcher::with_default_config();
        let moved_0 = make_periodic_with_badge_at(190);
        let moved_1 = make_periodic_with_badge_at(150);
        s_real.push_frame(&moved_0, width, view_h).unwrap();
        let rep_moved = s_real.push_frame(&moved_1, width, view_h).unwrap();
        assert!(
            matches!(
                rep_moved.outcome,
                StitchStepOutcome::Stitched { dy: 40, .. }
            ),
            "genuinely scrolled periodic table with unique badge must stitch at dy=40, got {:?}",
            rep_moved.outcome
        );
    }

    #[test]
    fn sticky_footer_hit_cap_keeps_total_height_and_buffer_consistent() {
        let width = 320u32;
        let doc_h = 800u32;
        let view_h = 380u32;
        let sticky_top = 40u32;
        let sticky_bot = 36u32;
        let doc = make_synthetic_document(width, doc_h);

        let cfg = StitchConfig {
            max_canvas_height: 410,
            ..StitchConfig::default()
        };
        let mut stitcher = ScrollingStitcher::new(cfg);
        let f0 = capture_viewport(&doc, width, doc_h, view_h, 0, sticky_top, sticky_bot, false);
        let f1 = capture_viewport(
            &doc, width, doc_h, view_h, 120, sticky_top, sticky_bot, false,
        );

        stitcher.push_frame(&f0, width, view_h).unwrap();
        let rep = stitcher.push_frame(&f1, width, view_h).unwrap();
        assert!(matches!(
            rep.outcome,
            StitchStepOutcome::MaxHeightReached { .. }
        ));
        let (out, out_w, out_h) = stitcher.finalize().unwrap();
        assert_eq!(out_w, width);
        assert_eq!(out_h, stitcher.total_height());
        assert_eq!(out.len(), (out_w as usize) * (out_h as usize) * 4);
        assert!(stitcher.build_thumbnail(120, 200).is_some());
    }
}

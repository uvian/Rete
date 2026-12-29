//! Pure-memory, zero-Win32 text editing kernel and soft-wrapping layout model for the native
//! canvas inline text editor (Session 14D).
//!
//! All byte indices (`caret`, `anchor`, `ImePreedit::cursor_bytes`, `WrappedLine` spans) are
//! strictly maintained on valid UTF-8 character boundaries so CJK, combining sequences, and
//! non-BMP emoji never panic.

/// Maximum number of local edit snapshots retained inside an active inline text session.
pub const MAX_DRAFT_UNDO_STEPS: usize = 64;

/// Active IME preedit/composition string rendered inline with an underline before commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImePreedit {
    pub text: String,
    /// Caret offset in UTF-8 bytes relative to the start of `text`.
    pub cursor_bytes: usize,
}

impl ImePreedit {
    pub fn new(text: String, cursor_bytes: usize) -> Self {
        let clamped = clamp_char_boundary(&text, cursor_bytes);
        Self {
            text,
            cursor_bytes: clamped,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DraftSnapshot {
    text: String,
    caret: usize,
    anchor: usize,
}

/// Pure-memory editable text state with selection, word navigation, IME preedit preview, and
/// bounded local undo/redo (isolated from external annotation history).
#[derive(Debug, Clone)]
pub struct TextDraft {
    text: String,
    caret: usize,
    anchor: usize,
    ime_preedit: Option<ImePreedit>,
    undo_stack: Vec<DraftSnapshot>,
    redo_stack: Vec<DraftSnapshot>,
    preferred_x: Option<i32>,
}

impl Default for TextDraft {
    fn default() -> Self {
        Self::new("")
    }
}

impl TextDraft {
    /// Creates a new `TextDraft` with normalized `\n` line endings and caret placed at the end.
    pub fn new(initial: &str) -> Self {
        let text = normalize_newlines(initial);
        let end = text.len();
        Self {
            text,
            caret: end,
            anchor: end,
            ime_preedit: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            preferred_x: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    #[cfg(test)]
    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn ime_preedit(&self) -> Option<&ImePreedit> {
        self.ime_preedit.as_ref()
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    /// Returns normalized `(start_byte, end_byte)` of the active selection, if non-empty.
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        if self.caret == self.anchor {
            None
        } else {
            Some((self.caret.min(self.anchor), self.caret.max(self.anchor)))
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        let (lo, hi) = self.selection_range()?;
        self.text.get(lo..hi)
    }

    #[cfg(test)]
    pub fn preferred_x(&self) -> Option<i32> {
        self.preferred_x
    }

    fn snapshot(&self) -> DraftSnapshot {
        DraftSnapshot {
            text: self.text.clone(),
            caret: self.caret,
            anchor: self.anchor,
        }
    }

    fn push_undo_snapshot(&mut self) {
        let snap = self.snapshot();
        if self.undo_stack.last() == Some(&snap) {
            return;
        }
        if self.undo_stack.len() >= MAX_DRAFT_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(snap);
        self.redo_stack.clear();
    }

    fn replace_range_without_undo(&mut self, lo: usize, hi: usize, replacement: &str) {
        let s_lo = clamp_char_boundary(&self.text, lo);
        let s_hi = clamp_char_boundary(&self.text, hi).max(s_lo);
        self.text.replace_range(s_lo..s_hi, replacement);
        let next = s_lo + replacement.len();
        self.caret = next;
        self.anchor = next;
        self.preferred_x = None;
    }

    fn delete_selection_without_undo(&mut self) -> bool {
        let Some((lo, hi)) = self.selection_range() else {
            return false;
        };
        self.replace_range_without_undo(lo, hi, "");
        true
    }

    /// Deletes the active selection if present, recording a local undo snapshot.
    pub fn delete_selection(&mut self) -> bool {
        if !self.has_selection() {
            return false;
        }
        self.ime_preedit = None;
        self.push_undo_snapshot();
        self.delete_selection_without_undo()
    }

    /// Inserts `s` (replacing any active selection) and records an undo snapshot.
    pub fn insert_text(&mut self, s: &str) {
        let clean = normalize_newlines(s);
        if clean.is_empty() && !self.has_selection() {
            return;
        }
        self.ime_preedit = None;
        self.push_undo_snapshot();
        let (lo, hi) = self.selection_range().unwrap_or((self.caret, self.caret));
        self.replace_range_without_undo(lo, hi, &clean);
    }

    pub fn insert_newline(&mut self) {
        self.insert_text("\n");
    }

    /// Deletes the active selection or the character immediately preceding the caret.
    pub fn backspace(&mut self) {
        self.ime_preedit = None;
        if self.has_selection() {
            self.push_undo_snapshot();
            self.delete_selection_without_undo();
            return;
        }
        if self.caret == 0 {
            return;
        }
        let prev = prev_char_boundary(&self.text, self.caret);
        self.push_undo_snapshot();
        self.replace_range_without_undo(prev, self.caret, "");
    }

    /// Deletes the active selection or the word preceding the caret (`Ctrl+Backspace`).
    pub fn backspace_word(&mut self) {
        self.ime_preedit = None;
        if self.has_selection() {
            self.push_undo_snapshot();
            self.delete_selection_without_undo();
            return;
        }
        if self.caret == 0 {
            return;
        }
        let prev = prev_word_boundary(&self.text, self.caret);
        if prev == self.caret {
            return;
        }
        self.push_undo_snapshot();
        self.replace_range_without_undo(prev, self.caret, "");
    }

    /// Deletes the active selection or the character immediately following the caret.
    pub fn delete_forward(&mut self) {
        self.ime_preedit = None;
        if self.has_selection() {
            self.push_undo_snapshot();
            self.delete_selection_without_undo();
            return;
        }
        if self.caret >= self.text.len() {
            return;
        }
        let next = next_char_boundary(&self.text, self.caret);
        self.push_undo_snapshot();
        self.replace_range_without_undo(self.caret, next, "");
    }

    /// Deletes the active selection or the word following the caret (`Ctrl+Delete`).
    pub fn delete_word_forward(&mut self) {
        self.ime_preedit = None;
        if self.has_selection() {
            self.push_undo_snapshot();
            self.delete_selection_without_undo();
            return;
        }
        if self.caret >= self.text.len() {
            return;
        }
        let next = next_word_boundary(&self.text, self.caret);
        if next == self.caret {
            return;
        }
        self.push_undo_snapshot();
        self.replace_range_without_undo(self.caret, next, "");
    }

    /// Places the caret at `byte_idx` (clamped to a valid UTF-8 boundary).
    pub fn set_caret(&mut self, byte_idx: usize, extend_selection: bool) {
        let clamped = clamp_char_boundary(&self.text, byte_idx);
        self.caret = clamped;
        if !extend_selection {
            self.anchor = clamped;
        }
        self.preferred_x = None;
    }

    pub fn move_left(&mut self, extend_selection: bool, by_word: bool) {
        if !extend_selection
            && !by_word
            && let Some((lo, _)) = self.selection_range()
        {
            self.caret = lo;
            self.anchor = lo;
            self.preferred_x = None;
            return;
        }
        let target = if by_word {
            prev_word_boundary(&self.text, self.caret)
        } else {
            prev_char_boundary(&self.text, self.caret)
        };
        self.caret = target;
        if !extend_selection {
            self.anchor = target;
        }
        self.preferred_x = None;
    }

    pub fn move_right(&mut self, extend_selection: bool, by_word: bool) {
        if !extend_selection
            && !by_word
            && let Some((_, hi)) = self.selection_range()
        {
            self.caret = hi;
            self.anchor = hi;
            self.preferred_x = None;
            return;
        }
        let target = if by_word {
            next_word_boundary(&self.text, self.caret)
        } else {
            next_char_boundary(&self.text, self.caret)
        };
        self.caret = target;
        if !extend_selection {
            self.anchor = target;
        }
        self.preferred_x = None;
    }

    /// Moves the caret one visual line up, preserving `preferred_x` across consecutive vertical moves.
    pub fn move_up(&mut self, layout: &WrappedTextLayout, extend_selection: bool, by_word: bool) {
        if by_word {
            self.move_home(layout, extend_selection, true);
            return;
        }
        let (cur_x, _) = layout.caret_point(self.caret);
        let pref_x = self.preferred_x.unwrap_or(cur_x);
        let line_idx = layout.line_index_for_byte(self.caret);
        if line_idx == 0 {
            let target = 0;
            self.caret = target;
            if !extend_selection {
                self.anchor = target;
            }
            self.preferred_x = Some(pref_x);
            return;
        }
        let prev_line = &layout.lines[line_idx - 1];
        let target = clamp_char_boundary(&self.text, prev_line.hit_test_x(pref_x));
        self.caret = target;
        if !extend_selection {
            self.anchor = target;
        }
        self.preferred_x = Some(pref_x);
    }

    /// Moves the caret one visual line down, preserving `preferred_x` across consecutive vertical moves.
    pub fn move_down(
        &mut self,
        layout: &WrappedTextLayout,
        extend_selection: bool,
        by_word: bool,
    ) {
        if by_word {
            self.move_end(layout, extend_selection, true);
            return;
        }
        let (cur_x, _) = layout.caret_point(self.caret);
        let pref_x = self.preferred_x.unwrap_or(cur_x);
        let line_idx = layout.line_index_for_byte(self.caret);
        if line_idx + 1 >= layout.lines.len() {
            let target = self.text.len();
            self.caret = target;
            if !extend_selection {
                self.anchor = target;
            }
            self.preferred_x = Some(pref_x);
            return;
        }
        let next_line = &layout.lines[line_idx + 1];
        let target = clamp_char_boundary(&self.text, next_line.hit_test_x(pref_x));
        self.caret = target;
        if !extend_selection {
            self.anchor = target;
        }
        self.preferred_x = Some(pref_x);
    }

    /// Moves caret to the start of the current visual line (or document start when `by_word` is true).
    pub fn move_home(
        &mut self,
        layout: &WrappedTextLayout,
        extend_selection: bool,
        by_word: bool,
    ) {
        let target = if by_word {
            0
        } else {
            let line_idx = layout.line_index_for_byte(self.caret);
            layout
                .lines
                .get(line_idx)
                .map(|l| clamp_char_boundary(&self.text, l.byte_start))
                .unwrap_or(0)
        };
        self.caret = target;
        if !extend_selection {
            self.anchor = target;
        }
        self.preferred_x = None;
    }

    /// Moves caret to the end of the current visual line (or document end when `by_word` is true).
    pub fn move_end(
        &mut self,
        layout: &WrappedTextLayout,
        extend_selection: bool,
        by_word: bool,
    ) {
        let target = if by_word {
            self.text.len()
        } else {
            let line_idx = layout.line_index_for_byte(self.caret);
            layout
                .lines
                .get(line_idx)
                .map(|l| clamp_char_boundary(&self.text, l.byte_end))
                .unwrap_or(self.text.len())
        };
        self.caret = target;
        if !extend_selection {
            self.anchor = target;
        }
        self.preferred_x = None;
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
        self.preferred_x = None;
    }

    /// Selects the contiguous word/character class run around `byte_idx` (double-click semantics).
    pub fn select_word_at(&mut self, byte_idx: usize) {
        if self.text.is_empty() {
            self.anchor = 0;
            self.caret = 0;
            return;
        }
        let clamped = clamp_char_boundary(&self.text, byte_idx);
        let probe = if clamped < self.text.len() {
            clamped
        } else {
            prev_char_boundary(&self.text, clamped)
        };
        let Some(ch) = self.text[probe..].chars().next() else {
            return;
        };
        let cls = char_class(ch);
        if cls == CharClass::Newline {
            let end = next_char_boundary(&self.text, probe);
            self.anchor = probe;
            self.caret = end;
            self.preferred_x = None;
            return;
        }
        let mut start = probe;
        while start > 0 {
            let p = prev_char_boundary(&self.text, start);
            let Some(pc) = self.text[p..].chars().next() else {
                break;
            };
            if char_class(pc) != cls {
                break;
            }
            start = p;
        }
        let mut end = next_char_boundary(&self.text, probe);
        while end < self.text.len() {
            let Some(nc) = self.text[end..].chars().next() else {
                break;
            };
            if char_class(nc) != cls {
                break;
            }
            end = next_char_boundary(&self.text, end);
        }
        self.anchor = start;
        self.caret = end;
        self.preferred_x = None;
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.ime_preedit = None;
        self.redo_stack.push(self.snapshot());
        self.text = prev.text;
        self.caret = clamp_char_boundary(&self.text, prev.caret);
        self.anchor = clamp_char_boundary(&self.text, prev.anchor);
        self.preferred_x = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.ime_preedit = None;
        self.undo_stack.push(self.snapshot());
        self.text = next.text;
        self.caret = clamp_char_boundary(&self.text, next.caret);
        self.anchor = clamp_char_boundary(&self.text, next.anchor);
        self.preferred_x = None;
        true
    }

    /// Updates or clears the active IME composition preview string without mutating `text`.
    pub fn set_ime_preedit(&mut self, preedit: Option<ImePreedit>) {
        self.ime_preedit = preedit.and_then(|p| {
            let clean = normalize_newlines(&p.text);
            if clean.is_empty() {
                None
            } else {
                let cursor = if clean.len() == p.text.len() {
                    clamp_char_boundary(&clean, p.cursor_bytes)
                } else {
                    let prefix_chars = p.text[..clamp_char_boundary(&p.text, p.cursor_bytes)]
                        .chars()
                        .count();
                    byte_offset_of_char(&clean, prefix_chars)
                };
                Some(ImePreedit {
                    text: clean,
                    cursor_bytes: cursor,
                })
            }
        });
    }

    /// Commits a finalized IME result string, clearing preedit and replacing any active selection.
    pub fn commit_ime_result(&mut self, text: &str) {
        self.ime_preedit = None;
        if text.is_empty() {
            return;
        }
        self.insert_text(text);
    }

    /// Returns `(display_text, preedit_byte_range, visual_caret_byte_pos)` for rendering and
    /// IME candidate positioning. When `ime_preedit` is active and text is selected, the preview
    /// temporarily replaces the selected range to match `commit_ime_result`.
    pub fn display_text_with_preedit(&self) -> (String, Option<(usize, usize)>, usize) {
        let Some(pre) = self.ime_preedit.as_ref().filter(|p| !p.text.is_empty()) else {
            return (self.text.clone(), None, self.caret);
        };
        let (lo, hi) = self.selection_range().unwrap_or((self.caret, self.caret));
        let mut out = String::with_capacity(self.text.len().saturating_sub(hi - lo) + pre.text.len());
        out.push_str(&self.text[..lo]);
        out.push_str(&pre.text);
        out.push_str(&self.text[hi..]);
        let pre_start = lo;
        let pre_end = lo + pre.text.len();
        let visual_caret = lo + clamp_char_boundary(&pre.text, pre.cursor_bytes);
        (out, Some((pre_start, pre_end)), visual_caret)
    }
}

/// One visual wrapped line inside `WrappedTextLayout`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrappedLine {
    /// Start byte offset (inclusive) in the full logical string.
    pub byte_start: usize,
    /// End byte offset (exclusive) in the full logical string (excludes trailing `\n`).
    pub byte_end: usize,
    /// Top pixel offset relative to text content origin.
    pub y: i32,
    /// Pixel advance width of this visual line.
    pub width: i32,
    /// `(char_end_byte_in_full_text, cumulative_x_px_from_line_start)` for every char on this line.
    pub char_offsets: Vec<(usize, i32)>,
}

impl WrappedLine {
    /// Finds the nearest character byte boundary on this line for horizontal coordinate `local_x`.
    pub fn hit_test_x(&self, local_x: i32) -> usize {
        if local_x <= 0 || self.char_offsets.is_empty() {
            return self.byte_start;
        }
        let mut prev_x = 0i32;
        let mut prev_b = self.byte_start;
        for &(end_b, end_x) in &self.char_offsets {
            let mid = prev_x + (end_x - prev_x) / 2;
            if local_x < mid {
                return prev_b;
            }
            prev_x = end_x;
            prev_b = end_b;
        }
        self.byte_end
    }

    /// Returns the horizontal pixel offset for `byte_idx` clamped onto `[byte_start, byte_end]`.
    pub fn x_for_byte(&self, byte_idx: usize) -> i32 {
        if byte_idx <= self.byte_start {
            return 0;
        }
        let mut last_x = 0i32;
        for &(end_b, end_x) in &self.char_offsets {
            if byte_idx <= end_b {
                return end_x;
            }
            last_x = end_x;
        }
        last_x
    }
}

/// Deterministic soft-wrapping layout shared identically between live editing and committed
/// `Annotation::Text` rendering so commit never introduces wrap jumps or coordinate drift.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrappedTextLayout {
    pub lines: Vec<WrappedLine>,
    pub line_h: i32,
    pub max_wrap_w: i32,
}

impl WrappedTextLayout {
    /// Builds wrapped lines for `text` using a single-line cumulative pixel measurement callback.
    ///
    /// `measure_cumulative` receives one hard-line segment (without `\n`) and returns a `Vec<i32>`
    /// holding the cumulative pixel width after each UTF-8 `char` in that segment.
    pub fn build<F>(text: &str, max_wrap_w: i32, line_h: i32, mut measure_cumulative: F) -> Self
    where
        F: FnMut(&str) -> Vec<i32>,
    {
        let safe_max_w = max_wrap_w.max(1);
        let safe_line_h = line_h.max(1);
        let mut lines = Vec::new();
        let mut seg_start = 0usize;

        loop {
            let rel_nl = text[seg_start..].find('\n');
            let seg_end = rel_nl.map(|off| seg_start + off).unwrap_or(text.len());
            let seg = &text[seg_start..seg_end];

            if seg.is_empty() {
                lines.push(WrappedLine {
                    byte_start: seg_start,
                    byte_end: seg_end,
                    y: (lines.len() as i32).saturating_mul(safe_line_h),
                    width: 0,
                    char_offsets: Vec::new(),
                });
            } else {
                let chars: Vec<(usize, char, usize)> = seg
                    .char_indices()
                    .map(|(off, ch)| (seg_start + off, ch, seg_start + off + ch.len_utf8()))
                    .collect();
                let raw_widths = measure_cumulative(seg);
                let mut cum_w = Vec::with_capacity(chars.len());
                let mut last_w = 0i32;
                for i in 0..chars.len() {
                    let w = raw_widths.get(i).copied().unwrap_or(last_w).max(last_w);
                    cum_w.push(w);
                    last_w = w;
                }

                let mut start_ci = 0usize;
                while start_ci < chars.len() {
                    let base_x = if start_ci == 0 {
                        0
                    } else {
                        cum_w[start_ci - 1]
                    };

                    // Find the furthest character that fits inside `safe_max_w` (always ≥1 char).
                    let mut fit_end = start_ci + 1;
                    while fit_end < chars.len() {
                        let candidate_w = cum_w[fit_end] - base_x;
                        if candidate_w <= safe_max_w {
                            fit_end += 1;
                        } else {
                            break;
                        }
                    }

                    let end_ci = if fit_end >= chars.len() {
                        chars.len()
                    } else {
                        choose_wrap_break(&chars, start_ci, fit_end)
                    };

                    let line_byte_start = chars[start_ci].0;
                    let line_byte_end = chars[end_ci - 1].2;
                    let mut char_offsets = Vec::with_capacity(end_ci - start_ci);
                    for ci in start_ci..end_ci {
                        char_offsets.push((chars[ci].2, (cum_w[ci] - base_x).max(0)));
                    }
                    let width = char_offsets.last().map(|&(_, x)| x).unwrap_or(0);
                    lines.push(WrappedLine {
                        byte_start: line_byte_start,
                        byte_end: line_byte_end,
                        y: (lines.len() as i32).saturating_mul(safe_line_h),
                        width,
                        char_offsets,
                    });
                    start_ci = end_ci;
                }
            }

            if rel_nl.is_some() {
                seg_start = seg_end + 1;
            } else {
                break;
            }
        }

        if lines.is_empty() {
            lines.push(WrappedLine {
                byte_start: 0,
                byte_end: 0,
                y: 0,
                width: 0,
                char_offsets: Vec::new(),
            });
        }

        Self {
            lines,
            line_h: safe_line_h,
            max_wrap_w: safe_max_w,
        }
    }

    /// Produces the explicitly `\n`-broken text string matching these exact visual lines.
    /// Passing this to `draw_edit_text_onto_pixmap_styled(..., max_width: None)` guarantees
    /// 0-pixel wrap parity between live editing and committed `Annotation::Text` rendering.
    pub fn wrapped_text(&self, source: &str) -> String {
        let mut out = String::with_capacity(source.len() + self.lines.len());
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            let s = clamp_char_boundary(source, line.byte_start);
            let e = clamp_char_boundary(source, line.byte_end).max(s);
            out.push_str(&source[s..e]);
        }
        out
    }

    /// Returns `(content_width, content_height)` covering all wrapped lines.
    pub fn content_size(&self) -> (i32, i32) {
        let w = self.lines.iter().map(|l| l.width).max().unwrap_or(0);
        let h = (self.lines.len() as i32)
            .max(1)
            .saturating_mul(self.line_h);
        (w, h)
    }

    /// Returns the index of the visual line containing `byte_idx`.
    /// At a soft-wrap boundary shared by line `i` (`byte_end`) and line `i + 1` (`byte_start`),
    /// prefers line `i + 1` so typing continues visually at the start of the wrapped line.
    pub fn line_index_for_byte(&self, byte_idx: usize) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        for (i, line) in self.lines.iter().enumerate() {
            if byte_idx < line.byte_start {
                return i.saturating_sub(1);
            }
            let next_start = self.lines.get(i + 1).map(|n| n.byte_start);
            let is_soft_boundary = next_start == Some(line.byte_end);
            if byte_idx >= line.byte_start
                && (byte_idx < line.byte_end || (byte_idx == line.byte_end && !is_soft_boundary))
            {
                return i;
            }
        }
        self.lines.len().saturating_sub(1)
    }

    /// Returns `(x, y)` relative to the text content origin for rendering the caret and IME window.
    pub fn caret_point(&self, byte_idx: usize) -> (i32, i32) {
        let idx = self.line_index_for_byte(byte_idx);
        let Some(line) = self.lines.get(idx) else {
            return (0, 0);
        };
        (line.x_for_byte(byte_idx), line.y)
    }

    /// Maps local coordinates `(local_x, local_y)` to the nearest valid UTF-8 byte boundary.
    pub fn hit_test(&self, local_x: i32, local_y: i32) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let idx = if local_y < 0 {
            0
        } else {
            ((local_y / self.line_h) as usize).min(self.lines.len().saturating_sub(1))
        };
        self.lines[idx].hit_test_x(local_x)
    }

    /// Computes highlight rectangles `(x, y, w, h)` covering `[start_byte, end_byte)` across lines.
    pub fn selection_rects(&self, start_byte: usize, end_byte: usize) -> Vec<(i32, i32, i32, i32)> {
        let lo = start_byte.min(end_byte);
        let hi = start_byte.max(end_byte);
        if lo == hi {
            return Vec::new();
        }
        let mut rects = Vec::new();
        for (i, line) in self.lines.iter().enumerate() {
            let line_lo = lo.max(line.byte_start);
            let line_hi = hi.min(line.byte_end);
            if line_lo < line_hi {
                let x0 = line.x_for_byte(line_lo);
                let x1 = line.x_for_byte(line_hi);
                if x1 > x0 {
                    rects.push((x0, line.y, x1 - x0, self.line_h));
                }
            } else if i + 1 < self.lines.len()
                && lo <= line.byte_end
                && hi > line.byte_end
                && self.lines[i + 1].byte_start > line.byte_end
                && line.byte_start == line.byte_end
            {
                // Empty line inside a multi-line selection receives a subtle newline indicator slab.
                rects.push((0, line.y, (self.line_h / 3).max(6), self.line_h));
            }
        }
        rects
    }
}

fn choose_wrap_break(chars: &[(usize, char, usize)], start_ci: usize, fit_end: usize) -> usize {
    // Prefer breaking right after whitespace or a CJK/CJK-punctuation boundary so words stay intact.
    for ci in (start_ci + 1..=fit_end).rev() {
        let prev = chars[ci - 1].1;
        let curr = chars[ci].1;
        if is_break_space(prev) && !is_break_space(curr) {
            return ci;
        }
    }
    for ci in (start_ci + 1..=fit_end).rev() {
        let prev = chars[ci - 1].1;
        let curr = chars[ci].1;
        if is_cjk_or_fullwidth(prev) || is_cjk_or_fullwidth(curr) {
            return ci;
        }
    }
    // Single overlong non-CJK token: hard-break at `fit_end` (always > start_ci).
    fit_end.max(start_ci + 1)
}

fn is_break_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\u{3000}')
}

fn is_cjk_or_fullwidth(c: char) -> bool {
    matches!(
        c,
        '\u{2E80}'..='\u{2EFF}'
            | '\u{3000}'..='\u{303F}'
            | '\u{3040}'..='\u{30FF}'
            | '\u{31C0}'..='\u{31EF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FF00}'..='\u{FFEF}'
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Newline,
    Whitespace,
    AsciiWord,
    Cjk,
    Punct,
}

fn char_class(c: char) -> CharClass {
    if c == '\n' {
        CharClass::Newline
    } else if c.is_whitespace() {
        CharClass::Whitespace
    } else if c.is_ascii_alphanumeric() || c == '_' {
        CharClass::AsciiWord
    } else if is_cjk_or_fullwidth(c) && !matches!(c, '\u{3000}'..='\u{303F}' | '\u{FF01}'..='\u{FF0F}' | '\u{FF1A}'..='\u{FF20}' | '\u{FF3B}'..='\u{FF40}' | '\u{FF5B}'..='\u{FF65}') {
        CharClass::Cjk
    } else {
        CharClass::Punct
    }
}

fn normalize_newlines(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_string();
    }
    s.replace("\r\n", "\n").replace('\r', "\n")
}

fn byte_offset_of_char(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

/// Clamps `byte_idx` downward to the nearest valid UTF-8 character boundary within `0..=s.len()`.
pub fn clamp_char_boundary(s: &str, byte_idx: usize) -> usize {
    let mut b = byte_idx.min(s.len());
    while b > 0 && !s.is_char_boundary(b) {
        b -= 1;
    }
    b
}

/// Converts a UTF-16 code unit index (e.g. Win32 `GCS_CURSORPOS`) into a UTF-8 byte index in `s`.
pub fn utf16_index_to_utf8_byte(s: &str, utf16_idx: usize) -> usize {
    let mut u16_pos = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        if u16_pos >= utf16_idx {
            return byte_idx;
        }
        u16_pos += ch.len_utf16();
        if u16_pos > utf16_idx {
            return byte_idx;
        }
    }
    s.len()
}

fn prev_char_boundary(s: &str, byte_idx: usize) -> usize {
    let cur = clamp_char_boundary(s, byte_idx);
    if cur == 0 {
        return 0;
    }
    s[..cur]
        .char_indices()
        .next_back()
        .map(|(i, _)| i)
        .unwrap_or(0)
}

fn next_char_boundary(s: &str, byte_idx: usize) -> usize {
    let cur = clamp_char_boundary(s, byte_idx);
    if cur >= s.len() {
        return s.len();
    }
    s[cur..]
        .chars()
        .next()
        .map(|c| cur + c.len_utf8())
        .unwrap_or(s.len())
}

fn prev_word_boundary(s: &str, byte_idx: usize) -> usize {
    let mut pos = clamp_char_boundary(s, byte_idx);
    if pos == 0 {
        return 0;
    }
    // Skip horizontal whitespace leftwards first.
    while pos > 0 {
        let p = prev_char_boundary(s, pos);
        let Some(c) = s[p..].chars().next() else {
            break;
        };
        if char_class(c) == CharClass::Whitespace {
            pos = p;
        } else {
            break;
        }
    }
    if pos == 0 {
        return 0;
    }
    let p = prev_char_boundary(s, pos);
    let Some(first) = s[p..].chars().next() else {
        return 0;
    };
    let cls = char_class(first);
    pos = p;
    if cls == CharClass::Newline {
        return pos;
    }
    while pos > 0 {
        let p2 = prev_char_boundary(s, pos);
        let Some(c) = s[p2..].chars().next() else {
            break;
        };
        if char_class(c) == cls {
            pos = p2;
        } else {
            break;
        }
    }
    pos
}

fn next_word_boundary(s: &str, byte_idx: usize) -> usize {
    let mut pos = clamp_char_boundary(s, byte_idx);
    if pos >= s.len() {
        return s.len();
    }
    let Some(first) = s[pos..].chars().next() else {
        return s.len();
    };
    let cls = char_class(first);
    pos = next_char_boundary(s, pos);
    if cls == CharClass::Newline {
        return pos;
    }
    if cls != CharClass::Whitespace {
        while pos < s.len() {
            let Some(c) = s[pos..].chars().next() else {
                break;
            };
            if char_class(c) == cls {
                pos = next_char_boundary(s, pos);
            } else {
                break;
            }
        }
    }
    // Advance past trailing horizontal whitespace (matches Win32 `EDIT` Ctrl+Right).
    while pos < s.len() {
        let Some(c) = s[pos..].chars().next() else {
            break;
        };
        if char_class(c) == CharClass::Whitespace {
            pos = next_char_boundary(s, pos);
        } else {
            break;
        }
    }
    pos
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mono_measure(line: &str) -> Vec<i32> {
        let mut x = 0i32;
        line.chars()
            .map(|c| {
                x += if c.is_ascii() { 10 } else { 20 };
                x
            })
            .collect()
    }

    #[test]
    fn mixed_cjk_latin_emoji_insert_backspace_delete_and_move_boundaries() {
        let mut d = TextDraft::new("A中😀B");
        assert_eq!(d.caret(), d.text().len());

        d.move_left(false, false); // before B
        d.move_left(false, false); // before 😀
        assert_eq!(&d.text()[..d.caret()], "A中");

        d.insert_text("🚀");
        assert_eq!(d.text(), "A中🚀😀B");
        assert_eq!(&d.text()[..d.caret()], "A中🚀");

        d.backspace();
        assert_eq!(d.text(), "A中😀B");

        d.delete_forward();
        assert_eq!(d.text(), "A中B");

        d.move_right(false, false);
        assert_eq!(d.caret(), d.text().len());
        d.move_right(false, false); // clamped at end
        assert_eq!(d.caret(), d.text().len());
        d.move_left(false, false);
        d.move_left(false, false);
        d.move_left(false, false);
        assert_eq!(d.caret(), 0);
        d.backspace(); // no-op at 0
        assert_eq!(d.text(), "A中B");
    }

    #[test]
    fn shift_selection_replace_and_select_all() {
        let mut d = TextDraft::new("Hello 世界!");
        d.move_left(true, false); // '!'
        d.move_left(true, false); // '界'
        d.move_left(true, false); // '世'
        assert_eq!(d.selected_text(), Some("世界!"));

        d.insert_text("Rete");
        assert_eq!(d.text(), "Hello Rete");
        assert!(!d.has_selection());

        d.select_all();
        assert_eq!(d.selected_text(), Some("Hello Rete"));
        assert!(d.delete_selection());
        assert_eq!(d.text(), "");
        assert!(!d.delete_selection());
    }

    #[test]
    fn word_navigation_and_double_click_word_selection() {
        let mut d = TextDraft::new("hello_123 中文词, world!");
        d.set_caret(0, false);
        d.move_right(false, true);
        assert_eq!(&d.text()[..d.caret()], "hello_123 ");
        d.move_right(false, true);
        assert_eq!(&d.text()[..d.caret()], "hello_123 中文词");
        d.move_left(false, true);
        assert_eq!(&d.text()[..d.caret()], "hello_123 ");

        // Double-click inside "中文词"
        let cjk_pos = d.text().find('文').expect("cjk char");
        d.select_word_at(cjk_pos);
        assert_eq!(d.selected_text(), Some("中文词"));

        // Double-click inside "hello_123"
        d.select_word_at(3);
        assert_eq!(d.selected_text(), Some("hello_123"));

        // Ctrl+Shift+Right selects word forward
        d.set_caret(0, false);
        d.move_right(true, true);
        assert_eq!(d.selected_text(), Some("hello_123 "));
    }

    #[test]
    fn local_undo_redo_clears_redo_on_new_edit_and_respects_cap() {
        let mut d = TextDraft::new("");
        d.insert_text("a");
        d.insert_text("b");
        d.insert_text("c");
        assert_eq!(d.text(), "abc");

        assert!(d.undo());
        assert_eq!(d.text(), "ab");
        assert!(d.undo());
        assert_eq!(d.text(), "a");
        assert!(d.redo());
        assert_eq!(d.text(), "ab");

        // New edit clears redo branch.
        d.insert_text("X");
        assert_eq!(d.text(), "abX");
        assert!(!d.redo());

        // Enforce 64-step cap without growing unboundedly.
        for _ in 0..80 {
            d.insert_text("z");
        }
        let mut undos = 0;
        while d.undo() {
            undos += 1;
        }
        assert_eq!(undos, MAX_DRAFT_UNDO_STEPS);
    }

    #[test]
    fn hard_newlines_and_trailing_newline_produce_expected_wrapped_lines() {
        let text = "ab\n\ncd\n";
        let layout = WrappedTextLayout::build(text, 200, 24, mono_measure);
        assert_eq!(layout.lines.len(), 4);
        assert_eq!(&text[layout.lines[0].byte_start..layout.lines[0].byte_end], "ab");
        assert_eq!(&text[layout.lines[1].byte_start..layout.lines[1].byte_end], "");
        assert_eq!(&text[layout.lines[2].byte_start..layout.lines[2].byte_end], "cd");
        assert_eq!(&text[layout.lines[3].byte_start..layout.lines[3].byte_end], "");
        assert_eq!(layout.content_size(), (20, 96));
        assert_eq!(layout.wrapped_text(text), text);
    }

    #[test]
    fn unbounded_wrap_keeps_over_800px_single_line_and_only_breaks_on_newline() {
        let single = "A".repeat(100); // 100 * 10px = 1000px (> 800px)
        let two_lines = format!("{single}\n第二行");
        let single_layout = WrappedTextLayout::build(&single, i32::MAX / 4, 24, mono_measure);
        assert_eq!(single_layout.lines.len(), 1);
        assert_eq!(single_layout.content_size(), (1000, 24));
        assert_eq!(single_layout.wrapped_text(&single), single);

        let two_layout = WrappedTextLayout::build(&two_lines, i32::MAX / 4, 24, mono_measure);
        assert_eq!(two_layout.lines.len(), 2);
        assert_eq!(two_layout.content_size().0, 1000);
        assert_eq!(two_layout.wrapped_text(&two_lines), two_lines);
    }

    #[test]
    fn soft_wrap_prefers_word_and_cjk_boundaries_without_infinite_loop() {
        let latin = "one two three";
        // "one two " = 80px fits in 90px; "three" wraps cleanly to line 1.
        let layout = WrappedTextLayout::build(latin, 90, 20, mono_measure);
        assert_eq!(layout.lines.len(), 2);
        assert_eq!(
            &latin[layout.lines[0].byte_start..layout.lines[0].byte_end],
            "one two "
        );
        assert_eq!(
            &latin[layout.lines[1].byte_start..layout.lines[1].byte_end],
            "three"
        );
        assert_eq!(layout.wrapped_text(latin), "one two \nthree");

        // CJK chars (20px each) wrap cleanly at char boundary when max_wrap_w = 50px.
        let cjk = "你好世界啊";
        let cjk_layout = WrappedTextLayout::build(cjk, 50, 24, mono_measure);
        assert_eq!(cjk_layout.lines.len(), 3);
        assert_eq!(cjk_layout.wrapped_text(cjk), "你好\n世界\n啊");

        // Tiny max_wrap_w smaller than a single char still advances 1 char per line.
        let tiny = WrappedTextLayout::build("中文", 4, 20, mono_measure);
        assert_eq!(tiny.lines.len(), 2);
    }

    #[test]
    fn caret_point_and_hit_test_roundtrip_across_wrapped_lines() {
        let text = "Hello 中文\nWorld 😀!";
        let layout = WrappedTextLayout::build(text, 200, 24, mono_measure);
        for (byte_idx, _) in text.char_indices() {
            let (cx, cy) = layout.caret_point(byte_idx);
            let hit = layout.hit_test(cx, cy + 12);
            assert_eq!(hit, byte_idx, "mismatch at byte_idx={byte_idx} ({cx}, {cy})");
        }
        let (end_x, end_y) = layout.caret_point(text.len());
        assert_eq!(layout.hit_test(end_x + 40, end_y + 12), text.len());
        assert_eq!(layout.hit_test(-10, -5), 0);
    }

    #[test]
    fn selection_rects_span_multiple_lines_and_include_empty_middle_line() {
        let text = "abcd\n\nefgh";
        let layout = WrappedTextLayout::build(text, 200, 20, mono_measure);
        // Select from 'c' (byte 2) through 'g' (byte 9 -> exclusive)
        let rects = layout.selection_rects(2, 9);
        assert_eq!(rects.len(), 3);
        assert_eq!(rects[0], (20, 0, 20, 20)); // "cd"
        assert_eq!(rects[1], (0, 20, 6, 20)); // empty line indicator
        assert_eq!(rects[2], (0, 40, 30, 20)); // "efg"
        assert!(layout.selection_rects(4, 4).is_empty());
    }

    #[test]
    fn up_down_arrows_preserve_preferred_column_across_short_middle_line() {
        let text = "abcdef\nx\nabcdef";
        let layout = WrappedTextLayout::build(text, 200, 20, mono_measure);
        let mut d = TextDraft::new(text);
        d.set_caret(5, false); // before 'f' (x = 50)
        d.move_down(&layout, false, false);
        assert_eq!(d.caret(), 8); // end of "x" (clamped)
        assert_eq!(d.preferred_x(), Some(50));
        d.move_down(&layout, false, false);
        assert_eq!(d.caret(), 14); // before 'f' on line 2 (x = 50 restored!)
        d.move_up(&layout, false, false);
        d.move_up(&layout, false, false);
        assert_eq!(d.caret(), 5);
    }

    #[test]
    fn home_end_move_within_visual_line_and_ctrl_jumps_document() {
        let text = "你好世界啊\n第二行";
        let layout = WrappedTextLayout::build(text, 60, 20, mono_measure);
        // Lines: "你好世" (0..9), "界啊" (9..15), "第二行" (16..25)
        let mut d = TextDraft::new(text);
        d.set_caret(12, false); // between '界' and '啊'
        d.move_home(&layout, false, false);
        assert_eq!(d.caret(), 9);
        d.move_end(&layout, false, false);
        assert_eq!(d.caret(), 15);
        d.move_home(&layout, true, true);
        assert_eq!(d.caret(), 0);
        assert_eq!(d.selected_text(), Some("你好世界啊"));
        d.move_end(&layout, false, true);
        assert_eq!(d.caret(), text.len());
    }

    #[test]
    fn ime_preedit_preview_cursor_and_commit_replacing_selection() {
        let mut d = TextDraft::new("开头OLD结尾");
        let old_start = d.text().find("OLD").expect("OLD");
        d.set_caret(old_start, false);
        d.set_caret(old_start + 3, true);
        assert_eq!(d.selected_text(), Some("OLD"));

        d.set_ime_preedit(Some(ImePreedit::new("zhong'wen".to_string(), 5)));
        let (disp, range, vcaret) = d.display_text_with_preedit();
        assert_eq!(disp, "开头zhong'wen结尾");
        assert_eq!(range, Some((old_start, old_start + 9)));
        assert_eq!(vcaret, old_start + 5);
        // Underlying text remains untouched until commit.
        assert_eq!(d.text(), "开头OLD结尾");

        d.commit_ime_result("中文");
        assert_eq!(d.text(), "开头中文结尾");
        assert!(d.ime_preedit().is_none());
        assert!(!d.has_selection());
        assert_eq!(&d.text()[..d.caret()], "开头中文");

        // Undo reverts the entire IME replacement in one step.
        assert!(d.undo());
        assert_eq!(d.text(), "开头OLD结尾");
    }

    #[test]
    fn utf16_cursor_pos_maps_accurately_with_surrogate_pairs_and_cjk() {
        let s = "a中😀b";
        assert_eq!(utf16_index_to_utf8_byte(s, 0), 0); // before 'a'
        assert_eq!(utf16_index_to_utf8_byte(s, 1), 1); // before '中'
        assert_eq!(utf16_index_to_utf8_byte(s, 2), 4); // before '😀'
        assert_eq!(utf16_index_to_utf8_byte(s, 3), 4); // mid surrogate -> clamped start of '😀'
        assert_eq!(utf16_index_to_utf8_byte(s, 4), 8); // before 'b'
        assert_eq!(utf16_index_to_utf8_byte(s, 5), 9); // end
        assert_eq!(utf16_index_to_utf8_byte(s, 99), 9); // clamped to end
    }

    #[test]
    fn backspace_on_selection_and_newline_insertion_behave_cleanly() {
        let mut d = TextDraft::new("line1 line2");
        d.set_caret(5, false);
        d.set_caret(6, true);
        d.insert_newline();
        assert_eq!(d.text(), "line1\nline2");

        d.move_left(false, false);
        d.backspace_word();
        assert_eq!(d.text(), "\nline2");
        d.delete_word_forward();
        assert_eq!(d.text(), "line2");
        d.delete_word_forward();
        assert_eq!(d.text(), "");
    }
}

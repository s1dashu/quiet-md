//! WYSIWYG inline rich-text editor for MindMap nodes, Knowledge Card bodies, table cells,
//! callouts, boundaries, summaries, and notes.
//!
//! Internally stores clean display text (`text: String`) paired with per-char `EditStyle`
//! flags (independent `bold`, `italic`, `underline`, `strikethrough`, `code`, `highlight`,
//! `color`, and `cloze`), rendering live via Quiet.md's native `RichTextElement` so users
//! never see raw `==g:...==`, `[r:...]`, `{{...}}`, or `**...**` syntax while editing.

use fdl_core::editor::core::{next_word, prev_word};
use crate::rich_text::text::{LayoutCache, RichTextElement, TextSpec};
use crate::model::{Align, BlockId, ColorName, Marks, RichText};
use crate::theme::Theme;
use fdl_core::mindmap::{HighlightColor, InlineColor, OUTLINE_CLOZE_BG, parse_inline_rich};
use gpui::*;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{cell::Cell, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    rich_field,
    [
        Backspace,
        DeleteToHome,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Submit,
        CmdSubmit,
        ShiftSubmit,
        Cancel,
        Up,
        Down,
        Undo,
        Redo,
        Tab,
        ShiftTab
    ]
);

pub fn bind_keys(cx: &mut App) {
    let c = Some("TextField && RichTextField");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("cmd-backspace", DeleteToHome, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("alt-left", WordLeft, c),
        KeyBinding::new("alt-right", WordRight, c),
        KeyBinding::new("alt-shift-left", SelectWordLeft, c),
        KeyBinding::new("alt-shift-right", SelectWordRight, c),
        KeyBinding::new("cmd-left", Home, c),
        KeyBinding::new("cmd-right", End, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("cmd-a", SelectAll, c),
        KeyBinding::new("cmd-c", Copy, c),
        KeyBinding::new("cmd-x", Cut, c),
        KeyBinding::new("cmd-v", Paste, c),
        KeyBinding::new("enter", Submit, c),
        KeyBinding::new("cmd-enter", CmdSubmit, c),
        KeyBinding::new("shift-enter", ShiftSubmit, c),
        KeyBinding::new("escape", Cancel, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("ctrl-p", Up, c),
        KeyBinding::new("ctrl-n", Down, c),
        KeyBinding::new("tab", Tab, c),
        KeyBinding::new("shift-tab", ShiftTab, c),
        KeyBinding::new("cmd-z", Undo, c),
        KeyBinding::new("cmd-shift-z", Redo, c),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RichFieldEvent {
    Changed,
    Submit,
    Cancel,
    Tab,
    ShiftTab,
    Up,
    Down,
    BackspaceAtStart,
    SelectionFinished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RichToggle {
    Bold,
    Italic,
    Underline,
    Strikethrough,
    Code,
    ClearFormatting,
}

/// Independent per-character style flags (zero lossy overlap between `highlight` and `cloze`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub code: bool,
    pub highlight: Option<HighlightColor>,
    pub color: Option<InlineColor>,
    pub cloze: bool,
}

impl EditStyle {
    fn without_cloze(mut self) -> Self {
        self.cloze = false;
        self
    }

    fn has_outer_marks(self) -> bool {
        self.bold
            || self.italic
            || self.underline
            || self.strikethrough
            || self.code
            || self.highlight.is_some()
            || self.color.is_some()
    }

    fn has_any(self) -> bool {
        self.has_outer_marks() || self.cloze
    }

    fn to_marks(self) -> Marks {
        let text_color = self.color.map(|c| {
            ColorName(
                match c {
                    InlineColor::Red => "red",
                    InlineColor::Blue => "blue",
                    InlineColor::Green => "green",
                    InlineColor::Amber => "orange",
                    InlineColor::Purple => "purple",
                }
                .to_string(),
            )
        });
        let bg_color = if let Some(hc) = self.highlight {
            Some(ColorName(hc.outline_bg_name().to_string()))
        } else if self.cloze {
            Some(ColorName(OUTLINE_CLOZE_BG.to_string()))
        } else {
            None
        };
        Marks {
            bold: self.bold,
            italic: self.italic,
            underline: self.underline || self.cloze,
            strike: self.strikethrough,
            code: self.code,
            link: None,
            text_color,
            bg_color,
            ..Default::default()
        }
    }
}

fn color_prefix(c: InlineColor) -> &'static str {
    match c {
        InlineColor::Red => "r:",
        InlineColor::Blue => "b:",
        InlineColor::Green => "g:",
        InlineColor::Amber => "o:",
        InlineColor::Purple => "p:",
    }
}

/// Parse MindMap inline markup (`**`, `*`, `__`, `~~`, `` ` ``, `==g:...==`, `[r:...]`, `{{...}}`)
/// into clean display text and parallel per-char `EditStyle`s.
pub fn parse_markup_to_styled(raw: &str) -> (String, Vec<EditStyle>) {
    let mut text = String::with_capacity(raw.len());
    let mut styles: Vec<EditStyle> = Vec::with_capacity(raw.chars().count());
    let mut in_code_fence = false;

    for (li, line) in raw.split('\n').enumerate() {
        if li > 0 {
            text.push('\n');
            styles.push(EditStyle::default());
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_code_fence = !in_code_fence;
            for ch in line.chars() {
                text.push(ch);
                styles.push(EditStyle::default());
            }
            continue;
        }
        if in_code_fence {
            // Inside fenced code blocks: keep syntax literal, only parse `{{...}}` clozes.
            let mut i = 0usize;
            while i < line.len() {
                let rest = &line[i..];
                if rest.starts_with("{{")
                    && let Some(end) = rest[2..].find("}}")
                    && end > 0
                {
                    let inner = &rest[2..2 + end];
                    let st = EditStyle { cloze: true, ..Default::default() };
                    for ch in inner.chars() {
                        text.push(ch);
                        styles.push(st);
                    }
                    i += 2 + end + 2;
                    continue;
                }
                let ch = rest.chars().next().unwrap();
                text.push(ch);
                styles.push(EditStyle::default());
                i += ch.len_utf8();
            }
            continue;
        }

        let parsed = parse_inline_rich(line);
        if parsed.plain.is_empty() {
            continue;
        }
        if parsed.spans.is_empty() {
            for ch in parsed.plain.chars() {
                text.push(ch);
                styles.push(EditStyle::default());
            }
        } else {
            let mut pos = 0usize;
            for sp in &parsed.spans {
                if sp.start > pos {
                    for ch in parsed.plain[pos..sp.start].chars() {
                        text.push(ch);
                        styles.push(EditStyle::default());
                    }
                }
                let st = EditStyle {
                    bold: sp.style.bold,
                    italic: sp.style.italic,
                    underline: sp.style.underline,
                    strikethrough: sp.style.strikethrough,
                    code: sp.style.code,
                    highlight: sp.style.highlight,
                    color: sp.style.color,
                    cloze: sp.style.cloze_index.is_some(),
                };
                for ch in parsed.plain[sp.start..sp.end].chars() {
                    text.push(ch);
                    styles.push(st);
                }
                pos = sp.end;
            }
            if pos < parsed.plain.len() {
                for ch in parsed.plain[pos..].chars() {
                    text.push(ch);
                    styles.push(EditStyle::default());
                }
            }
        }
    }

    (text, styles)
}

/// Serialize clean display text + per-char `EditStyle`s back to lossless MindMap inline markup.
pub fn serialize_styled_to_markup(text: &str, styles: &[EditStyle]) -> String {
    let mut out = String::with_capacity(text.len() + 32);
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len().min(styles.len());
    let mut in_code_fence = false;
    let mut line_start = 0usize;

    while line_start <= n {
        let mut line_end = line_start;
        while line_end < n && chars[line_end] != '\n' {
            line_end += 1;
        }
        if line_start > 0 {
            out.push('\n');
        }
        let line_str: String = chars[line_start..line_end].iter().collect();
        if line_str.trim_start().starts_with("```") {
            in_code_fence = !in_code_fence;
            out.push_str(&line_str);
        } else if in_code_fence {
            // Emit raw text with only `{{...}}` around cloze spans.
            let mut i = line_start;
            while i < line_end {
                let is_cl = styles[i].cloze;
                let mut j = i + 1;
                while j < line_end && styles[j].cloze == is_cl {
                    j += 1;
                }
                let seg: String = chars[i..j].iter().collect();
                if is_cl {
                    out.push_str("{{");
                    out.push_str(&seg);
                    out.push_str("}}");
                } else {
                    out.push_str(&seg);
                }
                i = j;
            }
        } else {
            // Group contiguous chars sharing the same outer style (`without_cloze`), so
            // `[r:==g:制订能够满足{{服务级别协议}}的容量计划==]` and `` `{{foo}}` `` stay compact & lossless!
            let mut i = line_start;
            while i < line_end {
                let outer = styles[i].without_cloze();
                let mut j = i + 1;
                while j < line_end && styles[j].without_cloze() == outer {
                    j += 1;
                }
                // Build inner string with `{{...}}` around cloze runs inside this outer group.
                let mut inner = String::new();
                let mut k = i;
                while k < j {
                    let is_cl = styles[k].cloze;
                    let mut m = k + 1;
                    while m < j && styles[m].cloze == is_cl {
                        m += 1;
                    }
                    let sub: String = chars[k..m].iter().collect();
                    if is_cl && !sub.trim().is_empty() {
                        inner.push_str("{{");
                        inner.push_str(&sub);
                        inner.push_str("}}");
                    } else {
                        inner.push_str(&sub);
                    }
                    k = m;
                }
                if !outer.has_outer_marks() || inner.trim().is_empty() {
                    out.push_str(&inner);
                } else {
                    // Keep leading/trailing whitespace outside formatting markers.
                    let lead_len = inner.len() - inner.trim_start().len();
                    let trimmed_start = &inner[lead_len..];
                    let core = trimmed_start.trim_end();
                    let trail = &trimmed_start[core.len()..];
                    out.push_str(&inner[..lead_len]);
                    let mut wrapped = core.to_string();
                    if outer.code {
                        wrapped = format!("`{wrapped}`");
                    } else {
                        // Place MindMap-specific markers (`==hl:...==`, `[color:...]`) INSIDE
                        // CommonMark wrappers (`**`, `*`, `~~`, `__`) so `markdown_to_blocks`
                        // never splits `[r:` away from `]` when bold/italic/strike are combined.
                        if let Some(hc) = outer.highlight {
                            let hp = hc.inline_prefix();
                            wrapped = format!("=={hp}{wrapped}==");
                        }
                        if let Some(col) = outer.color {
                            let cp = color_prefix(col);
                            wrapped = format!("[{cp}{wrapped}]");
                        }
                        if outer.underline { wrapped = format!("__{wrapped}__"); }
                        if outer.strikethrough { wrapped = format!("~~{wrapped}~~"); }
                        if outer.italic { wrapped = format!("*{wrapped}*"); }
                        if outer.bold { wrapped = format!("**{wrapped}**"); }
                    }
                    out.push_str(&wrapped);
                    out.push_str(trail);
                }
                i = j;
            }
        }
        if line_end == n {
            break;
        }
        line_start = line_end + 1;
    }

    out
}

/// Apply `style` to every non-newline character of an inline MindMap markup string.
pub fn apply_edit_style_all(markup: &str, style: EditStyle) -> String {
    let (plain, _) = parse_markup_to_styled(markup);
    let styles: Vec<EditStyle> = plain
        .chars()
        .map(|ch| if ch == '\n' { EditStyle::default() } else { style })
        .collect();
    serialize_styled_to_markup(&plain, &styles)
}

static NEXT_ID: AtomicU64 = AtomicU64::new(u64::MAX - 2_000_000);

#[derive(Clone, Debug, PartialEq)]
struct Snapshot {
    text: String,
    styles: Vec<EditStyle>,
    sel: Range<usize>,
    reversed: bool,
}

const UNDO_DEPTH: usize = 100;

#[derive(Default)]
struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    typing_at: Option<usize>,
}

impl History {
    fn remember(&mut self, now: Snapshot, at: usize, insert: bool) {
        if insert && self.typing_at == Some(at) { return; }
        self.undo.push(now);
        if self.undo.len() > UNDO_DEPTH { self.undo.remove(0); }
        self.redo.clear();
    }

    fn step(&mut self, back: bool, now: Snapshot) -> Option<Snapshot> {
        let to = if back { self.undo.pop() } else { self.redo.pop() }?;
        if back { self.redo.push(now) } else { self.undo.push(now) }
        self.typing_at = None;
        Some(to)
    }
}

pub struct RichTextField {
    focus: FocusHandle,
    /// Clean visible plain text (zero raw `==g:` / `[r:` / `{{` markup).
    pub text: String,
    /// Parallel per-char `EditStyle` (`styles.len() == text.chars().count()`).
    styles: Vec<EditStyle>,
    /// Optional style override for the next typed character at caret.
    pending_style: Option<EditStyle>,
    sel: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    placeholder: SharedString,
    cache: LayoutCache,
    id: BlockId,
    pub size: f32,
    pub line_height: f32,
    pub placeholder_color: Hsla,
    pub color: Hsla,
    pub align: Align,
    pub wrap: bool,
    pub multiline: bool,
    pub font: Option<&'static str>,
    pub tab_events: bool,
    pub nav_events: bool,
    pub shift_newline: bool,
    pub auto_format_markup: bool,
    pub painter_active: bool,
    selecting: bool,
    pointer_hidden: bool,
    scroll: Rc<Cell<Pixels>>,
    history: History,
}

impl EventEmitter<RichFieldEvent> for RichTextField {}

impl Focusable for RichTextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RichTextField {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            text: String::new(),
            styles: Vec::new(),
            pending_style: None,
            sel: 0..0,
            reversed: false,
            marked: None,
            placeholder: placeholder.into(),
            cache: Default::default(),
            id: BlockId(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
            size: 13.,
            line_height: 20.,
            placeholder_color: Theme::text_placeholder(),
            color: Theme::text(),
            align: Align::Left,
            wrap: true,
            multiline: false,
            font: Some(crate::theme::DOC_UI_FONT),
            tab_events: false,
            nav_events: false,
            shift_newline: false,
            auto_format_markup: true,
            painter_active: false,
            selecting: false,
            pointer_hidden: false,
            scroll: Rc::new(Cell::new(px(0.))),
            history: History::default(),
        }
    }

    /// Load MindMap inline markup into WYSIWYG styled state (all format tokens hidden).
    pub fn set_markup(&mut self, raw: &str, cx: &mut Context<Self>) {
        let (plain, styles) = parse_markup_to_styled(raw);
        self.text = plain;
        self.styles = styles;
        self.pending_style = None;
        self.sel = self.text.len()..self.text.len();
        self.reversed = false;
        self.marked = None;
        self.history = History::default();
        cx.notify();
    }

    /// Serialize current WYSIWYG styled state back to MindMap inline markup.
    pub fn to_markup(&self) -> String {
        serialize_styled_to_markup(&self.text, &self.styles)
    }

    /// Whether any character currently has inline formatting or cloze marks.
    pub fn has_any_formatting(&self) -> bool {
        self.styles.iter().any(|s| s.has_any())
    }

    pub fn selection(&self) -> Range<usize> {
        self.sel.clone()
    }

    pub fn select_all_text(&mut self, cx: &mut Context<Self>) {
        self.sel = 0..self.text.len();
        self.reversed = false;
        self.pending_style = None;
        cx.notify();
    }

    pub fn select_range(&mut self, r: Range<usize>, cx: &mut Context<Self>) {
        let a = self.clamp_boundary(r.start);
        let b = self.clamp_boundary(r.end);
        self.sel = a.min(b)..a.max(b);
        self.reversed = false;
        self.pending_style = None;
        cx.notify();
    }

    fn clamp_boundary(&self, mut byte_idx: usize) -> usize {
        byte_idx = byte_idx.min(self.text.len());
        while byte_idx > 0 && !self.text.is_char_boundary(byte_idx) {
            byte_idx -= 1;
        }
        byte_idx
    }

    fn byte_to_char_idx(&self, byte_idx: usize) -> usize {
        let b = self.clamp_boundary(byte_idx);
        self.text[..b].chars().count()
    }

    fn char_range_of(&self, r: &Range<usize>) -> Range<usize> {
        self.byte_to_char_idx(r.start)..self.byte_to_char_idx(r.end)
    }

    fn style_for_insert_at(&self, byte_pos: usize) -> EditStyle {
        if let Some(p) = self.pending_style {
            return p;
        }
        let ci = self.byte_to_char_idx(byte_pos);
        if ci == 0 || ci > self.styles.len() {
            return EditStyle::default();
        }
        let prev_ch = self.text[..self.clamp_boundary(byte_pos)].chars().next_back();
        if prev_ch == Some('\n') {
            return EditStyle::default();
        }
        self.styles[ci - 1]
    }

    /// Toggle a rich formatting or cloze attribute on the current selection (or clear all).
    pub fn toggle_style(&mut self, kind: RichToggle, cx: &mut Context<Self>) -> bool {
        let r = self.sel.clone();
        if r.is_empty() {
            if kind == RichToggle::ClearFormatting {
                if !self.has_any_formatting() { return false; }
                self.remember(0, false);
                for st in &mut self.styles {
                    *st = EditStyle::default();
                }
                self.pending_style = None;
                cx.emit(RichFieldEvent::Changed);
                cx.notify();
                return true;
            }
            return false;
        }
        let cr = self.char_range_of(&r);
        if cr.is_empty() || cr.end > self.styles.len() {
            return false;
        }
        self.remember(r.start, false);
        let slice = &mut self.styles[cr];
        match kind {
            RichToggle::Bold => {
                let target = !slice.iter().all(|s| s.bold);
                for s in slice { s.bold = target; }
            }
            RichToggle::Italic => {
                let target = !slice.iter().all(|s| s.italic);
                for s in slice { s.italic = target; }
            }
            RichToggle::Underline => {
                let target = !slice.iter().all(|s| s.underline);
                for s in slice { s.underline = target; }
            }
            RichToggle::Strikethrough => {
                let target = !slice.iter().all(|s| s.strikethrough);
                for s in slice { s.strikethrough = target; }
            }
            RichToggle::Code => {
                let target = !slice.iter().all(|s| s.code);
                for s in slice { s.code = target; }
            }
            RichToggle::ClearFormatting => {
                for s in slice { *s = EditStyle::default(); }
            }
        }
        self.pending_style = None;
        cx.emit(RichFieldEvent::Changed);
        cx.notify();
        true
    }

    /// Whether an active IME composition (marked text) is in progress.
    pub fn has_marked_text(&self) -> bool {
        self.marked.is_some()
    }

    /// Current IME composition (marked text) byte range, if any.
    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// Remove an arbitrary byte range (e.g. a `/query` slash token) without re-emitting `Changed`.
    pub fn remove_byte_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let start = self.clamp_boundary(range.start);
        let end = self.clamp_boundary(range.end);
        if start >= end {
            return;
        }
        let c_start = self.byte_to_char_idx(start);
        let c_end = self.byte_to_char_idx(end).min(self.styles.len());
        self.text.drain(start..end);
        if c_start < c_end {
            self.styles.drain(c_start..c_end);
        }
        self.sel = start..start;
        self.reversed = false;
        self.marked = None;
        self.pending_style = None;
        cx.notify();
    }

    /// Remove a leading byte prefix (e.g. `"1. "` after auto-triggering numbering) without re-emitting `Changed`.
    pub fn strip_leading_bytes(&mut self, byte_len: usize, cx: &mut Context<Self>) {
        let cut = self.clamp_boundary(byte_len);
        if cut == 0 {
            return;
        }
        let char_cut = self.byte_to_char_idx(cut);
        self.text.drain(0..cut);
        let style_end = char_cut.min(self.styles.len());
        self.styles.drain(0..style_end);
        let ns = self.sel.start.saturating_sub(cut).min(self.text.len());
        let ne = self.sel.end.saturating_sub(cut).min(self.text.len());
        self.sel = ns..ne;
        self.marked = None;
        self.pending_style = None;
        // Drop pre-trigger undo states so Cmd+Z inside the live field cannot duplicate the stripped raw prefix.
        self.history = History::default();
        cx.notify();
    }

    /// Sample the inline `EditStyle` of the first selected character (or caret style if collapsed).
    pub fn sample_style(&self) -> EditStyle {
        if !self.sel.is_empty() {
            let start = self.byte_to_char_idx(self.clamp_boundary(self.sel.start));
            let end = self.byte_to_char_idx(self.clamp_boundary(self.sel.end));
            if start < end && start < self.styles.len() {
                return self.styles[start];
            }
        }
        if let Some(st) = self.pending_style {
            return st;
        }
        let ci = self.byte_to_char_idx(self.cursor());
        if ci > 0 && ci - 1 < self.styles.len() {
            self.styles[ci - 1]
        } else if ci < self.styles.len() {
            self.styles[ci]
        } else {
            EditStyle::default()
        }
    }

    /// Active formatting across the entire current selection (true/Some only when uniform over selection).
    pub fn selection_style_summary(&self) -> EditStyle {
        if self.sel.is_empty() {
            return EditStyle::default();
        }
        let cr = self.char_range_of(&self.sel);
        if cr.is_empty() || cr.end > self.styles.len() {
            return EditStyle::default();
        }
        let slice = &self.styles[cr];
        let first = slice[0];
        EditStyle {
            bold: slice.iter().all(|s| s.bold),
            italic: slice.iter().all(|s| s.italic),
            underline: slice.iter().all(|s| s.underline),
            strikethrough: slice.iter().all(|s| s.strikethrough),
            code: slice.iter().all(|s| s.code),
            cloze: slice.iter().all(|s| s.cloze),
            color: first.color.filter(|c| slice.iter().all(|s| s.color == Some(*c))),
            highlight: first.highlight.filter(|h| slice.iter().all(|s| s.highlight == Some(*h))),
        }
    }

    /// Set or clear text color and/or background highlight on the current selection.
    /// `None` leaves that channel untouched; `Some(None)` clears it; `Some(Some(v))` sets it.
    pub fn set_selection_colors(
        &mut self,
        color: Option<Option<InlineColor>>,
        highlight: Option<Option<HighlightColor>>,
        cx: &mut Context<Self>,
    ) -> bool {
        let r = self.sel.clone();
        if r.is_empty() {
            return false;
        }
        let cr = self.char_range_of(&r);
        if cr.is_empty() || cr.end > self.styles.len() {
            return false;
        }
        let slice = &self.styles[cr.clone()];
        let changed = color.is_some_and(|c| slice.iter().any(|s| s.color != c))
            || highlight.is_some_and(|h| slice.iter().any(|s| s.highlight != h));
        if !changed {
            return false;
        }
        self.remember(r.start, false);
        for s in &mut self.styles[cr] {
            if let Some(c) = color {
                s.color = c;
            }
            if let Some(h) = highlight {
                s.highlight = h;
            }
        }
        self.pending_style = None;
        cx.emit(RichFieldEvent::Changed);
        cx.notify();
        true
    }

    /// Paint `style` onto every non-newline character in the current selection (or `pending_style` if collapsed).
    pub fn apply_edit_style(&mut self, style: EditStyle, cx: &mut Context<Self>) -> bool {
        if self.sel.is_empty() {
            self.pending_style = Some(style);
            cx.notify();
            return false;
        }
        let start = self.clamp_boundary(self.sel.start);
        let end = self.clamp_boundary(self.sel.end);
        let cs = self.byte_to_char_idx(start);
        let ce = self.byte_to_char_idx(end);
        if cs >= ce || ce > self.styles.len() {
            return false;
        }
        self.remember(start, false);
        let chars: Vec<char> = self.text.chars().collect();
        for i in cs..ce {
            if chars.get(i).copied() != Some('\n') {
                self.styles[i] = style;
            }
        }
        self.pending_style = None;
        cx.emit(RichFieldEvent::Changed);
        cx.notify();
        true
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            styles: self.styles.clone(),
            sel: self.sel.clone(),
            reversed: self.reversed,
        }
    }

    fn remember(&mut self, at: usize, insert: bool) {
        let now = self.snapshot();
        self.history.remember(now, at, insert);
    }

    fn step_history(&mut self, back: bool, cx: &mut Context<Self>) -> bool {
        let now = self.snapshot();
        let Some(to) = self.history.step(back, now) else { return false };
        (self.text, self.styles, self.sel, self.reversed) = (to.text, to.styles, to.sel, to.reversed);
        self.marked = None;
        self.pending_style = None;
        cx.emit(RichFieldEvent::Changed);
        cx.notify();
        true
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.sel.start } else { self.sel.end }
    }

    fn move_to(&mut self, o: usize, cx: &mut Context<Self>) {
        let o = self.clamp_boundary(o);
        self.history.typing_at = None;
        self.sel = o..o;
        self.reversed = false;
        self.pending_style = None;
        cx.notify();
    }

    fn select_to(&mut self, o: usize, cx: &mut Context<Self>) {
        let o = self.clamp_boundary(o);
        self.history.typing_at = None;
        if self.reversed {
            self.sel.start = o;
        } else {
            self.sel.end = o;
        }
        if self.sel.end < self.sel.start {
            self.reversed = !self.reversed;
            self.sel = self.sel.end..self.sel.start;
        }
        self.pending_style = None;
        cx.notify();
    }

    fn prev(&self, o: usize) -> usize {
        self.text.grapheme_indices(true).rev().find_map(|(i, _)| (i < o).then_some(i)).unwrap_or(0)
    }

    fn next(&self, o: usize) -> usize {
        self.text.grapheme_indices(true).find_map(|(i, _)| (i > o).then_some(i)).unwrap_or(self.text.len())
    }

    fn splice(&mut self, range: Range<usize>, s: &str, style: EditStyle) {
        let start = self.clamp_boundary(range.start);
        let end = self.clamp_boundary(range.end);
        let cr = self.byte_to_char_idx(start)..self.byte_to_char_idx(end);
        self.text.replace_range(start..end, s);
        let new_styles: Vec<EditStyle> = s
            .chars()
            .map(|ch| if ch == '\n' { EditStyle::default() } else { style })
            .collect();
        self.styles.splice(cr, new_styles);
    }

    /// If the user just typed a closing delimiter (`}}`, `==`, `**`, `~~`) on the current line,
    /// immediately convert the delimited span into live WYSIWYG styling and strip the raw tokens.
    fn try_auto_format_before_caret(&mut self) -> bool {
        if !self.auto_format_markup || !self.sel.is_empty() {
            return false;
        }
        let caret = self.sel.end;
        let line_start = self.text[..caret].rfind('\n').map_or(0, |i| i + 1);
        let before = &self.text[line_start..caret];

        // 1. `{{...}}` -> Cloze
        if let Some(stem) = before.strip_suffix("}}")
            && let Some(rel_open) = stem.rfind("{{")
            && rel_open + 2 < stem.len()
        {
            let open_byte = line_start + rel_open;
            let inner_start = open_byte + 2;
            let inner_end = caret - 2;
            let cr_inner = self.byte_to_char_idx(inner_start)..self.byte_to_char_idx(inner_end);
            for st in &mut self.styles[cr_inner] {
                st.cloze = true;
            }
            // Remove closing `}}` first, then opening `{{`
            self.splice((caret - 2)..caret, "", EditStyle::default());
            self.splice(open_byte..(open_byte + 2), "", EditStyle::default());
            let new_caret = caret - 4;
            self.sel = new_caret..new_caret;
            self.pending_style = Some(EditStyle::default());
            return true;
        }
        // 2. `==[g:|b:|r:|y:]...==` -> Highlight
        if let Some(stem) = before.strip_suffix("==")
            && let Some(rel_open) = stem.rfind("==")
            && rel_open + 2 < stem.len()
        {
            let open_byte = line_start + rel_open;
            let after_open = &stem[rel_open + 2..];
            let (hc, plen) = HighlightColor::parse_prefix(after_open).unwrap_or((HighlightColor::Yellow, 0));
            if plen < after_open.len() {
                let inner_start = open_byte + 2 + plen;
                let inner_end = caret - 2;
                let cr_inner = self.byte_to_char_idx(inner_start)..self.byte_to_char_idx(inner_end);
                for st in &mut self.styles[cr_inner] {
                    st.highlight = Some(hc);
                }
                self.splice((caret - 2)..caret, "", EditStyle::default());
                self.splice(open_byte..(open_byte + 2 + plen), "", EditStyle::default());
                let new_caret = caret - 4 - plen;
                self.sel = new_caret..new_caret;
                self.pending_style = Some(EditStyle::default());
                return true;
            }
        }
        // 3. `**...**` -> Bold
        if let Some(stem) = before.strip_suffix("**")
            && let Some(rel_open) = stem.rfind("**")
            && rel_open + 2 < stem.len()
        {
            let open_byte = line_start + rel_open;
            let inner_start = open_byte + 2;
            let inner_end = caret - 2;
            let cr_inner = self.byte_to_char_idx(inner_start)..self.byte_to_char_idx(inner_end);
            for st in &mut self.styles[cr_inner] {
                st.bold = true;
            }
            self.splice((caret - 2)..caret, "", EditStyle::default());
            self.splice(open_byte..(open_byte + 2), "", EditStyle::default());
            let new_caret = caret - 4;
            self.sel = new_caret..new_caret;
            self.pending_style = Some(EditStyle::default());
            return true;
        }
        // 4. `~~...~~` -> Strikethrough
        if let Some(stem) = before.strip_suffix("~~")
            && let Some(rel_open) = stem.rfind("~~")
            && rel_open + 2 < stem.len()
        {
            let open_byte = line_start + rel_open;
            let inner_start = open_byte + 2;
            let inner_end = caret - 2;
            let cr_inner = self.byte_to_char_idx(inner_start)..self.byte_to_char_idx(inner_end);
            for st in &mut self.styles[cr_inner] {
                st.strikethrough = true;
            }
            self.splice((caret - 2)..caret, "", EditStyle::default());
            self.splice(open_byte..(open_byte + 2), "", EditStyle::default());
            let new_caret = caret - 4;
            self.sel = new_caret..new_caret;
            self.pending_style = Some(EditStyle::default());
            return true;
        }
        false
    }

    fn replace(&mut self, range: Range<usize>, s: &str, cx: &mut Context<Self>) {
        self.replace_as(range, s, true, cx);
    }

    fn replace_as(&mut self, range: Range<usize>, s: &str, record: bool, cx: &mut Context<Self>) {
        let typed = range.is_empty() && !s.is_empty() && !s.contains(['\n', '\r']);
        if record { self.remember(range.start, typed); }
        let normalized = if self.multiline {
            s.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            s.replace(['\n', '\r'], " ")
        };
        let mut style = self.style_for_insert_at(range.start);
        // Prevent cloze underline from bleeding into trailing spaces/punctuation after a cloze word.
        if style.cloze && normalized.chars().all(|c| c.is_whitespace() || matches!(c, '，' | '。' | '、' | ',' | '.' | ';' | '；')) {
            style.cloze = false;
        }
        self.splice(range.clone(), &normalized, style);
        let o = range.start + normalized.len();
        self.sel = o..o;
        self.reversed = false;
        self.pending_style = None;
        if typed && normalized.ends_with(['}', '=', '*', '~']) {
            self.try_auto_format_before_caret();
        }
        self.history.typing_at = (typed || !record).then_some(self.sel.end);
        cx.emit(RichFieldEvent::Changed);
        cx.notify();
    }

    /// Build a Quiet.md `RichText` from `(self.text, self.styles)` for native `RichTextElement` rendering.
    fn to_richtext(&self) -> RichText {
        let mut rt = RichText::default();
        if self.text.is_empty() {
            return rt;
        }
        let mut iter = self.text.char_indices().enumerate();
        let Some((_, (mut run_byte_start, _))) = iter.next() else { return rt };
        let mut run_style = self.styles.first().copied().unwrap_or_default();
        for (ci, (bi, _)) in iter {
            let st = self.styles.get(ci).copied().unwrap_or_default();
            if st != run_style {
                rt.push(&self.text[run_byte_start..bi], run_style.to_marks());
                run_byte_start = bi;
                run_style = st;
            }
        }
        rt.push(&self.text[run_byte_start..], run_style.to_marks());
        rt
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() && self.cursor() == 0 {
            cx.emit(RichFieldEvent::BackspaceAtStart);
            return;
        }
        if self.text.is_empty() { return; }
        if self.sel.is_empty() {
            let p = self.prev(self.cursor());
            self.select_to(p, cx);
        }
        self.replace(self.sel.clone(), "", cx);
    }

    fn delete_to_home(&mut self, _: &DeleteToHome, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let start = self.text[..self.cursor()].rfind('\n').map_or(0, |i| i + 1);
            self.select_to(start, cx);
        }
        self.replace(self.sel.clone(), "", cx);
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let n = self.next(self.cursor());
            self.select_to(n, cx);
        }
        self.replace(self.sel.clone(), "", cx);
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        let o = if self.sel.is_empty() { self.prev(self.cursor()) } else { self.sel.start };
        self.move_to(o, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        let o = if self.sel.is_empty() { self.next(self.cursor()) } else { self.sel.end };
        self.move_to(o, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        let p = self.prev(self.cursor());
        self.select_to(p, cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        let n = self.next(self.cursor());
        self.select_to(n, cx);
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let o = if self.sel.is_empty() { prev_word(&self.text, self.cursor()) } else { self.sel.start };
        self.move_to(o, cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        let o = if self.sel.is_empty() { next_word(&self.text, self.cursor()) } else { self.sel.end };
        self.move_to(o, cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let p = prev_word(&self.text, self.cursor());
        self.select_to(p, cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        let n = next_word(&self.text, self.cursor());
        self.select_to(n, cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        let start = if self.multiline {
            self.text[..self.cursor()].rfind('\n').map_or(0, |i| i + 1)
        } else {
            0
        };
        self.move_to(start, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        let end = if self.multiline {
            self.text[self.cursor()..].find('\n').map_or(self.text.len(), |o| self.cursor() + o)
        } else {
            self.text.len()
        };
        self.move_to(end, cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_all_text(cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.sel.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.sel.clone()].to_string()));
            self.replace(self.sel.clone(), "", cx);
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(raw) = cx.read_from_clipboard().and_then(|i| i.text()) {
            let t = raw.replace("\r\n", "\n").replace('\r', "\n");
            // If pasted text contains MindMap inline markup, parse it into live WYSIWYG styles!
            let (plain, mut pasted_styles) = parse_markup_to_styled(&t);
            let normalized = if self.multiline {
                plain
            } else {
                let s = plain.replace(['\n', '\r'], " ");
                pasted_styles.resize(s.chars().count(), EditStyle::default());
                s
            };
            let range = self.sel.clone();
            self.remember(range.start, false);
            let start = self.clamp_boundary(range.start);
            let end = self.clamp_boundary(range.end);
            let cr = self.byte_to_char_idx(start)..self.byte_to_char_idx(end);
            self.text.replace_range(start..end, &normalized);
            self.styles.splice(cr, pasted_styles);
            let o = start + normalized.len();
            self.sel = o..o;
            self.reversed = false;
            self.pending_style = None;
            cx.emit(RichFieldEvent::Changed);
            cx.notify();
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            return self.replace(self.sel.clone(), "\n", cx);
        }
        cx.emit(RichFieldEvent::Submit);
    }

    fn cmd_submit(&mut self, _: &CmdSubmit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(RichFieldEvent::Submit);
    }

    fn shift_submit(&mut self, _: &ShiftSubmit, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            return self.replace(self.sel.clone(), "\n", cx);
        }
        if self.shift_newline {
            self.multiline = true;
            self.replace(self.sel.clone(), "\n", cx);
            self.multiline = false;
            return;
        }
        cx.emit(RichFieldEvent::Submit);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(RichFieldEvent::Cancel);
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if !self.step_history(true, cx) && !self.multiline {
            cx.propagate();
        }
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if !self.step_history(false, cx) && !self.multiline {
            cx.propagate();
        }
    }

    fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        match (self.tab_events, self.multiline) {
            (true, _) => cx.emit(RichFieldEvent::Tab),
            (false, false) => cx.propagate(),
            _ => {}
        }
    }

    fn shift_tab(&mut self, _: &ShiftTab, _: &mut Window, cx: &mut Context<Self>) {
        match (self.tab_events, self.multiline) {
            (true, _) => cx.emit(RichFieldEvent::ShiftTab),
            (false, false) => cx.propagate(),
            _ => {}
        }
    }

    fn move_line(&mut self, dir: f32, cx: &mut Context<Self>) {
        let target = {
            let cache = self.cache.borrow();
            let Some(l) = cache.get(&self.id) else { return };
            let at = l.position_for(self.cursor());
            let y = at.y + l.line_height * (0.5 + dir);
            let first = l.position_for(0).y;
            let last = l.position_for(self.text.len()).y;
            if y < first {
                0
            } else if y > last + l.line_height {
                self.text.len()
            } else {
                l.index_for(point(at.x, y)).min(self.text.len())
            }
        };
        self.move_to(target, cx);
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if self.nav_events {
            cx.emit(RichFieldEvent::Up);
            return;
        }
        if self.multiline || self.wrap {
            self.move_line(-1., cx);
        }
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if self.nav_events {
            cx.emit(RichFieldEvent::Down);
            return;
        }
        if self.multiline || self.wrap {
            self.move_line(1., cx);
        }
    }

    fn index_for(&self, p: Point<Pixels>) -> usize {
        self.cache.borrow().get(&self.id).map(|l| l.index_for(p)).unwrap_or(0).min(self.text.len())
    }

    fn on_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let i = self.index_for(ev.position);
        if ev.click_count >= 3 {
            self.select_all_text(cx);
            if !self.sel.is_empty() {
                cx.emit(RichFieldEvent::SelectionFinished);
            }
            return;
        }
        if ev.click_count == 2 {
            let w = self.text.split_word_bound_indices()
                .map(|(s, w)| s..s + w.len())
                .find(|r| r.contains(&i) || (r.end == i && i == self.text.len()));
            match w {
                Some(r) => self.select_range(r, cx),
                None => self.select_all_text(cx),
            }
            if !self.sel.is_empty() {
                cx.emit(RichFieldEvent::SelectionFinished);
            }
            return;
        }
        self.selecting = true;
        if ev.modifiers.shift {
            self.select_to(i, cx);
            if !self.sel.is_empty() {
                cx.emit(RichFieldEvent::SelectionFinished);
            }
        } else {
            self.move_to(i, cx);
        }
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && ev.pressed_button == Some(MouseButton::Left) {
            let i = self.index_for(ev.position);
            self.select_to(i, cx);
        }
    }

    fn on_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let was_selecting = self.selecting;
        self.selecting = false;
        if was_selecting && !self.sel.is_empty() {
            cx.emit(RichFieldEvent::SelectionFinished);
        }
    }

    fn to16(&self, o: usize) -> usize {
        self.text[..self.clamp_boundary(o)].encode_utf16().count()
    }

    fn from16(&self, o16: usize) -> usize {
        let mut n = 0;
        for (i, ch) in self.text.char_indices() {
            if n >= o16 { return i; }
            n += ch.len_utf16();
        }
        self.text.len()
    }

    fn range16(&self, r: &Range<usize>) -> Range<usize> {
        self.to16(r.start)..self.to16(r.end)
    }

    fn range8(&self, r: &Range<usize>) -> Range<usize> {
        self.from16(r.start)..self.from16(r.end)
    }
}

impl EntityInputHandler for RichTextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.range8(&range);
        actual.replace(self.range16(&r));
        Some(self.text[r].to_string())
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range16(&self.sel), reversed: self.reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, s: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.pointer_hidden = true;
        let r = range.map(|r| self.range8(&r)).or(self.marked.clone()).unwrap_or(self.sel.clone());
        let composed = self.marked.take().is_some();
        self.replace_as(r, s, !composed, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        s: &str,
        new_sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer_hidden = true;
        let r = range.map(|r| self.range8(&r)).or(self.marked.clone()).unwrap_or(self.sel.clone());
        if self.marked.is_none() { self.remember(r.start, r.is_empty()); }
        let style = self.style_for_insert_at(r.start);
        self.splice(r.clone(), s, style);
        self.marked = (!s.is_empty()).then(|| r.start..r.start + s.len());
        let sel = new_sel
            .map(|ns| {
                let base16 = self.to16(r.start);
                self.from16(base16 + ns.start)..self.from16(base16 + ns.end)
            })
            .unwrap_or(r.start + s.len()..r.start + s.len());
        self.sel = sel;
        self.reversed = false;
        cx.emit(RichFieldEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let r = self.range8(&range);
        let cache = self.cache.borrow();
        let l = cache.get(&self.id)?;
        let a = l.position_for(r.start);
        let b = l.position_for(r.end);
        Some(Bounds::from_corners(a, point(b.x, b.y + l.line_height)))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.to16(self.index_for(p)))
    }
}

impl Render for RichTextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let mut spec = TextSpec::body();
        spec.doc_font = false;
        spec.size = self.size;
        spec.line_height = self.line_height;
        spec.color = self.color;
        spec.wrap = self.wrap;
        spec.font = self.font;
        let el = RichTextElement {
            id: self.id,
            text: self.to_richtext(),
            spec,
            align: self.align,
            placeholder: Some(crate::l10n::label(self.placeholder.clone()).into()),
            placeholder_color: Some(self.placeholder_color),
            placeholder_dx: 0.,
            selection: (focused && !self.sel.is_empty()).then(|| self.sel.clone()),
            secondary: vec![],
            secondary_ends: vec![],
            caret: Some(self.cursor()),
            caret_row_end: false,
            fit_content: false,
            marked: self.marked.clone(),
            cache: self.cache.clone(),
            show_caret: focused && self.sel.is_empty(),
            caret_color: None,
            block_caret: false,
            line_select: false,
            highlight: None,
            found: vec![],
            kept: vec![],
            spelling: vec![],
            comments: vec![],
            eq_counter: 0,
            button_edit: None,
            scroll: Some(self.scroll.clone()),
            inert: false,
            glide: None,
        };
        let entity = cx.entity();
        let focus = self.focus.clone();
        let pointer_hidden = self.pointer_hidden;
        let cursor = if self.painter_active { CursorStyle::Crosshair } else { CursorStyle::IBeam };
        div()
            .id(("rich-text-field", self.id.0))
            .track_focus(&self.focus)
            .key_context("TextField RichTextField")
            .cursor(cursor)
            .relative()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete_to_home))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::cmd_submit))
            .on_action(cx.listener(Self::shift_submit))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::shift_tab))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_down))
            .on_mouse_move(cx.listener(Self::on_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_up))
            .text_color(self.color)
            .child(el)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                        if pointer_hidden {
                            cx.hide_cursor_until_mouse_moves();
                            let e = entity.clone();
                            window.on_mouse_event(move |_: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble {
                                    e.update(cx, |f, cx| {
                                        f.pointer_hidden = false;
                                        cx.notify();
                                    });
                                }
                            });
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn markup_round_trip_hides_syntax_and_preserves_combined_marks() {
        let samples = [
            "◆ IT运维安全管理建设过程通常包括==g:信息安全管理体系策划==、==g:{{风险评估}}==、==g:安全管理体系实施==、==g:{{持续改进}}==[r:等相关内容。]",
            "- [r:==g:制订能够满足{{服务级别协议}}的容量计划==]，让服务提供商能持续提供在{{SLA}}中约定的服务质量",
            "1. 直接复用 Quiet.md 原生 `{{markdown_to_blocks}}` 解析器",
            "普通 **加粗** *斜体* __下划线__ ~~删除线~~ [b:蓝字] ==黄色==",
            "**[r:关内容。{{新挖空}}]**",
            "```bash\nquiet_md --mindmap {{demo.mindmap}}\n```",
        ];
        for raw in samples {
            let (plain, styles) = parse_markup_to_styled(raw);
            assert!(!plain.contains("==g:"), "display text should hide ==g: : {plain}");
            assert!(!plain.contains("[r:"), "display text should hide [r: : {plain}");
            assert!(!plain.contains("{{"), "display text should hide {{{{ : {plain}");
            assert_eq!(plain.chars().count(), styles.len());
            let back = serialize_styled_to_markup(&plain, &styles);
            assert_eq!(back, raw, "round-trip mismatch for:\n{raw}\ngot:\n{back}");
            // Also verify `parse_card_body` (CommonMark + inline) never leaks `[r:` or `]`!
            let card_lines = fdl_core::mindmap::parse_card_body(&back);
            let joined: String = card_lines.iter().map(|l| l.parsed.plain.as_str()).collect();
            assert!(!joined.contains("[r:") && !joined.contains("==g:"), "card body leaked raw markup: {joined}");
        }
    }

    #[core::prelude::v1::test]
    fn format_painter_applies_full_style_cleanly() {
        let style = EditStyle {
            bold: true,
            italic: false,
            underline: true,
            strikethrough: false,
            code: false,
            highlight: Some(HighlightColor::Green),
            color: Some(InlineColor::Red),
            cloze: false,
        };
        let out = apply_edit_style_all("普通 **旧格式** 文字", style);
        let (plain, styles) = parse_markup_to_styled(&out);
        assert_eq!(plain, "普通 旧格式 文字");
        assert!(styles.iter().all(|s| *s == style), "every char should carry painted style: {styles:?}");
    }
}

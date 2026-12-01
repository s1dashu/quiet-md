//! Mind map tree model and JSON file serialization (`.mindmap`).

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub type NodeId = String;

pub const FORMAT_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutKind {
    /// Balanced mind map: root in the center, primary branches split left and right.
    MindMap,
    /// Rightward logic chart: all branches grow to the right of the root.
    #[default]
    LogicRight,
    /// Leftward logic chart: all branches grow to the left of the root.
    LogicLeft,
    /// Top-down organization chart: root on top, children arranged horizontally below.
    OrgDown,
    /// Fishbone (Ishikawa) diagram: root head on right, horizontal spine, alternating angled ribs.
    Fishbone,
    /// Horizontal timeline: root on left, spine running right, milestones alternating above/below.
    Timeline,
    /// Indented tree / directory layout: vertical list with rightward indentation per level.
    Tree,
    /// Curly brace map: root on left, curly braces fanning out to vertical child columns.
    Brace,
    /// Structured matrix / table tree: primary branches as rows, descendants in horizontal columns.
    Matrix,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeKind {
    #[default]
    Rainbow,
    Monochrome,
    Ocean,
    Forest,
    Sunset,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EdgeStyle {
    #[default]
    Bezier,
    Orthogonal,
    Straight,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NodeShape {
    #[default]
    Rounded,
    Pill,
    Underline,
    /// Two-tone MarginNote-style knowledge card (tinted header band + full multi-line rich body).
    Card,
}

/// Automatic numbering style for non-root mind map nodes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NumberingKind {
    /// `1.`, `2.`, `3.` per sibling level
    Number,
    /// Hierarchical decimal numbering: `1.`, `1.1`, `1.1.1`, `1.1.1.1`
    Decimal,
    /// `a.`, `b.`, `c.` ... `z.`, `aa.` per sibling level
    LowerAlpha,
    /// `A.`, `B.`, `C.` ... `Z.`, `AA.` per sibling level
    Alpha,
    /// Chinese numerals: `一.`, `二.`, `三.` ...
    Chinese,
    #[default]
    #[serde(other)]
    None,
}

/// Per-node numbering override relative to its siblings when automatic numbering is active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NodeNumberingMode {
    /// Continue automatic numbering after the previous numbered sibling.
    #[default]
    Auto,
    /// Suppress automatic numbering on this node (does not advance the sibling counter).
    Off,
    /// Restart sibling numbering from `1` starting at this node.
    Restart,
}

impl NodeNumberingMode {
    pub fn is_auto(&self) -> bool {
        matches!(self, NodeNumberingMode::Auto)
    }
}

impl NumberingKind {
    /// Format a 1-based sibling index path (e.g. `[1, 2, 1]`) into its display label.
    pub fn format(self, path: &[usize]) -> Option<String> {
        let &last = path.last()?;
        if last == 0 { return None; }
        match self {
            NumberingKind::None => None,
            NumberingKind::Number => Some(format!("{last}.")),
            NumberingKind::LowerAlpha => Some(format!("{}.", to_alpha(last).to_ascii_lowercase())),
            NumberingKind::Alpha => Some(format!("{}.", to_alpha(last))),
            NumberingKind::Decimal => {
                if path.len() == 1 {
                    Some(format!("{last}."))
                } else {
                    Some(path.iter().map(|n| n.to_string()).collect::<Vec<_>>().join("."))
                }
            }
            NumberingKind::Chinese => Some(format!("{}.", to_chinese(last))),
        }
    }
}

fn to_chinese(n: usize) -> String {
    const DIGITS: [&str; 10] = ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    if n < 10 { return DIGITS[n].to_string(); }
    if n < 20 {
        let ones = n % 10;
        return if ones == 0 { "十".to_string() } else { format!("十{}", DIGITS[ones]) };
    }
    if n < 100 {
        let tens = n / 10;
        let ones = n % 10;
        return if ones == 0 { format!("{}十", DIGITS[tens]) } else { format!("{}十{}", DIGITS[tens], DIGITS[ones]) };
    }
    if n < 1000 {
        let hundreds = n / 100;
        let rem = n % 100;
        if rem == 0 { return format!("{}百", DIGITS[hundreds]); }
        if rem < 10 { return format!("{}百零{}", DIGITS[hundreds], DIGITS[rem]); }
        let tens = rem / 10;
        let ones = rem % 10;
        let tail = if ones == 0 { format!("{}十", DIGITS[tens]) } else { format!("{}十{}", DIGITS[tens], DIGITS[ones]) };
        return format!("{}百{tail}", DIGITS[hundreds]);
    }
    n.to_string()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FontSize {
    Small,
    #[default]
    Normal,
    Large,
}

impl FontSize {
    pub fn scale(self) -> f32 {
        match self {
            FontSize::Small => 0.86,
            FontSize::Normal => 1.0,
            FontSize::Large => 1.22,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CanvasBg {
    #[default]
    Default,
    /// Warm eye-care cream paper (`#faf6ec` in light, warm dark in dark mode).
    Warm,
    /// Soft neutral slate paper (`#f2f3f5` in light).
    Gray,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GridStyle {
    #[default]
    Dots,
    Grid,
    None,
}

/// Global display mode for embedded node images (`Normal` / `Compact` thumbnail / `Hidden` badge).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImageDisplayMode {
    #[default]
    Normal,
    Compact,
    Hidden,
}

fn to_alpha(mut n: usize) -> String {
    let mut chars = vec![];
    while n > 0 {
        n -= 1;
        chars.push((b'A' + (n % 26) as u8) as char);
        n /= 26;
    }
    chars.reverse();
    chars.into_iter().collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Side {
    Left,
    Right,
}

/// Embedded raster image inside a node (stored as a self-contained `data:image/...;base64,...` URL).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeImage {
    pub data_url: String,
    pub width: u32,
    pub height: u32,
    /// Optional user display scale percentage (`40..=220`, defaults to `100`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_pct: Option<u16>,
}

impl NodeImage {
    /// Scaled display `(width, height)` in scene pixels, fitting inside `180 x 120` scaled by `scale_pct`.
    pub fn display_size(&self) -> (f32, f32) {
        let (w, h) = (self.width.max(1) as f32, self.height.max(1) as f32);
        let base_scale = (180. / w).min(120. / h).min(1.0);
        let user = (self.scale_pct.unwrap_or(100).clamp(40, 220) as f32) / 100.;
        ((w * base_scale * user).max(28.).ceil(), (h * base_scale * user).max(20.).ceil())
    }

    /// Display `(width, height)` respecting the map's global `ImageDisplayMode`.
    pub fn display_size_for(&self, mode: ImageDisplayMode) -> (f32, f32) {
        match mode {
            ImageDisplayMode::Normal => self.display_size(),
            ImageDisplayMode::Compact => {
                let (w, h) = (self.width.max(1) as f32, self.height.max(1) as f32);
                let s = (60. / w).min(42. / h).min(1.0);
                ((w * s).max(24.).ceil(), (h * s).max(18.).ceil())
            }
            ImageDisplayMode::Hidden => (0., 0.),
        }
    }
}

/// Inline text foreground color accents for partial word emphasis (`[r:...]`, `[b:...]`, etc.).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InlineColor {
    Red,
    Blue,
    Green,
    Amber,
    Purple,
}

impl InlineColor {
    pub fn parse_prefix(s: &str) -> Option<(Self, usize)> {
        const PREFIXES: [(&str, InlineColor); 10] = [
            ("r:", InlineColor::Red), ("red:", InlineColor::Red),
            ("b:", InlineColor::Blue), ("blue:", InlineColor::Blue),
            ("g:", InlineColor::Green), ("green:", InlineColor::Green),
            ("o:", InlineColor::Amber), ("amber:", InlineColor::Amber),
            ("p:", InlineColor::Purple), ("purple:", InlineColor::Purple),
        ];
        for (p, col) in PREFIXES {
            if s.starts_with(p) {
                return Some((col, p.len()));
            }
        }
        None
    }

    pub fn hex(self, dark: bool) -> u32 {
        match (self, dark) {
            (InlineColor::Red, false) => 0xdc2626,
            (InlineColor::Red, true) => 0xfb7185,
            (InlineColor::Blue, false) => 0x2563eb,
            (InlineColor::Blue, true) => 0x60a5fa,
            (InlineColor::Green, false) => 0x059669,
            (InlineColor::Green, true) => 0x34d399,
            (InlineColor::Amber, false) => 0xd97706,
            (InlineColor::Amber, true) => 0xfbbf24,
            (InlineColor::Purple, false) => 0x7c3aed,
            (InlineColor::Purple, true) => 0xa78bfa,
        }
    }

    pub fn svg_hex(self) -> &'static str {
        match self {
            InlineColor::Red => "#dc2626",
            InlineColor::Blue => "#2563eb",
            InlineColor::Green => "#059669",
            InlineColor::Amber => "#d97706",
            InlineColor::Purple => "#7c3aed",
        }
    }
}

/// Inline highlighter pen color (`==yellow==`, `==g:green==`, `==b:blue==`, `==r:pink==`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HighlightColor {
    #[default]
    Yellow,
    Green,
    Blue,
    Pink,
}

impl HighlightColor {
    pub fn parse_prefix(s: &str) -> Option<(Self, usize)> {
        const PREFIXES: [(&str, HighlightColor); 7] = [
            ("g:", HighlightColor::Green), ("green:", HighlightColor::Green),
            ("b:", HighlightColor::Blue), ("blue:", HighlightColor::Blue),
            ("r:", HighlightColor::Pink), ("pink:", HighlightColor::Pink),
            ("y:", HighlightColor::Yellow),
        ];
        for (p, col) in PREFIXES {
            if s.starts_with(p) {
                return Some((col, p.len()));
            }
        }
        None
    }

    /// `(rgb_hex, alpha)` for GPUI canvas highlighter strokes in light/dark themes.
    pub fn canvas_bg(self, dark: bool) -> (u32, f32) {
        match (self, dark) {
            (HighlightColor::Yellow, false) => (0xfef08a, 0.88),
            (HighlightColor::Yellow, true) => (0xfacc15, 0.30),
            (HighlightColor::Green, false) => (0x98f5a8, 0.80),
            (HighlightColor::Green, true) => (0x22c55e, 0.30),
            (HighlightColor::Blue, false) => (0xbfdbfe, 0.82),
            (HighlightColor::Blue, true) => (0x3b82f6, 0.30),
            (HighlightColor::Pink, false) => (0xfecdd3, 0.84),
            (HighlightColor::Pink, true) => (0xf43f5e, 0.28),
        }
    }

    pub fn svg_hex(self) -> &'static str {
        match self {
            HighlightColor::Yellow => "#fef08a",
            HighlightColor::Green => "#98f5a8",
            HighlightColor::Blue => "#bfdbfe",
            HighlightColor::Pink => "#fecdd3",
        }
    }

    pub fn outline_bg_name(self) -> &'static str {
        match self {
            HighlightColor::Yellow => "light-yellow",
            HighlightColor::Green => "light-green",
            HighlightColor::Blue => "light-blue",
            HighlightColor::Pink => "light-red",
        }
    }

    pub fn from_outline_bg(name: &str) -> Option<Self> {
        match name {
            "light-green" => Some(HighlightColor::Green),
            "light-blue" => Some(HighlightColor::Blue),
            "light-red" | "light-pink" => Some(HighlightColor::Pink),
            "light-yellow" | "light-orange" | "light-purple" | "light-gray" => Some(HighlightColor::Yellow),
            _ => None,
        }
    }

    pub fn inline_prefix(self) -> &'static str {
        match self {
            HighlightColor::Yellow => "",
            HighlightColor::Green => "g:",
            HighlightColor::Blue => "b:",
            HighlightColor::Pink => "r:",
        }
    }
}

/// Combined inline formatting attributes for a contiguous text segment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub code: bool,
    pub highlight: Option<HighlightColor>,
    pub color: Option<InlineColor>,
    pub cloze_index: Option<usize>,
    pub is_tag: bool,
}

/// A styled segment inside `ParsedInlineText::plain`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineSpan {
    pub start: usize,
    pub end: usize,
    pub style: InlineStyle,
    pub tag: Option<String>,
}

/// Parsed inline rich text, clozes (`{{...}}`), and inline `#tags` from a node's raw `text`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedInlineText {
    pub plain: String,
    pub spans: Vec<InlineSpan>,
    pub clozes: Vec<InlineClozeSpan>,
    pub inline_tags: Vec<String>,
}

fn is_tag_boundary_before(s: &str, idx: usize) -> bool {
    if idx == 0 { return true; }
    s[..idx].chars().next_back().is_some_and(|c| {
        c.is_whitespace() || matches!(c, '，' | '。' | '、' | '；' | '：' | '（' | '(' | ',' | ';' | ':' | '/' | '·')
    })
}

fn is_valid_tag_char(c: char) -> bool {
    !c.is_whitespace() && !matches!(
        c,
        '#' | '{' | '}' | '[' | ']' | '*' | '=' | '~' | ',' | '，' | '.' | '。'
            | ';' | '；' | ':' | '：' | '(' | ')' | '（' | '）' | '!' | '?' | '！' | '？'
            | '"' | '\'' | '`' | '<' | '>' | '\\' | '|'
    )
}

fn find_matching_bracket(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, ch) in s.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                if depth == 0 { return Some(i); }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// Parse inline formatting (`**bold**`, `*italic*`, `__underline__`, `~~strike~~`, `==highlight==`,
/// `[r:red]`, `[b:blue]`, `[g:green]`, `[o:amber]`, `[p:purple]`), inline clozes (`{{...}}`),
/// and inline clickable `#tags` in a single pass with nesting support.
pub fn parse_inline_rich(raw: &str) -> ParsedInlineText {
    let mut out = ParsedInlineText::default();
    let mut cloze_idx = 0usize;
    let mut seen_tags = HashSet::new();

    #[allow(clippy::too_many_arguments)]
    fn push_text(
        out: &mut ParsedInlineText,
        text: &str,
        style: InlineStyle,
        tag: Option<String>,
    ) {
        if text.is_empty() { return; }
        let start = out.plain.len();
        out.plain.push_str(text);
        let end = out.plain.len();
        if let Some(last) = out.spans.last_mut()
            && last.end == start
            && last.style == style
            && last.tag == tag
        {
            last.end = end;
            return;
        }
        out.spans.push(InlineSpan { start, end, style, tag });
    }

    fn walk(
        s: &str,
        style: InlineStyle,
        out: &mut ParsedInlineText,
        cloze_idx: &mut usize,
        seen_tags: &mut HashSet<String>,
    ) {
        let mut i = 0usize;
        while i < s.len() {
            let rest = &s[i..];

            // 1. Inline cloze `{{...}}`
            if rest.starts_with("{{")
                && let Some(rel_end) = rest[2..].find("}}")
                && rel_end > 0
            {
                let inner = &rest[2..2 + rel_end];
                let idx = *cloze_idx;
                *cloze_idx += 1;
                let span_start = out.plain.len();
                let mut child_style = style;
                child_style.cloze_index = Some(idx);
                walk(inner, child_style, out, cloze_idx, seen_tags);
                let span_end = out.plain.len();
                if span_end > span_start {
                    out.clozes.push(InlineClozeSpan { index: idx, start: span_start, end: span_end });
                }
                i += 2 + rel_end + 2;
                continue;
            }

            // 2. Two-char symmetric delimiters: `**`, `__`, `~~`, `==` (with optional `g:`/`b:`/`r:` highlight color)
            if rest.starts_with("==")
                && let Some(rel_end) = rest[2..].find("==")
                && rel_end > 0
            {
                let raw_inner = &rest[2..2 + rel_end];
                let (hcol, inner) = match HighlightColor::parse_prefix(raw_inner) {
                    Some((hc, plen)) if plen < raw_inner.len() => (hc, &raw_inner[plen..]),
                    _ => (HighlightColor::Yellow, raw_inner),
                };
                let mut child_style = style;
                child_style.highlight = Some(hcol);
                walk(inner, child_style, out, cloze_idx, seen_tags);
                i += 2 + rel_end + 2;
                continue;
            }
            let two_delim: Option<(&str, fn(&mut InlineStyle))> = if rest.starts_with("**") {
                Some(("**", |st| st.bold = true))
            } else if rest.starts_with("__") {
                Some(("__", |st| st.underline = true))
            } else if rest.starts_with("~~") {
                Some(("~~", |st| st.strikethrough = true))
            } else {
                None
            };
            if let Some((delim, apply)) = two_delim
                && let Some(rel_end) = rest[2..].find(delim)
                && rel_end > 0
            {
                let inner = &rest[2..2 + rel_end];
                let mut child_style = style;
                apply(&mut child_style);
                walk(inner, child_style, out, cloze_idx, seen_tags);
                i += 2 + rel_end + 2;
                continue;
            }

            // 2b. Inline code `` `...` `` (keeps syntax literal, while still supporting `{{...}}` clozes)
            if rest.starts_with('`')
                && !rest.starts_with("``")
                && let Some(rel_end) = rest[1..].find('`')
                && rel_end > 0
            {
                let inner = &rest[1..1 + rel_end];
                let mut child_style = style;
                child_style.code = true;
                push_code_clozes(out, inner, child_style, cloze_idx);
                i += 1 + rel_end + 1;
                continue;
            }

            // 3. Single `*italic*` (avoid matching `**` or `* ` bullet prefix)
            if rest.starts_with('*')
                && !rest.starts_with("**")
                && rest[1..].chars().next().is_some_and(|c| !c.is_whitespace() && c != '*')
                && let Some(rel_end) = rest[1..].find('*')
                && rel_end > 0
            {
                let inner = &rest[1..1 + rel_end];
                let mut child_style = style;
                child_style.italic = true;
                walk(inner, child_style, out, cloze_idx, seen_tags);
                i += 1 + rel_end + 1;
                continue;
            }

            // 4. Inline colored emphasis `[r:...]`, `[b:...]`, `[g:...]`, `[o:...]`, `[p:...]`
            if rest.starts_with('[')
                && let Some((col, plen)) = InlineColor::parse_prefix(&rest[1..])
                && let Some(rel_end) = find_matching_bracket(&rest[1 + plen..])
                && rel_end > 0
            {
                let inner = &rest[1 + plen..1 + plen + rel_end];
                let mut child_style = style;
                child_style.color = Some(col);
                walk(inner, child_style, out, cloze_idx, seen_tags);
                i += 1 + plen + rel_end + 1;
                continue;
            }

            // 5. Inline clickable `#tag` (boundary-aware, ignores `#node:...`)
            if rest.starts_with('#')
                && !rest.starts_with("#node:")
                && is_tag_boundary_before(s, i)
            {
                let after = &rest[1..];
                let tag_len = after
                    .char_indices()
                    .take_while(|&(_, c)| is_valid_tag_char(c))
                    .last()
                    .map(|(idx, c)| idx + c.len_utf8())
                    .unwrap_or(0);
                let tag_str = &after[..tag_len];
                let char_count = tag_str.chars().count();
                if (1..=24).contains(&char_count) {
                    let mut tag_style = style;
                    tag_style.is_tag = true;
                    let name = tag_str.to_string();
                    if seen_tags.insert(name.clone()) {
                        out.inline_tags.push(name.clone());
                    }
                    push_text(out, &rest[..1 + tag_len], tag_style, Some(name));
                    i += 1 + tag_len;
                    continue;
                }
            }

            // Plain character fallback
            let ch = rest.chars().next().unwrap();
            let clen = ch.len_utf8();
            push_text(out, &rest[..clen], style, None);
            i += clen;
        }
    }

    fn push_code_clozes(out: &mut ParsedInlineText, s: &str, base_style: InlineStyle, cloze_idx: &mut usize) {
        if !s.contains("{{") {
            push_text(out, s, base_style, None);
            return;
        }
        let mut i = 0usize;
        while i < s.len() {
            let rest = &s[i..];
            if rest.starts_with("{{")
                && let Some(end) = rest[2..].find("}}")
                && end > 0
            {
                let inner = &rest[2..2 + end];
                let idx = *cloze_idx;
                *cloze_idx += 1;
                let start_off = out.plain.len();
                let mut st = base_style;
                st.cloze_index = Some(idx);
                push_text(out, inner, st, None);
                let end_off = out.plain.len();
                if end_off > start_off {
                    out.clozes.push(InlineClozeSpan { index: idx, start: start_off, end: end_off });
                }
                i += 2 + end + 2;
                continue;
            }
            let ch = rest.chars().next().unwrap();
            let clen = ch.len_utf8();
            push_text(out, &rest[..clen], base_style, None);
            i += clen;
        }
    }

    walk(raw, InlineStyle::default(), &mut out, &mut cloze_idx, &mut seen_tags);
    out
}

/// Parse a literal code line/span keeping all Markdown punctuation verbatim while still honoring `{{...}}` clozes.
fn parse_code_line_with_clozes(seg: &str) -> ParsedInlineText {
    let mut p = ParsedInlineText::default();
    if seg.is_empty() { return p; }
    let base = InlineStyle { code: true, ..Default::default() };
    if !seg.contains("{{") {
        p.plain.push_str(seg);
        p.spans.push(InlineSpan { start: 0, end: seg.len(), style: base, tag: None });
        return p;
    }
    let mut i = 0usize;
    let mut next_c = 0usize;
    while i < seg.len() {
        let rest = &seg[i..];
        if rest.starts_with("{{")
            && let Some(end) = rest[2..].find("}}")
            && end > 0
        {
            let inner = &rest[2..2 + end];
            let start = p.plain.len();
            p.plain.push_str(inner);
            let finish = p.plain.len();
            let idx = next_c;
            next_c += 1;
            let mut st = base;
            st.cloze_index = Some(idx);
            p.spans.push(InlineSpan { start, end: finish, style: st, tag: None });
            p.clozes.push(InlineClozeSpan { index: idx, start, end: finish });
            i += 2 + end + 2;
            continue;
        }
        let next_open = rest[1..].find("{{").map(|o| o + 1).unwrap_or(rest.len());
        let chunk = &rest[..next_open];
        let start = p.plain.len();
        p.plain.push_str(chunk);
        let finish = p.plain.len();
        if let Some(last) = p.spans.last_mut() && last.end == start && last.style == base && last.tag.is_none() {
            last.end = finish;
        } else {
            p.spans.push(InlineSpan { start, end: finish, style: base, tag: None });
        }
        i += next_open;
    }
    p
}

/// Block / marker style rendered for each line of a [`NodeShape::Card`] body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardBulletKind {
    #[default]
    None,
    /// Leading `- `, `* `, `• `, `● ` rendered as a crisp round bullet with hanging indent.
    Dot,
    /// Leading `◆ ` / `◇ ` rendered as a crisp diamond marker.
    Diamond,
    /// Markdown ordered list item (`1.`, `2.`, …).
    Ordered(u32),
    /// Markdown task checkbox (`- [ ]` / `- [x]`).
    Todo(bool),
    /// Markdown blockquote (`> ...`) with a left accent rule.
    Quote,
    /// Markdown heading (`# `..`###### `).
    Heading(u8),
    /// Fenced code block line (monospaced tinted surface).
    Code,
    /// Horizontal divider (`---`).
    Divider,
}

/// Pre-parsed line of a MarginNote-style card node's body (`node.note`), cached inside `NodeBox`
/// so panning and zooming never re-parses Markdown or rich markup per frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardBodyLine {
    pub bullet: CardBulletKind,
    /// Nesting depth (`0..=4`) for nested Markdown lists and blockquotes.
    pub indent_level: u8,
    /// Optional color tint inherited from the line's leading inline color (e.g., `- [r:...]`).
    pub bullet_color: Option<InlineColor>,
    pub parsed: ParsedInlineText,
}

/// Merge Quiet.md `RichText` marks (produced by `fdl_core::paste::markdown_to_blocks`) with
/// MarginNote inline markers (`==g:...==`, `[r:...]`, `__...__`, `{{...}}`, `#tag`) inside each span.
fn richtext_to_parsed_inline(rt: &crate::model::RichText) -> ParsedInlineText {
    let mut out = ParsedInlineText::default();
    let mut seen_tags = HashSet::new();
    for (range, m) in rt.spans() {
        let seg = &rt.text[range];
        if seg.is_empty() { continue; }
        let base_color = m.text_color.as_ref().and_then(|c| {
            let b = c.0.strip_prefix("light-").or_else(|| c.0.strip_prefix("medium-")).or_else(|| c.0.strip_prefix("deep-")).unwrap_or(&c.0);
            match b {
                "red" => Some(InlineColor::Red),
                "blue" => Some(InlineColor::Blue),
                "green" => Some(InlineColor::Green),
                "orange" | "yellow" | "amber" => Some(InlineColor::Amber),
                "purple" | "violet" => Some(InlineColor::Purple),
                _ => None,
            }
        });
        let base_hl = m.bg_color.as_ref().and_then(|c| HighlightColor::from_outline_bg(&c.0));
        let sub = if m.code {
            parse_code_line_with_clozes(seg)
        } else {
            parse_inline_rich(seg)
        };
        let off = out.plain.len();
        out.plain.push_str(&sub.plain);
        for t in sub.inline_tags {
            if seen_tags.insert(t.clone()) { out.inline_tags.push(t); }
        }
        for sp in sub.spans {
            let mut st = sp.style;
            st.bold |= m.bold;
            st.italic |= m.italic;
            st.underline |= m.underline || m.link.is_some();
            st.strikethrough |= m.strike;
            st.code |= m.code;
            if st.highlight.is_none() { st.highlight = base_hl; }
            if st.color.is_none() {
                st.color = base_color.or_else(|| m.link.as_ref().map(|_| InlineColor::Blue));
            }
            let start = off + sp.start;
            let end = off + sp.end;
            if let Some(last) = out.spans.last_mut()
                && last.end == start && last.style == st && last.tag == sp.tag
            {
                last.end = end;
            } else {
                out.spans.push(InlineSpan { start, end, style: st, tag: sp.tag });
            }
        }
        for c in sub.clozes {
            out.clozes.push(InlineClozeSpan { index: out.clozes.len(), start: off + c.start, end: off + c.end });
        }
    }
    out
}

/// Strip an optional leading `◆ ` / `◇ ` / `• ` / `● ` marker from a `RichText` paragraph.
fn strip_leading_symbol(rt: &crate::model::RichText) -> Option<(CardBulletKind, crate::model::RichText)> {
    let trimmed = rt.text.trim_start();
    let lead_ws = rt.text.len() - trimmed.len();
    let (kind, sym_len) = if let Some(rest) = trimmed.strip_prefix("◆ ").or_else(|| trimmed.strip_prefix("◇ ")) {
        (CardBulletKind::Diamond, trimmed.len() - rest.len())
    } else if let Some(rest) = trimmed.strip_prefix('◆').or_else(|| trimmed.strip_prefix('◇')) {
        let ws = rest.len() - rest.trim_start().len();
        (CardBulletKind::Diamond, trimmed.len() - rest.len() + ws)
    } else if let Some(rest) = trimmed.strip_prefix("• ").or_else(|| trimmed.strip_prefix("● ")) {
        (CardBulletKind::Dot, trimmed.len() - rest.len())
    } else {
        let rest = trimmed.strip_prefix('•').or_else(|| trimmed.strip_prefix('●'))?;
        let ws = rest.len() - rest.trim_start().len();
        (CardBulletKind::Dot, trimmed.len() - rest.len() + ws)
    };
    let mut copy = rt.clone();
    copy.replace(0..(lead_ws + sym_len), &crate::model::RichText::default());
    Some((kind, copy))
}

/// Parse a Card node's `note` directly through Quiet.md's native Markdown parser (`paste::markdown_to_blocks`)
/// combined with MarginNote inline rich text (`==g:...==`, `[r:...]`, `◆ `), producing cached layout lines.
pub fn parse_card_body(raw: &str) -> Vec<CardBodyLine> {
    if raw.trim().is_empty() { return vec![]; }
    let blocks = crate::paste::markdown_to_blocks(raw, crate::paste::Off { file: true, alt: true, ..Default::default() });
    let mut out = Vec::new();

    fn push_blocks(blocks: &[crate::model::Block], indent: u8, in_quote: bool, out: &mut Vec<CardBodyLine>) {
        let mut ord_seq = 0u32;
        for b in blocks {
            match &b.kind {
                crate::model::BlockKind::Ordered { seq } => {
                    ord_seq = seq.unwrap_or(ord_seq + 1);
                }
                _ => { ord_seq = 0; }
            }
            match &b.kind {
                crate::model::BlockKind::Divider => {
                    out.push(CardBodyLine {
                        bullet: CardBulletKind::Divider,
                        indent_level: indent.min(4),
                        bullet_color: None,
                        parsed: ParsedInlineText::default(),
                    });
                }
                crate::model::BlockKind::Code { .. } => {
                    for line in b.text.text.split('\n') {
                        out.push(CardBodyLine {
                            bullet: CardBulletKind::Code,
                            indent_level: indent.min(4),
                            bullet_color: None,
                            parsed: parse_code_line_with_clozes(line),
                        });
                    }
                }
                crate::model::BlockKind::Quote => {
                    if !b.text.text.is_empty() {
                        let parsed = richtext_to_parsed_inline(&b.text);
                        out.push(CardBodyLine { bullet: CardBulletKind::Quote, indent_level: indent.min(4), bullet_color: None, parsed });
                    }
                    push_blocks(&b.children, indent, true, out);
                }
                crate::model::BlockKind::Heading { level: lvl, .. } => {
                    let parsed = richtext_to_parsed_inline(&b.text);
                    out.push(CardBodyLine {
                        bullet: CardBulletKind::Heading(*lvl),
                        indent_level: indent.min(4),
                        bullet_color: None,
                        parsed,
                    });
                    if !b.children.is_empty() {
                        push_blocks(&b.children, indent, in_quote, out);
                    }
                }
                crate::model::BlockKind::Bullet => {
                    let parsed = richtext_to_parsed_inline(&b.text);
                    out.push(CardBodyLine {
                        bullet: CardBulletKind::Dot,
                        indent_level: indent.min(4),
                        bullet_color: None,
                        parsed,
                    });
                    if !b.children.is_empty() {
                        push_blocks(&b.children, indent.saturating_add(1), in_quote, out);
                    }
                }
                crate::model::BlockKind::Ordered { .. } => {
                    let parsed = richtext_to_parsed_inline(&b.text);
                    out.push(CardBodyLine {
                        bullet: CardBulletKind::Ordered(ord_seq),
                        indent_level: indent.min(4),
                        bullet_color: None,
                        parsed,
                    });
                    if !b.children.is_empty() {
                        push_blocks(&b.children, indent.saturating_add(1), in_quote, out);
                    }
                }
                crate::model::BlockKind::Todo { done } => {
                    let parsed = richtext_to_parsed_inline(&b.text);
                    out.push(CardBodyLine {
                        bullet: CardBulletKind::Todo(*done),
                        indent_level: indent.min(4),
                        bullet_color: None,
                        parsed,
                    });
                    if !b.children.is_empty() {
                        push_blocks(&b.children, indent.saturating_add(1), in_quote, out);
                    }
                }
                crate::model::BlockKind::Callout { .. } => {
                    if !b.text.text.is_empty() {
                        let parsed = richtext_to_parsed_inline(&b.text);
                        out.push(CardBodyLine { bullet: CardBulletKind::Quote, indent_level: indent.min(4), bullet_color: None, parsed });
                    }
                    push_blocks(&b.children, indent, true, out);
                }
                _ => {
                    if b.text.text.is_empty() && !b.children.is_empty() {
                        push_blocks(&b.children, indent, in_quote, out);
                        continue;
                    }
                    // Preserve explicit single-line breaks inside a paragraph (e.g., MarginNote lines without blank lines)
                    let mut start = 0usize;
                    let full = b.text.text.clone();
                    for part in full.split('\n') {
                        let end = start + part.len();
                        let sub_rt = b.text.slice(start..end);
                        start = end + 1;
                        let (bullet, parsed) = if let Some((sym, stripped)) = strip_leading_symbol(&sub_rt) {
                            (sym, richtext_to_parsed_inline(&stripped))
                        } else if in_quote {
                            (CardBulletKind::Quote, richtext_to_parsed_inline(&sub_rt))
                        } else {
                            (CardBulletKind::None, richtext_to_parsed_inline(&sub_rt))
                        };
                        out.push(CardBodyLine { bullet, indent_level: indent.min(4), bullet_color: None, parsed });
                    }
                    if !b.children.is_empty() {
                        push_blocks(&b.children, indent.saturating_add(1), in_quote, out);
                    }
                }
            }
        }
    }

    push_blocks(&blocks, 0, false, &mut out);
    while out.last().is_some_and(|l| l.bullet == CardBulletKind::None && l.parsed.plain.trim().is_empty()) {
        out.pop();
    }
    // Re-number inline `{{...}}` clozes sequentially across all lines of the card body
    // so multi-line cards never collide on `(node_id, cloze_index)`.
    let mut next_cloze = 0usize;
    for bl in &mut out {
        let mut remapped: Vec<(usize, usize)> = vec![];
        for sp in &mut bl.parsed.spans {
            if let Some(local) = sp.style.cloze_index {
                let global = if let Some(&(_, g)) = remapped.iter().find(|&&(l, _)| l == local) {
                    g
                } else {
                    let g = next_cloze;
                    next_cloze += 1;
                    remapped.push((local, g));
                    g
                };
                sp.style.cloze_index = Some(global);
            }
        }
        for cl in &mut bl.parsed.clozes {
            if let Some(&(_, g)) = remapped.iter().find(|&&(l, _)| l == cl.index) {
                cl.index = g;
            }
        }
    }
    out
}

/// Number of unique `{{...}}` cloze blanks across all lines of a parsed card body.
pub fn card_body_cloze_count(lines: &[CardBodyLine]) -> usize {
    lines
        .iter()
        .flat_map(|bl| bl.parsed.spans.iter())
        .filter_map(|sp| sp.style.cloze_index)
        .max()
        .map_or(0, |m| m + 1)
}

/// Strip all inline formatting markers (`**`, `*`, `__`, `~~`, `==`, `` ` ``, `[r:...]`, `{{...}}`)
/// while preserving readable text and `#tags` for layout sizing, search, and clean previews.
pub fn strip_inline_formatting(raw: &str) -> String {
    if !raw.contains(['*', '_', '~', '=', '[', '{', '`']) {
        return raw.to_string();
    }
    parse_inline_rich(raw).plain
}

/// Extract unique inline `#tags` (without `#`) from `raw`.
pub fn parse_inline_tags(raw: &str) -> Vec<String> {
    if !raw.contains('#') { return vec![]; }
    parse_inline_rich(raw).inline_tags
}

/// A single inline cloze span `{{...}}` mapped onto byte offsets of the stripped display string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineClozeSpan {
    pub index: usize,
    pub start: usize,
    pub end: usize,
}

/// Parse `{{...}}` inline cloze markers from `raw`, returning `(display_text, spans)`.
/// `display_text` has `{{` and `}}` removed; each `InlineClozeSpan` holds exact UTF-8 byte
/// offsets `start..end` inside `display_text`. Unclosed `{{` or empty `{{}}` are left literal.
pub fn parse_inline_clozes(raw: &str) -> (String, Vec<InlineClozeSpan>) {
    let mut out = String::with_capacity(raw.len());
    let mut spans = vec![];
    let mut rest = raw;
    let mut idx = 0usize;
    while let Some(open_pos) = rest.find("{{") {
        let after_open = &rest[open_pos + 2..];
        if let Some(close_pos) = after_open.find("}}") {
            let inner = &after_open[..close_pos];
            if inner.is_empty() {
                out.push_str(&rest[..open_pos + 4]);
                rest = &after_open[close_pos + 2..];
                continue;
            }
            out.push_str(&rest[..open_pos]);
            let start = out.len();
            out.push_str(inner);
            let end = out.len();
            spans.push(InlineClozeSpan { index: idx, start, end });
            idx += 1;
            rest = &after_open[close_pos + 2..];
        } else {
            break;
        }
    }
    out.push_str(rest);
    (out, spans)
}

/// Strip `{{...}}` inline cloze delimiters for clean display, layout sizing, search, and export.
pub fn strip_inline_clozes(raw: &str) -> String {
    if !raw.contains("{{") { return raw.to_string(); }
    parse_inline_clozes(raw).0
}

/// Number of valid `{{...}}` inline clozes in `raw` (including nested inside rich text markers).
pub fn inline_cloze_count(raw: &str) -> usize {
    if !raw.contains("{{") { return 0; }
    parse_inline_rich(raw).clozes.len()
}

/// Optional Cloze study-mode state passed to SVG/PNG and Markdown exporters so exports
/// match what is currently visible on screen (WYSIWYG).
#[derive(Clone, Copy, Debug)]
pub struct ClozeExport<'a> {
    pub revealed: &'a std::collections::HashSet<(NodeId, usize)>,
}

impl ClozeExport<'_> {
    pub fn is_revealed(&self, owner_id: &str, cloze_index: usize) -> bool {
        self.revealed.iter().any(|(id, idx)| *idx == cloze_index && id == owner_id)
    }
}

/// Transform `{{...}}` clozes in `raw` for Markdown export:
/// - `cloze = None`: strips `{{` / `}}` delimiters, keeping full answers.
/// - `cloze = Some(ce)`: replaces unrevealed `{{...}}` spans with `______`, keeping revealed answers.
pub fn render_clozes_for_markdown(
    raw: &str,
    owner_id: &str,
    cloze_base: usize,
    cloze: Option<&ClozeExport<'_>>,
) -> String {
    if !raw.contains("{{") {
        return raw.to_string();
    }
    let Some(ce) = cloze else {
        return strip_inline_clozes(raw);
    };
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;
    let mut local_idx = 0usize;
    while i < raw.len() {
        let rest = &raw[i..];
        if rest.starts_with("{{")
            && let Some(end) = rest[2..].find("}}")
            && end > 0
        {
            let inner = &rest[2..2 + end];
            if ce.is_revealed(owner_id, cloze_base + local_idx) {
                out.push_str(inner);
            } else {
                out.push_str("______");
            }
            local_idx += 1;
            i += 2 + end + 2;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Visual style snapshot used by the style brush (`⌥⌘C` / `⌥⌘V`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopiedStyle {
    pub color: Option<String>,
    pub fill_color: Option<String>,
    pub text_color: Option<String>,
    pub icon: Option<String>,
    pub shape: Option<NodeShape>,
    pub bold: Option<bool>,
    pub italic: bool,
    pub strikethrough: bool,
    pub font_size: Option<FontSize>,
    pub priority: Option<u8>,
}

/// Column alignment for an embedded node table (matches GFM Markdown tables).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TableAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl TableAlign {
    pub fn next(self) -> Self {
        match self {
            TableAlign::Left => TableAlign::Center,
            TableAlign::Center => TableAlign::Right,
            TableAlign::Right => TableAlign::Left,
        }
    }
}

/// Vertical alignment for an embedded node table cell (matches Quiet.md's `TableCell.valign`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TableVAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

impl TableVAlign {
    pub fn next(self) -> Self {
        match self {
            TableVAlign::Top => TableVAlign::Middle,
            TableVAlign::Middle => TableVAlign::Bottom,
            TableVAlign::Bottom => TableVAlign::Top,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TableVAlign::Top => "top",
            TableVAlign::Middle => "middle",
            TableVAlign::Bottom => "bottom",
        }
    }

    pub fn from_opt_str(s: Option<&str>) -> Option<Self> {
        match s? {
            "top" => Some(TableVAlign::Top),
            "middle" => Some(TableVAlign::Middle),
            "bottom" => Some(TableVAlign::Bottom),
            _ => None,
        }
    }
}

fn default_one_u8() -> u8 { 1 }
fn is_one_u8(v: &u8) -> bool { *v == 1 }

/// A single cell slot in a [`NodeTable`]. Mirrors Quiet.md's `TableCell`:
/// slots hidden under a merged cell have `colspan == 0 && rowspan == 0` (`covered`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NodeTableCell {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default = "default_one_u8", skip_serializing_if = "is_one_u8")]
    pub colspan: u8,
    #[serde(default = "default_one_u8", skip_serializing_if = "is_one_u8")]
    pub rowspan: u8,
    /// Optional semantic cell background color (`"light-gray"`, `"light-blue"`, `"light-green"`, `"light-yellow"`, `"light-orange"`, `"light-red"`, `"light-purple"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    /// Optional vertical alignment inside the cell (`Top` / `Middle` / `Bottom`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valign: Option<TableVAlign>,
}

impl<'de> Deserialize<'de> for NodeTableCell {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            /// Legacy `.mindmap` files stored each cell as a plain JSON string.
            Plain(String),
            Rich {
                #[serde(default)]
                text: String,
                #[serde(default = "default_one_u8")]
                colspan: u8,
                #[serde(default = "default_one_u8")]
                rowspan: u8,
                #[serde(default)]
                bg: Option<String>,
                #[serde(default)]
                valign: Option<TableVAlign>,
            },
        }
        match Wire::deserialize(deserializer)? {
            Wire::Plain(text) => Ok(Self::text(text)),
            Wire::Rich { text, colspan, rowspan, bg, valign } => {
                Ok(Self { text, colspan, rowspan, bg, valign })
            }
        }
    }
}

impl Default for NodeTableCell {
    fn default() -> Self { Self::empty() }
}

impl NodeTableCell {
    pub fn empty() -> Self {
        Self { text: String::new(), colspan: 1, rowspan: 1, bg: None, valign: None }
    }

    pub fn text(s: impl Into<String>) -> Self {
        Self { text: s.into(), ..Self::empty() }
    }

    pub fn covered() -> Self {
        Self { text: String::new(), colspan: 0, rowspan: 0, bg: None, valign: None }
    }

    pub fn is_covered(&self) -> bool {
        self.colspan == 0 || self.rowspan == 0
    }

    pub fn is_merged(&self) -> bool {
        !self.is_covered() && (self.colspan > 1 || self.rowspan > 1)
    }
}

/// Embedded table attached to a mind-map node (supports merged cells, header row & column,
/// cell backgrounds, horizontal & vertical alignment, and manual column widths; converts
/// losslessly to/from Quiet.md's `BlockKind::Table` in Outline Mode and degrades cleanly to GFM).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeTable {
    /// Row-major grid (`rows[r][c]`). Covered slots hold [`NodeTableCell::covered()`].
    pub rows: Vec<Vec<NodeTableCell>>,
    /// Whether row 0 is styled as a header row (muted fill + semibold text).
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub header_row: bool,
    /// Whether column 0 is styled as a header column (muted fill + semibold text).
    #[serde(default, skip_serializing_if = "is_false")]
    pub header_col: bool,
    /// Optional per-column horizontal alignments (defaults to `Left`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aligns: Vec<TableAlign>,
    /// Optional manual per-column widths in scene pixels (`0` = auto-fit).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub col_widths: Vec<u16>,
}

impl NodeTable {
    /// Create a `rows × cols` table (minimum 1×1).
    pub fn new(rows: usize, cols: usize) -> Self {
        let r = rows.max(1);
        let c = cols.max(1);
        Self {
            rows: vec![vec![NodeTableCell::empty(); c]; r],
            header_row: true,
            header_col: false,
            aligns: vec![],
            col_widths: vec![],
        }
    }

    pub fn nrows(&self) -> usize { self.rows.len() }

    pub fn ncols(&self) -> usize {
        self.rows.iter().map(Vec::len).max().unwrap_or(0)
    }

    pub fn align_of(&self, col: usize) -> TableAlign {
        self.aligns.get(col).copied().unwrap_or_default()
    }

    pub fn manual_col_width(&self, col: usize) -> Option<f32> {
        self.col_widths.get(col).copied().filter(|&w| w > 0).map(|w| (w as f32).clamp(50., 420.))
    }

    /// The visible origin cell `(or, oc)` whose span covers slot `(r, c)`.
    pub fn origin(&self, r: usize, c: usize) -> (usize, usize) {
        if r >= self.rows.len() || c >= self.rows[r].len() {
            return (r, c);
        }
        if !self.rows[r][c].is_covered() {
            return (r, c);
        }
        for or in (0..=r).rev() {
            for oc in (0..=c).rev() {
                let cell = &self.rows[or][oc];
                if !cell.is_covered()
                    && or + cell.rowspan.max(1) as usize > r
                    && oc + cell.colspan.max(1) as usize > c
                {
                    return (or, oc);
                }
            }
        }
        (r, c)
    }

    pub fn cell_ref(&self, row: usize, col: usize) -> Option<&NodeTableCell> {
        let (or, oc) = self.origin(row, col);
        self.rows.get(or).and_then(|r| r.get(oc))
    }

    pub fn cell(&self, row: usize, col: usize) -> &str {
        self.cell_ref(row, col).map(|c| c.text.as_str()).unwrap_or("")
    }

    /// Make the grid rectangular and ensure every span is valid and non-overlapping
    /// (mirrors `fdl_core::model::Table::repair`).
    pub fn normalize(&mut self) {
        if self.rows.is_empty() {
            self.rows.push(vec![NodeTableCell::empty()]);
        }
        let cols = self.ncols().max(1);
        for r in &mut self.rows {
            r.resize_with(cols, NodeTableCell::empty);
        }
        let nrows = self.rows.len();
        let mut owned = vec![vec![false; cols]; nrows];
        for r in 0..nrows {
            for c in 0..cols {
                if owned[r][c] {
                    if !self.rows[r][c].is_covered() {
                        self.rows[r][c] = NodeTableCell::covered();
                    }
                    continue;
                }
                if self.rows[r][c].is_covered() {
                    self.rows[r][c] = NodeTableCell::empty();
                }
                let mut cs = (self.rows[r][c].colspan.max(1) as usize).min(cols - c);
                while cs > 1 && owned[r][c..c + cs].iter().any(|&o| o) {
                    cs -= 1;
                }
                let mut rs = (self.rows[r][c].rowspan.max(1) as usize).min(nrows - r);
                while rs > 1 && (r..r + rs).any(|rr| owned[rr][c..c + cs].iter().any(|&o| o)) {
                    rs -= 1;
                }
                self.rows[r][c].colspan = cs as u8;
                self.rows[r][c].rowspan = rs as u8;
                for rr in owned.iter_mut().skip(r).take(rs) {
                    for slot in rr.iter_mut().skip(c).take(cs) {
                        *slot = true;
                    }
                }
            }
        }
        if self.aligns.len() > cols { self.aligns.truncate(cols); }
        if self.col_widths.len() > cols { self.col_widths.truncate(cols); }
        if self.col_widths.iter().all(|&w| w == 0) { self.col_widths.clear(); }
    }

    /// Smallest `(r0, c0, r1, c1)` rectangle covering the input range without splitting any merged cell.
    pub fn expand(&self, a: (usize, usize), b: (usize, usize)) -> (usize, usize, usize, usize) {
        let nrows = self.nrows();
        let ncols = self.ncols();
        if nrows == 0 || ncols == 0 { return (0, 0, 0, 0); }
        let mut r0 = a.0.min(b.0).min(nrows - 1);
        let mut c0 = a.1.min(b.1).min(ncols - 1);
        let mut r1 = a.0.max(b.0).min(nrows - 1);
        let mut c1 = a.1.max(b.1).min(ncols - 1);
        loop {
            let (mut nr0, mut nc0, mut nr1, mut nc1) = (r0, c0, r1, c1);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    let (or, oc) = self.origin(r, c);
                    if let Some(cell) = self.rows.get(or).and_then(|row| row.get(oc)) {
                        nr0 = nr0.min(or);
                        nc0 = nc0.min(oc);
                        nr1 = nr1.max((or + cell.rowspan.max(1) as usize - 1).min(nrows - 1));
                        nc1 = nc1.max((oc + cell.colspan.max(1) as usize - 1).min(ncols - 1));
                    }
                }
            }
            if (nr0, nc0, nr1, nc1) == (r0, c0, r1, c1) {
                return (r0, c0, r1, c1);
            }
            (r0, c0, r1, c1) = (nr0, nc0, nr1, nc1);
        }
    }

    pub fn visible_cells_in(&self, r0: usize, c0: usize, r1: usize, c1: usize) -> Vec<(usize, usize)> {
        let mut out = vec![];
        for r in r0..=r1.min(self.nrows().saturating_sub(1)) {
            for c in c0..=c1.min(self.ncols().saturating_sub(1)) {
                if !self.rows[r][c].is_covered() {
                    out.push((r, c));
                }
            }
        }
        out
    }

    pub fn can_merge(&self, a: (usize, usize), b: (usize, usize)) -> bool {
        let (r0, c0, r1, c1) = self.expand(a, b);
        self.visible_cells_in(r0, c0, r1, c1).len() >= 2
    }

    pub fn merge(&mut self, a: (usize, usize), b: (usize, usize)) -> bool {
        self.normalize();
        let (r0, c0, r1, c1) = self.expand(a, b);
        let cells = self.visible_cells_in(r0, c0, r1, c1);
        if cells.len() < 2 { return false; }
        let mut texts = vec![];
        let mut kept_bg = None;
        let mut kept_valign = None;
        for &(r, c) in &cells {
            let cell = std::mem::replace(&mut self.rows[r][c], NodeTableCell::covered());
            if !cell.text.trim().is_empty() {
                texts.push(cell.text);
            }
            if (r, c) == (r0, c0) {
                kept_bg = cell.bg;
                kept_valign = cell.valign;
            }
        }
        self.rows[r0][c0] = NodeTableCell {
            text: texts.join("\n"),
            colspan: (c1 - c0 + 1) as u8,
            rowspan: (r1 - r0 + 1) as u8,
            bg: kept_bg,
            valign: kept_valign,
        };
        self.normalize();
        true
    }

    pub fn unmerge(&mut self, row: usize, col: usize) -> bool {
        self.normalize();
        let (or, oc) = self.origin(row, col);
        let Some(cell) = self.rows.get_mut(or).and_then(|r| r.get_mut(oc)) else { return false };
        if !cell.is_merged() { return false; }
        let rs = cell.rowspan as usize;
        let cs = cell.colspan as usize;
        cell.rowspan = 1;
        cell.colspan = 1;
        for r in self.rows.iter_mut().skip(or).take(rs) {
            for slot in r.iter_mut().skip(oc).take(cs) {
                if slot.is_covered() {
                    *slot = NodeTableCell::empty();
                }
            }
        }
        self.normalize();
        true
    }

    pub fn set_cell(&mut self, row: usize, col: usize, text: String) -> bool {
        self.normalize();
        let (or, oc) = self.origin(row, col);
        let Some(cell) = self.rows.get_mut(or).and_then(|r| r.get_mut(oc)) else { return false };
        if cell.text == text { return false; }
        cell.text = text;
        true
    }

    /// Next visible (non-covered) cell in row-major reading order after `(row, col)`.
    pub fn next_cell(&self, row: usize, col: usize) -> Option<(usize, usize)> {
        let nrows = self.nrows();
        let ncols = self.ncols();
        if nrows == 0 || ncols == 0 { return None; }
        let (or, oc) = self.origin(row, col);
        let start = or * ncols + oc + 1;
        for idx in start..(nrows * ncols) {
            let (r, c) = (idx / ncols, idx % ncols);
            if !self.rows[r][c].is_covered() {
                return Some((r, c));
            }
        }
        None
    }

    /// Previous visible (non-covered) cell in row-major reading order before `(row, col)`.
    pub fn prev_cell(&self, row: usize, col: usize) -> Option<(usize, usize)> {
        let nrows = self.nrows();
        let ncols = self.ncols();
        if nrows == 0 || ncols == 0 { return None; }
        let (or, oc) = self.origin(row, col);
        let start = or * ncols + oc;
        for idx in (0..start).rev() {
            let (r, c) = (idx / ncols, idx % ncols);
            if !self.rows[r][c].is_covered() {
                return Some((r, c));
            }
        }
        None
    }

    /// Visible cell directly below `(row, col)`, jumping past any vertical `rowspan`.
    pub fn cell_below(&self, row: usize, col: usize) -> Option<(usize, usize)> {
        let nrows = self.nrows();
        let ncols = self.ncols();
        if nrows == 0 || ncols == 0 { return None; }
        let (or, oc) = self.origin(row, col);
        let rs = self.rows.get(or).and_then(|r| r.get(oc)).map(|c| c.rowspan.max(1) as usize).unwrap_or(1);
        let next_r = or + rs;
        if next_r < nrows {
            Some(self.origin(next_r, oc.min(ncols - 1)))
        } else {
            None
        }
    }

    /// Clear text in all visible cells covered by the expanded rectangle `a..=b`.
    pub fn clear_cells(&mut self, a: (usize, usize), b: (usize, usize)) -> bool {
        self.normalize();
        let (r0, c0, r1, c1) = self.expand(a, b);
        let mut changed = false;
        for (r, c) in self.visible_cells_in(r0, c0, r1, c1) {
            if !self.rows[r][c].text.is_empty() {
                self.rows[r][c].text.clear();
                changed = true;
            }
        }
        changed
    }

    fn take_cells(&mut self) -> Vec<(usize, usize, usize, usize, NodeTableCell)> {
        let mut out = vec![];
        for (r, row) in std::mem::take(&mut self.rows).into_iter().enumerate() {
            for (c, cell) in row.into_iter().enumerate() {
                if !cell.is_covered() {
                    out.push((r, c, cell.rowspan.max(1) as usize, cell.colspan.max(1) as usize, cell));
                }
            }
        }
        out
    }

    fn put_cells(&mut self, nrows: usize, ncols: usize, cells: Vec<(usize, usize, usize, usize, NodeTableCell)>) {
        let nrows = nrows.max(1);
        let ncols = ncols.max(1);
        let mut grid: Vec<Vec<Option<NodeTableCell>>> = vec![vec![None; ncols]; nrows];
        for (r, c, rs, cs, mut cell) in cells {
            if rs == 0 || cs == 0 || r >= nrows || c >= ncols { continue; }
            cell.rowspan = rs.min(nrows - r) as u8;
            cell.colspan = cs.min(ncols - c) as u8;
            grid[r][c] = Some(cell);
            for rr in r..(r + rs).min(nrows) {
                for cc in c..(c + cs).min(ncols) {
                    if (rr, cc) != (r, c) {
                        grid[rr][cc] = Some(NodeTableCell::covered());
                    }
                }
            }
        }
        self.rows = grid
            .into_iter()
            .map(|row| row.into_iter().map(|c| c.unwrap_or_else(NodeTableCell::empty)).collect())
            .collect();
        self.normalize();
    }

    /// Insert an empty row before `at`; vertically merged cells crossing `at` grow cleanly.
    pub fn insert_row(&mut self, at: usize) {
        self.normalize();
        let ncols = self.ncols().max(1);
        let nrows = self.rows.len();
        let at = at.min(nrows);
        let cells = self.take_cells().into_iter().map(|(r, c, rs, cs, cell)| {
            let top = r + usize::from(r >= at);
            let end = r + rs + usize::from(r + rs > at);
            (top, c, end - top, cs, cell)
        }).collect();
        self.put_cells(nrows + 1, ncols, cells);
    }

    /// Remove row `idx`; vertically merged cells shrink or shift down to the next row cleanly.
    pub fn remove_row(&mut self, idx: usize) -> bool {
        self.normalize();
        let nrows = self.rows.len();
        let ncols = self.ncols().max(1);
        if nrows <= 1 || idx >= nrows { return false; }
        let f = |x: usize| if x <= idx { x } else { x - 1 };
        let cells = self.take_cells().into_iter().map(|(r, c, rs, cs, cell)| {
            let (top, end) = (f(r), f(r + rs));
            (top, c, end.saturating_sub(top), cs, cell)
        }).collect();
        self.put_cells(nrows - 1, ncols, cells);
        true
    }

    /// Insert an empty column before `at`; horizontally merged cells crossing `at` grow cleanly.
    pub fn insert_col(&mut self, at: usize) {
        self.normalize();
        let nrows = self.rows.len().max(1);
        let ncols = self.ncols().max(1);
        let at = at.min(ncols);
        let cells = self.take_cells().into_iter().map(|(r, c, rs, cs, cell)| {
            let left = c + usize::from(c >= at);
            let end = c + cs + usize::from(c + cs > at);
            (r, left, rs, end - left, cell)
        }).collect();
        if !self.aligns.is_empty() {
            self.aligns.resize(ncols, TableAlign::Left);
            self.aligns.insert(at, TableAlign::Left);
        }
        if !self.col_widths.is_empty() {
            self.col_widths.resize(ncols, 0);
            self.col_widths.insert(at, 0);
        }
        self.put_cells(nrows, ncols + 1, cells);
    }

    /// Remove column `idx`; horizontally merged cells shrink or shift right cleanly.
    pub fn remove_col(&mut self, idx: usize) -> bool {
        self.normalize();
        let nrows = self.rows.len().max(1);
        let ncols = self.ncols();
        if ncols <= 1 || idx >= ncols { return false; }
        let f = |x: usize| if x <= idx { x } else { x - 1 };
        let cells = self.take_cells().into_iter().map(|(r, c, rs, cs, cell)| {
            let (left, end) = (f(c), f(c + cs));
            (r, left, rs, end.saturating_sub(left), cell)
        }).collect();
        if idx < self.aligns.len() { self.aligns.remove(idx); }
        if idx < self.col_widths.len() { self.col_widths.remove(idx); }
        self.put_cells(nrows, ncols - 1, cells);
        true
    }

    /// Check whether row `r` can safely move by `delta` (`-1` up, `+1` down) without splitting a merged cell.
    pub fn can_move_row(&self, r: usize, delta: isize) -> bool {
        let nrows = self.nrows();
        if r >= nrows || delta == 0 { return false; }
        let target = r as isize + delta;
        if target < 0 || target as usize >= nrows { return false; }
        let other = target as usize;
        // Neither row may participate in a multi-row span.
        let spans_multi_row = |row_idx: usize| -> bool {
            (0..self.ncols()).any(|c| {
                let (or, oc) = self.origin(row_idx, c);
                self.rows[or][oc].rowspan > 1
            })
        };
        !spans_multi_row(r) && !spans_multi_row(other)
    }

    pub fn move_row(&mut self, r: usize, delta: isize) -> bool {
        self.normalize();
        if !self.can_move_row(r, delta) { return false; }
        let other = (r as isize + delta) as usize;
        self.rows.swap(r, other);
        self.normalize();
        true
    }

    /// Check whether column `c` can safely move by `delta` (`-1` left, `+1` right) without splitting a merged cell.
    pub fn can_move_col(&self, c: usize, delta: isize) -> bool {
        let ncols = self.ncols();
        if c >= ncols || delta == 0 { return false; }
        let target = c as isize + delta;
        if target < 0 || target as usize >= ncols { return false; }
        let other = target as usize;
        let spans_multi_col = |col_idx: usize| -> bool {
            (0..self.nrows()).any(|r| {
                let (or, oc) = self.origin(r, col_idx);
                self.rows[or][oc].colspan > 1
            })
        };
        !spans_multi_col(c) && !spans_multi_col(other)
    }

    pub fn move_col(&mut self, c: usize, delta: isize) -> bool {
        self.normalize();
        if !self.can_move_col(c, delta) { return false; }
        let other = (c as isize + delta) as usize;
        for row in &mut self.rows {
            row.swap(c, other);
        }
        let ncols = self.ncols();
        if !self.aligns.is_empty() {
            self.aligns.resize(ncols, TableAlign::Left);
            self.aligns.swap(c, other);
        }
        if !self.col_widths.is_empty() {
            self.col_widths.resize(ncols, 0);
            self.col_widths.swap(c, other);
        }
        self.normalize();
        true
    }

    pub fn set_align(&mut self, col: usize, align: TableAlign) -> bool {
        self.normalize();
        let cols = self.ncols();
        if col >= cols { return false; }
        if self.align_of(col) == align { return false; }
        if self.aligns.len() < cols {
            self.aligns.resize(cols, TableAlign::Left);
        }
        self.aligns[col] = align;
        if self.aligns.iter().all(|&a| a == TableAlign::Left) {
            self.aligns.clear();
        }
        true
    }

    pub fn set_col_width(&mut self, col: usize, width: Option<u16>) -> bool {
        self.normalize();
        let cols = self.ncols();
        if col >= cols { return false; }
        let val = width.map(|w| w.clamp(50, 420)).unwrap_or(0);
        let cur = self.col_widths.get(col).copied().unwrap_or(0);
        if cur == val { return false; }
        if self.col_widths.len() < cols {
            self.col_widths.resize(cols, 0);
        }
        self.col_widths[col] = val;
        if self.col_widths.iter().all(|&w| w == 0) {
            self.col_widths.clear();
        }
        true
    }

    pub fn set_cells_bg(&mut self, a: (usize, usize), b: (usize, usize), bg: Option<String>) -> bool {
        self.normalize();
        let (r0, c0, r1, c1) = self.expand(a, b);
        let cells = self.visible_cells_in(r0, c0, r1, c1);
        let mut changed = false;
        for (r, c) in cells {
            if self.rows[r][c].bg != bg {
                self.rows[r][c].bg = bg.clone();
                changed = true;
            }
        }
        changed
    }

    pub fn set_cells_valign(&mut self, a: (usize, usize), b: (usize, usize), valign: Option<TableVAlign>) -> bool {
        self.normalize();
        let (r0, c0, r1, c1) = self.expand(a, b);
        let cells = self.visible_cells_in(r0, c0, r1, c1);
        let normalized = valign.filter(|&v| v != TableVAlign::Top);
        let mut changed = false;
        for (r, c) in cells {
            if self.rows[r][c].valign != normalized {
                self.rows[r][c].valign = normalized;
                changed = true;
            }
        }
        changed
    }

    /// Serialize as a GFM Markdown pipe table (matching `crates/core/src/markdown.rs`).
    /// Merged cells degrade gracefully by leaving covered slots empty, matching Quiet.md's exporter.
    pub fn to_gfm_markdown(&self) -> String {
        self.to_gfm_markdown_with_cloze("", 0, None)
    }

    /// Export as a GFM pipe table, respecting optional Cloze study state (`______` for hidden blanks).
    pub fn to_gfm_markdown_with_cloze(
        &self,
        owner_id: &str,
        table_cloze_base: usize,
        cloze: Option<&ClozeExport<'_>>,
    ) -> String {
        let cols = self.ncols().max(1);
        let esc = |s: &str| s.replace('|', "\\|").replace('\n', "<br>");
        let mut cell_base = table_cloze_base;
        let mut fmt_row = |r: &[NodeTableCell]| {
            let mut cells: Vec<String> = r.iter().map(|c| {
                if c.is_covered() {
                    String::new()
                } else {
                    let this_base = cell_base;
                    if c.text.contains("{{") {
                        cell_base += inline_cloze_count(&c.text);
                    }
                    let txt = if cloze.is_some() {
                        render_clozes_for_markdown(&c.text, owner_id, this_base, cloze)
                    } else if c.text.contains("{{") {
                        strip_inline_clozes(&c.text)
                    } else {
                        c.text.clone()
                    };
                    esc(&txt)
                }
            }).collect();
            cells.resize(cols, String::new());
            format!("| {} |", cells.join(" | "))
        };
        let sep = (0..cols)
            .map(|c| match self.align_of(c) {
                TableAlign::Left => " --- |",
                TableAlign::Center => " :---: |",
                TableAlign::Right => " ---: |",
            })
            .collect::<String>();
        let mut lines = Vec::with_capacity(self.rows.len() + 1);
        if let Some(first) = self.rows.first() {
            lines.push(fmt_row(first));
        } else {
            lines.push(fmt_row(&[]));
        }
        lines.push(format!("|{sep}"));
        for r in self.rows.iter().skip(1) {
            lines.push(fmt_row(r));
        }
        lines.join("\n")
    }

    /// Parse a GFM Markdown pipe table (e.g. from clipboard paste) into a `NodeTable`.
    pub fn from_gfm_markdown(raw: &str) -> Option<Self> {
        let lines: Vec<&str> = raw.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        if lines.len() < 2 { return None; }
        let split_row = |line: &str| -> Option<Vec<String>> {
            if !line.contains('|') { return None; }
            let trimmed = line.strip_prefix('|').unwrap_or(line);
            let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
            let mut cells = vec![];
            let mut cur = String::new();
            let mut chars = trimmed.chars().peekable();
            while let Some(ch) = chars.next() {
                if ch == '\\' && chars.peek() == Some(&'|') {
                    chars.next();
                    cur.push('|');
                } else if ch == '|' {
                    cells.push(cur.trim().replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n"));
                    cur.clear();
                } else {
                    cur.push(ch);
                }
            }
            cells.push(cur.trim().replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n"));
            (!cells.is_empty()).then_some(cells)
        };
        let head = split_row(lines[0])?;
        let sep_cells = split_row(lines[1])?;
        if sep_cells.is_empty() { return None; }
        let mut aligns = Vec::with_capacity(sep_cells.len());
        for sc in &sep_cells {
            let t = sc.trim();
            if t.is_empty() || !t.chars().all(|c| c == '-' || c == ':') || !t.contains('-') {
                return None;
            }
            let left = t.starts_with(':');
            let right = t.ends_with(':');
            aligns.push(match (left, right) {
                (true, true) => TableAlign::Center,
                (false, true) => TableAlign::Right,
                _ => TableAlign::Left,
            });
        }
        let mut rows = vec![head.into_iter().map(NodeTableCell::text).collect()];
        for line in &lines[2..] {
            rows.push(split_row(line)?.into_iter().map(NodeTableCell::text).collect());
        }
        let mut t = NodeTable { rows, header_row: true, header_col: false, aligns, col_widths: vec![] };
        t.normalize();
        if t.aligns.iter().all(|&a| a == TableAlign::Left) {
            t.aligns.clear();
        }
        Some(t)
    }
}

fn is_false(v: &bool) -> bool { !*v }
fn default_true() -> bool { true }
fn is_true(v: &bool) -> bool { *v }

/// Whether a mind map attachment is an imported external file (`.assets/files/...`)
/// or an existing note inside the Quiet.md library (e.g. `notes/design.md`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MapAttachmentKind {
    #[default]
    External,
    LibraryNote,
}

/// A file or library note attached to a mind map (document-level registry).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapAttachment {
    pub id: String,
    pub name: String,
    /// Library-relative path (e.g. `.assets/files/<uuid>/<name>` or `folder/note.md`).
    pub path: String,
    #[serde(default)]
    pub kind: MapAttachmentKind,
}

/// Lightweight link from a `MindNode` to an entry in `MindMap::attachments`,
/// optionally anchored to a specific PDF page (`1`-based) or short label.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeAttachmentRef {
    pub attachment_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MindNode {
    pub id: NodeId,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<MindNode>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub collapsed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    /// Optional task checkbox: `None` = plain topic, `Some(false)` = unchecked, `Some(true)` = done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo: Option<bool>,
    /// Optional multi-line note attached to this node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Optional hyperlink URL attached to this node (or `#node:<id>` for internal jump).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Optional priority marker (`1`, `2`, `3`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    /// Optional custom border/accent hex color (e.g. `#4f46e5`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Optional custom fill/background hex color independent of border `color`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_color: Option<String>,
    /// Optional custom text foreground hex color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_color: Option<String>,
    /// Optional leading emoji/icon marker (e.g. `🎯`, `🔥`, `💡`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Optional visual shape override (`Rounded`, `Pill`, `Underline`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<NodeShape>,
    /// Optional bold override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    /// Italic text style.
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    /// Strikethrough text style.
    #[serde(default, skip_serializing_if = "is_false")]
    pub strikethrough: bool,
    /// Optional relative font size (`Small`, `Normal`, `Large`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<FontSize>,
    /// Optional custom max text wrap width in scene pixels (`100..=640`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<u16>,
    /// Optional embedded image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<NodeImage>,
    /// Optional embedded table (GFM / Quiet.md table compatible).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<NodeTable>,
    /// Optional short pill tags (e.g. `P0`, `重要`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Optional visible speech-bubble callout annotation attached to this node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callout: Option<String>,
    /// Optional per-branch numbering override for this node's subtree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numbering: Option<NumberingKind>,
    /// Per-node numbering override (`Auto` = continue, `Off` = deleted/hidden, `Restart` = restart at 1).
    #[serde(default, skip_serializing_if = "NodeNumberingMode::is_auto")]
    pub number_mode: NodeNumberingMode,
    /// Optional per-node numbering format override (sticky to subsequent `Auto` siblings at the same level).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_kind: Option<NumberingKind>,
    /// Optional explicit 1-based starting counter on this node (e.g. typing `"3. "` after `"1. "` sets `Some(3)`
    /// so this node displays `3.` and subsequent `Auto` siblings continue `4.`, `5.`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_start: Option<usize>,
    /// Optional explicit decimal prefix override on this node (e.g. `[1]` for `1.1`, `[1, 1]` for `1.1.1`)
    /// when `Decimal` numbering starts under an unnumbered parent or switches prefix among siblings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_prefix: Option<Vec<usize>>,
    /// Optional boundary grouping this node's subtree (empty string = unlabeled frame).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<String>,
    /// Optional legacy single-string brace summary attached to this node's children.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// XMind-style range summaries covering contiguous child ranges (`start..=end`), each with a full `MindNode` topic tree.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub summaries: Vec<NodeSummary>,
    /// Whether this node is explicitly marked as a cloze (blank) target in study mode.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cloze: bool,
    /// When `shape == Some(NodeShape::Card)`, whether the card's body section is folded (header-only).
    #[serde(default, skip_serializing_if = "is_false")]
    pub card_collapsed: bool,
    /// Optional references to attachments in `MindMap::attachments` (with optional page anchor).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<NodeAttachmentRef>,
}

/// XMind-style range summary attached to a parent node's child range `start..=end` (inclusive).
/// Its `topic` is a first-class `MindNode` tree: selectable, editable, styleable, supports `Tab`
/// child branches, Knowledge Cards, notes, clozes, undo/redo, and delete.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSummary {
    pub start: usize,
    pub end: usize,
    pub topic: MindNode,
}

impl MindNode {
    pub fn new(id: impl Into<NodeId>, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            children: vec![],
            collapsed: false,
            side: None,
            todo: None,
            note: None,
            link: None,
            priority: None,
            color: None,
            fill_color: None,
            text_color: None,
            icon: None,
            shape: None,
            bold: None,
            italic: false,
            strikethrough: false,
            font_size: None,
            max_width: None,
            image: None,
            table: None,
            tags: vec![],
            callout: None,
            numbering: None,
            number_mode: NodeNumberingMode::Auto,
            number_kind: None,
            number_start: None,
            number_prefix: None,
            boundary: None,
            summary: None,
            summaries: vec![],
            cloze: false,
            card_collapsed: false,
            attachments: vec![],
        }
    }

    pub fn find(&self, id: &str) -> Option<&MindNode> {
        if self.id == id { return Some(self); }
        self.children.iter().find_map(|c| c.find(id))
            .or_else(|| self.summaries.iter().find_map(|sm| sm.topic.find(id)))
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut MindNode> {
        if self.id == id { return Some(self); }
        if let Some(found) = self.children.iter_mut().find_map(|c| c.find_mut(id)) {
            return Some(found);
        }
        self.summaries.iter_mut().find_map(|sm| sm.topic.find_mut(id))
    }

    pub fn parent_of(&self, id: &str) -> Option<(&MindNode, usize)> {
        for (i, c) in self.children.iter().enumerate() {
            if c.id == id { return Some((self, i)); }
            if let Some(found) = c.parent_of(id) { return Some(found); }
        }
        for sm in &self.summaries {
            if let Some(found) = sm.topic.parent_of(id) { return Some(found); }
        }
        None
    }

    pub fn parent_of_mut(&mut self, id: &str) -> Option<(&mut MindNode, usize)> {
        if let Some(i) = self.children.iter().position(|c| c.id == id) {
            return Some((self, i));
        }
        for c in &mut self.children {
            if let Some(found) = c.parent_of_mut(id) { return Some(found); }
        }
        for sm in &mut self.summaries {
            if let Some(found) = sm.topic.parent_of_mut(id) { return Some(found); }
        }
        None
    }

    pub fn depth_of(&self, id: &str) -> Option<usize> {
        if self.id == id { return Some(0); }
        self.children.iter().find_map(|c| c.depth_of(id).map(|d| d + 1))
            .or_else(|| self.summaries.iter().find_map(|sm| sm.topic.depth_of(id).map(|d| d + 1)))
    }

    pub fn contains(&self, id: &str) -> bool { self.find(id).is_some() }

    /// Total number of descendant nodes (excluding `self`).
    pub fn descendant_count(&self) -> usize {
        self.children.iter().map(|c| 1 + c.descendant_count()).sum::<usize>()
            + self.summaries.iter().map(|sm| 1 + sm.topic.descendant_count()).sum::<usize>()
    }

    /// Update `summaries` child ranges after a child is inserted at `idx`.
    pub fn adjust_summaries_on_insert(&mut self, idx: usize) {
        for sm in &mut self.summaries {
            if idx <= sm.start {
                sm.start += 1;
                sm.end += 1;
            } else if idx <= sm.end {
                sm.end += 1;
            }
        }
    }

    /// Update `summaries` child ranges after a child is removed at `idx` (dropping empty ranges).
    pub fn adjust_summaries_on_remove(&mut self, idx: usize) {
        self.summaries.retain_mut(|sm| {
            if idx < sm.start {
                sm.start -= 1;
                sm.end -= 1;
                true
            } else if idx <= sm.end {
                if sm.start == sm.end {
                    false
                } else {
                    sm.end -= 1;
                    true
                }
            } else {
                true
            }
        });
    }

    /// Whether `id` is the root topic of any `NodeSummary` in this subtree.
    pub fn is_summary_root(&self, id: &str) -> bool {
        self.summaries.iter().any(|sm| sm.topic.id == id || sm.topic.is_summary_root(id))
            || self.children.iter().any(|c| c.is_summary_root(id))
    }

    /// Remove the `NodeSummary` whose root topic has `id`, returning its owning parent node ID.
    pub fn remove_summary_by_id(&mut self, id: &str) -> Option<NodeId> {
        if let Some(pos) = self.summaries.iter().position(|sm| sm.topic.id == id) {
            self.summaries.remove(pos);
            return Some(self.id.clone());
        }
        for c in &mut self.children {
            if let Some(owner) = c.remove_summary_by_id(id) { return Some(owner); }
        }
        for sm in &mut self.summaries {
            if let Some(owner) = sm.topic.remove_summary_by_id(id) { return Some(owner); }
        }
        None
    }

    /// Total number of nodes in this subtree (including `self`).
    pub fn node_count(&self) -> usize { 1 + self.descendant_count() }

    /// Number of inline `{{...}}` clozes inside this node's title (`text`).
    pub fn text_cloze_count(&self) -> usize {
        inline_cloze_count(&self.text)
    }

    /// Number of inline `{{...}}` clozes inside this node's note / card body.
    pub fn note_cloze_count(&self) -> usize {
        let Some(nt) = self.note.as_deref() else { return 0 };
        if !nt.contains("{{") { return 0; }
        if self.shape == Some(NodeShape::Card) {
            card_body_cloze_count(&parse_card_body(nt))
        } else {
            inline_cloze_count(nt)
        }
    }

    /// Number of inline `{{...}}` clozes across all non-covered cells of this node's embedded table.
    pub fn table_cloze_count(&self) -> usize {
        let Some(tbl) = &self.table else { return 0 };
        tbl.rows.iter().flatten()
            .filter(|c| !c.is_covered() && c.text.contains("{{"))
            .map(|c| inline_cloze_count(&c.text))
            .sum()
    }

    /// Number of inline `{{...}}` clozes inside this node's callout bubble.
    pub fn callout_cloze_count(&self) -> usize {
        self.callout.as_deref().filter(|s| s.contains("{{")).map_or(0, inline_cloze_count)
    }

    /// Number of inline `{{...}}` clozes inside this node's boundary label.
    pub fn boundary_cloze_count(&self) -> usize {
        self.boundary.as_deref().filter(|s| s.contains("{{")).map_or(0, inline_cloze_count)
    }

    /// Number of inline `{{...}}` clozes inside this node's summary label.
    pub fn summary_cloze_count(&self) -> usize {
        self.summary.as_deref().filter(|s| s.contains("{{")).map_or(0, inline_cloze_count)
    }

    /// Total number of inline `{{...}}` clozes across ALL text regions of this node
    /// (`text` -> `note`/card body -> `table` cells -> `callout` -> `boundary` -> `summary`).
    pub fn total_inline_cloze_count(&self) -> usize {
        self.text_cloze_count()
            + self.note_cloze_count()
            + self.table_cloze_count()
            + self.callout_cloze_count()
            + self.boundary_cloze_count()
            + self.summary_cloze_count()
    }

    /// Whether this node has any `{{...}}` cloze blank in any text field.
    pub fn has_any_inline_cloze(&self) -> bool {
        self.total_inline_cloze_count() > 0
    }

    /// Aggregate `(done, total)` todo count across all descendants (excluding `self`).
    pub fn child_todo_progress(&self) -> Option<(usize, usize)> {
        fn walk(n: &MindNode, done: &mut usize, total: &mut usize) {
            if let Some(d) = n.todo {
                *total += 1;
                if d { *done += 1; }
            }
            for c in &n.children { walk(c, done, total); }
        }
        let (mut done, mut total) = (0, 0);
        for c in &self.children { walk(c, &mut done, &mut total); }
        (total > 0).then_some((done, total))
    }

    /// Union of explicit `self.tags` and inline `#tags` written in `self.text` (deduplicated).
    pub fn all_effective_tags(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.tags.len());
        let mut seen = HashSet::new();
        for t in &self.tags {
            if seen.insert(t.clone()) { out.push(t.clone()); }
        }
        for t in parse_inline_tags(&self.text) {
            if seen.insert(t.clone()) { out.push(t); }
        }
        out
    }

    /// Whether this node carries `tag` either in `self.tags` or as an inline `#tag` in `self.text`.
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag) || parse_inline_tags(&self.text).iter().any(|t| t == tag)
    }

    fn collect_ids(&self, out: &mut HashSet<String>) {
        out.insert(self.id.clone());
        for c in &self.children { c.collect_ids(out); }
        for sm in &self.summaries { sm.topic.collect_ids(out); }
    }

    fn collect_text<'a>(&'a self, out: &mut Vec<&'a str>) {
        let t = self.text.trim();
        if !t.is_empty() { out.push(t); }
        if let Some(note) = &self.note {
            let nt = note.trim();
            if !nt.is_empty() { out.push(nt); }
        }
        if let Some(tbl) = &self.table {
            for r in &tbl.rows {
                for cell in r {
                    if cell.is_covered() { continue; }
                    let ct = cell.text.trim();
                    if !ct.is_empty() { out.push(ct); }
                }
            }
        }
        for c in &self.children { c.collect_text(out); }
        for sm in &self.summaries { sm.topic.collect_text(out); }
    }

    fn hash_into(&self, h: &mut u64) {
        let mix = |h: &mut u64, v: u64| { *h = h.wrapping_mul(0x100000001b3) ^ v; };
        for b in self.id.bytes() { mix(h, b as u64); }
        mix(h, 0xff);
        for b in self.text.bytes() { mix(h, b as u64); }
        mix(h, self.collapsed as u64);
        mix(h, match self.side { None => 0, Some(Side::Left) => 1, Some(Side::Right) => 2 });
        mix(h, match self.todo { None => 0, Some(false) => 1, Some(true) => 2 });
        mix(h, self.priority.unwrap_or(0) as u64);
        mix(h, self.shape.map_or(0, |s| s as u64 + 1));
        mix(h, self.bold.map_or(0, |b| b as u64 + 1));
        mix(h, self.italic as u64);
        mix(h, self.strikethrough as u64);
        mix(h, self.font_size.map_or(0, |f| f as u64 + 1));
        mix(h, self.max_width.unwrap_or(0) as u64);
        mix(h, self.numbering.map_or(0, |n| n as u64 + 1));
        mix(h, self.number_mode as u64);
        mix(h, self.number_kind.map_or(0, |k| k as u64 + 1));
        mix(h, self.number_start.unwrap_or(0) as u64);
        if let Some(pfx) = &self.number_prefix {
            mix(h, 0xf9);
            mix(h, pfx.len() as u64 + 1);
            for &v in pfx { mix(h, v as u64); }
        }
        mix(h, self.cloze as u64);
        mix(h, self.card_collapsed as u64);
        if let Some(note) = &self.note { for b in note.bytes() { mix(h, b as u64); } }
        if let Some(link) = &self.link { for b in link.bytes() { mix(h, b as u64); } }
        if let Some(col) = &self.color { for b in col.bytes() { mix(h, b as u64); } }
        if let Some(col) = &self.fill_color { mix(h, 0xf1); for b in col.bytes() { mix(h, b as u64); } }
        if let Some(col) = &self.text_color { mix(h, 0xf2); for b in col.bytes() { mix(h, b as u64); } }
        if let Some(ic) = &self.icon { for b in ic.bytes() { mix(h, b as u64); } }
        if let Some(co) = &self.callout { mix(h, 0xf3); for b in co.bytes() { mix(h, b as u64); } }
        if let Some(im) = &self.image {
            mix(h, im.data_url.len() as u64);
            mix(h, im.width as u64);
            mix(h, im.height as u64);
            mix(h, im.scale_pct.unwrap_or(100) as u64);
        }
        if let Some(tbl) = &self.table {
            mix(h, 0xf4);
            mix(h, tbl.header_row as u64);
            mix(h, tbl.header_col as u64);
            mix(h, tbl.rows.len() as u64);
            for a in &tbl.aligns { mix(h, *a as u64 + 1); }
            for w in &tbl.col_widths { mix(h, *w as u64); }
            for r in &tbl.rows {
                mix(h, r.len() as u64);
                for c in r {
                    mix(h, c.colspan as u64);
                    mix(h, c.rowspan as u64);
                    mix(h, c.valign.map_or(0, |v| v as u64 + 1));
                    if let Some(bg) = &c.bg { for b in bg.bytes() { mix(h, b as u64); } }
                    for b in c.text.bytes() { mix(h, b as u64); }
                    mix(h, 0xfd);
                }
            }
        }
        for tag in &self.tags { for b in tag.bytes() { mix(h, b as u64); } mix(h, 0xfe); }
        for att in &self.attachments {
            for b in att.attachment_id.bytes() { mix(h, b as u64); }
            mix(h, att.page.unwrap_or(0) as u64);
            if let Some(l) = &att.label { for b in l.bytes() { mix(h, b as u64); } }
            mix(h, 0xfb);
        }
        if let Some(bd) = &self.boundary { mix(h, 1); for b in bd.bytes() { mix(h, b as u64); } }
        if let Some(sm) = &self.summary { mix(h, 2); for b in sm.bytes() { mix(h, b as u64); } }
        mix(h, self.summaries.len() as u64);
        for sm in &self.summaries {
            mix(h, 0xf6);
            mix(h, sm.start as u64);
            mix(h, sm.end as u64);
            sm.topic.hash_into(h);
        }
        mix(h, self.children.len() as u64);
        for c in &self.children { c.hash_into(h); }
    }

    fn ensure_unique_ids(&mut self, seen: &mut HashSet<String>, counter: &mut u64) {
        if self.id.is_empty() || !seen.insert(self.id.clone()) {
            loop {
                *counter += 1;
                let cand = format!("n{}", *counter);
                if seen.insert(cand.clone()) { self.id = cand; break; }
            }
        }
        for c in &mut self.children { c.ensure_unique_ids(seen, counter); }
        for sm in &mut self.summaries { sm.topic.ensure_unique_ids(seen, counter); }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Relationship {
    pub id: String,
    pub from: NodeId,
    pub to: NodeId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Whether the connector line is dashed (true by default for visual distinction from tree edges).
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub dashed: bool,
    /// Whether arrowheads are drawn at both endpoints.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bidirectional: bool,
    /// Optional custom hex color (e.g. `#e11d48`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Optional manual control-point delta `[dx, dy]` in scene pixels from the default curve bend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctrl_offset: Option<[f32; 2]>,
}

impl Relationship {
    pub fn new(id: impl Into<String>, from: impl Into<NodeId>, to: impl Into<NodeId>, label: Option<String>) -> Self {
        Self {
            id: id.into(),
            from: from.into(),
            to: to.into(),
            label,
            dashed: true,
            bidirectional: false,
            color: None,
            ctrl_offset: None,
        }
    }
}

/// An independent floating topic positioned freely on the canvas at `(x, y)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloatingTopic {
    pub root: MindNode,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MindMap {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub layout: LayoutKind,
    #[serde(default)]
    pub theme: ThemeKind,
    #[serde(default)]
    pub edge_style: EdgeStyle,
    #[serde(default)]
    pub numbering: NumberingKind,
    #[serde(default)]
    pub canvas_bg: CanvasBg,
    #[serde(default)]
    pub grid_style: GridStyle,
    /// Whether node notes are displayed inline as muted subtitles below node titles.
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_notes: bool,
    /// Whether completed todo nodes (`todo == Some(true)`) are hidden from the canvas.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hide_completed: bool,
    /// Global display mode for embedded images (`Normal` / `Compact` / `Hidden`).
    #[serde(default)]
    pub image_display: ImageDisplayMode,
    /// Map-wide default maximum text wrap width in px for nodes without a custom `max_width`
    /// (`None` uses the built-in default `DEFAULT_NODE_MAX_WIDTH` = 280px).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_node_width: Option<u16>,
    pub root: MindNode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub floating: Vec<FloatingTopic>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relationships: Vec<Relationship>,
    /// Document-level registry of external files and linked library notes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<MapAttachment>,
    /// Inline cloze blanks marked as weak / unmastered for targeted review `(node_id, cloze_index)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weak_clozes: Vec<(NodeId, usize)>,
}

fn default_version() -> u32 { FORMAT_VERSION }

impl Default for MindMap {
    fn default() -> Self { Self::starter("中心主题") }
}

impl MindMap {
    /// A brand-new mind map with a root and three starter branches.
    pub fn starter(title: &str) -> Self {
        let root_text = if title.trim().is_empty() { "中心主题" } else { title.trim() };
        let mut root = MindNode::new("root", root_text);
        root.children = vec![
            MindNode::new("n1", "分支主题 1"),
            MindNode::new("n2", "分支主题 2"),
            MindNode::new("n3", "分支主题 3"),
        ];
        Self {
            version: FORMAT_VERSION,
            layout: LayoutKind::LogicRight,
            theme: ThemeKind::Rainbow,
            edge_style: EdgeStyle::Bezier,
            numbering: NumberingKind::None,
            canvas_bg: CanvasBg::Default,
            grid_style: GridStyle::Dots,
            show_notes: false,
            hide_completed: false,
            image_display: ImageDisplayMode::Normal,
            default_node_width: None,
            root,
            floating: vec![],
            relationships: vec![],
            attachments: vec![],
            weak_clozes: vec![],
        }
    }

    /// A minimal mind map containing only the root node.
    pub fn single(title: &str) -> Self {
        let root_text = if title.trim().is_empty() { "中心主题" } else { title.trim() };
        Self {
            version: FORMAT_VERSION,
            layout: LayoutKind::LogicRight,
            theme: ThemeKind::Rainbow,
            edge_style: EdgeStyle::Bezier,
            numbering: NumberingKind::None,
            canvas_bg: CanvasBg::Default,
            grid_style: GridStyle::Dots,
            show_notes: false,
            hide_completed: false,
            image_display: ImageDisplayMode::Normal,
            default_node_width: None,
            root: MindNode::new("root", root_text),
            floating: vec![],
            relationships: vec![],
            attachments: vec![],
            weak_clozes: vec![],
        }
    }

    pub fn from_file(json: &str) -> anyhow::Result<Self> {
        let mut map: MindMap = serde_json::from_str(json)?;
        let mut seen = HashSet::new();
        let mut counter = 0;
        map.root.ensure_unique_ids(&mut seen, &mut counter);
        for f in &mut map.floating { f.root.ensure_unique_ids(&mut seen, &mut counter); }
        if map.version == 0 { map.version = FORMAT_VERSION; }
        Ok(map)
    }

    pub fn file_json(&self) -> String {
        let mut out = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string());
        out.push('\n');
        out
    }

    pub fn is_weak_cloze(&self, id: &str, idx: usize) -> bool {
        self.weak_clozes.iter().any(|(nid, i)| *i == idx && nid == id)
    }

    pub fn toggle_weak_cloze(&mut self, id: &str, idx: usize) -> bool {
        if let Some(pos) = self.weak_clozes.iter().position(|(nid, i)| *i == idx && nid == id) {
            self.weak_clozes.remove(pos);
            false
        } else {
            self.weak_clozes.push((id.to_string(), idx));
            true
        }
    }

    /// Return the effective `NumberingKind` inherited by `id` from its ancestors (or map-wide setting).
    pub fn effective_numbering_kind_for(&self, id: &str) -> NumberingKind {
        fn find_kind(
            children: &[MindNode],
            target: &str,
            active: NumberingKind,
        ) -> Option<NumberingKind> {
            for ch in children {
                if ch.id == target {
                    return Some(active);
                }
                let next = ch.numbering.unwrap_or(active);
                if let Some(k) = find_kind(&ch.children, target, next) {
                    return Some(k);
                }
            }
            None
        }
        let rk = self.root.numbering.unwrap_or(self.numbering);
        if let Some(k) = find_kind(&self.root.children, id, rk) {
            return k;
        }
        for ft in &self.floating {
            let fk = ft.root.numbering.unwrap_or(self.numbering);
            if let Some(k) = find_kind(&ft.root.children, id, fk) {
                return k;
            }
        }
        NumberingKind::None
    }

    /// Return `(active_kind, base_prefix, next_auto_seq)` that `id` would naturally receive if set to `Auto` with no overrides.
    pub fn expected_auto_slot(&self, id: &str) -> Option<(NumberingKind, Vec<usize>, usize)> {
        if self.is_root(id) || self.is_floating_root(id) || self.is_summary_root(id) {
            return None;
        }
        fn walk_slot(
            children: &[MindNode],
            target: &str,
            parent_path: &[usize],
            active: NumberingKind,
        ) -> Option<(NumberingKind, Vec<usize>, usize)> {
            let mut seq = 0usize;
            let mut cur_kind = active;
            let mut cur_prefix: Option<&[usize]> = None;
            for ch in children {
                if ch.id == target {
                    let base = if cur_kind == NumberingKind::Decimal {
                        cur_prefix.unwrap_or(parent_path).to_vec()
                    } else {
                        parent_path.to_vec()
                    };
                    let next_seq = if cur_kind == NumberingKind::None { 1 } else { seq + 1 };
                    return Some((cur_kind, base, next_seq));
                }
                match ch.number_mode {
                    NodeNumberingMode::Off => {
                        if !ch.children.is_empty() {
                            let next_k = ch.numbering.unwrap_or(cur_kind);
                            let sub: Vec<usize> = if ch.numbering.is_some() || cur_kind == NumberingKind::Decimal {
                                vec![]
                            } else {
                                parent_path.to_vec()
                            };
                            if let Some(hit) = walk_slot(&ch.children, target, &sub, next_k) {
                                return Some(hit);
                            }
                        }
                    }
                    NodeNumberingMode::Restart | NodeNumberingMode::Auto => {
                        if let Some(k) = ch.number_kind && k != cur_kind {
                            cur_kind = k;
                            cur_prefix = None;
                        }
                        if cur_kind == NumberingKind::Decimal
                            && let Some(ref pfx) = ch.number_prefix
                        {
                            cur_prefix = Some(pfx.as_slice());
                        }
                        if let Some(start) = ch.number_start.filter(|&s| s >= 1) {
                            seq = start;
                        } else if ch.number_mode == NodeNumberingMode::Restart {
                            seq = 1;
                        } else {
                            seq += 1;
                        }
                        if !ch.children.is_empty() {
                            let base = if cur_kind == NumberingKind::Decimal {
                                cur_prefix.unwrap_or(parent_path)
                            } else {
                                parent_path
                            };
                            let mut my_path = Vec::with_capacity(base.len() + 1);
                            my_path.extend_from_slice(base);
                            my_path.push(seq);
                            let next_k = ch.numbering.unwrap_or(cur_kind);
                            let child_parent: &[usize] = if ch.numbering.is_some() && next_k != NumberingKind::Decimal {
                                &[]
                            } else {
                                &my_path
                            };
                            if let Some(hit) = walk_slot(&ch.children, target, child_parent, next_k) {
                                return Some(hit);
                            }
                        }
                    }
                }
            }
            None
        }
        let rk = self.root.numbering.unwrap_or(self.numbering);
        if let Some(hit) = walk_slot(&self.root.children, id, &[], rk) {
            return Some(hit);
        }
        for ft in &self.floating {
            let fk = ft.root.numbering.unwrap_or(self.numbering);
            if let Some(hit) = walk_slot(&ft.root.children, id, &[], fk) {
                return Some(hit);
            }
        }
        None
    }

    /// Return the active 1-based numbering path assigned to `id` itself (e.g. `[1]` for `1.`, `[1, 1]` for `1.1`),
    /// or empty if `id` is a root or currently unnumbered.
    pub fn numbering_path_of(&self, id: &str) -> Vec<usize> {
        if self.is_root(id) || self.is_floating_root(id) || self.is_summary_root(id) {
            return vec![];
        }
        fn walk_path(
            children: &[MindNode],
            target: &str,
            parent_path: &[usize],
            active: NumberingKind,
        ) -> Option<Vec<usize>> {
            let mut seq = 0usize;
            let mut cur_kind = active;
            let mut cur_prefix: Option<&[usize]> = None;
            for ch in children {
                match ch.number_mode {
                    NodeNumberingMode::Off => {
                        if ch.id == target {
                            return Some(vec![]);
                        }
                        if !ch.children.is_empty() {
                            let next_k = ch.numbering.unwrap_or(cur_kind);
                            let sub: Vec<usize> = if ch.numbering.is_some() || cur_kind == NumberingKind::Decimal {
                                vec![]
                            } else {
                                parent_path.to_vec()
                            };
                            if let Some(hit) = walk_path(&ch.children, target, &sub, next_k) {
                                return Some(hit);
                            }
                        }
                    }
                    NodeNumberingMode::Restart | NodeNumberingMode::Auto => {
                        if let Some(k) = ch.number_kind && k != cur_kind {
                            cur_kind = k;
                            cur_prefix = None;
                        }
                        if cur_kind == NumberingKind::Decimal
                            && let Some(ref pfx) = ch.number_prefix
                        {
                            cur_prefix = Some(pfx.as_slice());
                        }
                        if let Some(start) = ch.number_start.filter(|&s| s >= 1) {
                            seq = start;
                        } else if ch.number_mode == NodeNumberingMode::Restart {
                            seq = 1;
                        } else {
                            seq += 1;
                        }
                        let base = if cur_kind == NumberingKind::Decimal {
                            cur_prefix.unwrap_or(parent_path)
                        } else {
                            parent_path
                        };
                        let mut my_path = Vec::with_capacity(base.len() + 1);
                        my_path.extend_from_slice(base);
                        my_path.push(seq);
                        if ch.id == target {
                            return Some(if cur_kind == NumberingKind::None { vec![] } else { my_path });
                        }
                        if !ch.children.is_empty() {
                            let next_k = ch.numbering.unwrap_or(cur_kind);
                            let child_parent: &[usize] = if ch.numbering.is_some() && next_k != NumberingKind::Decimal {
                                &[]
                            } else {
                                &my_path
                            };
                            if let Some(hit) = walk_path(&ch.children, target, child_parent, next_k) {
                                return Some(hit);
                            }
                        }
                    }
                }
            }
            None
        }
        let rk = self.root.numbering.unwrap_or(self.numbering);
        if let Some(hit) = walk_path(&self.root.children, id, &[], rk) {
            return hit;
        }
        for ft in &self.floating {
            let fk = ft.root.numbering.unwrap_or(self.numbering);
            if let Some(hit) = walk_path(&ft.root.children, id, &[], fk) {
                return hit;
            }
        }
        vec![]
    }

    /// Compute the formatted numbering label for every numbered node in the map (shared by outline/cloze views).
    pub fn computed_number_labels(&self) -> std::collections::HashMap<NodeId, String> {
        let mut out = std::collections::HashMap::new();
        fn walk_labels(
            children: &[MindNode],
            parent_path: &[usize],
            active: NumberingKind,
            out: &mut std::collections::HashMap<NodeId, String>,
        ) {
            let mut seq = 0usize;
            let mut cur_kind = active;
            let mut cur_prefix: Option<&[usize]> = None;
            for ch in children {
                match ch.number_mode {
                    NodeNumberingMode::Off => {
                        if !ch.children.is_empty() {
                            let next_k = ch.numbering.unwrap_or(cur_kind);
                            let sub: Vec<usize> = if ch.numbering.is_some() || cur_kind == NumberingKind::Decimal {
                                vec![]
                            } else {
                                parent_path.to_vec()
                            };
                            walk_labels(&ch.children, &sub, next_k, out);
                        }
                    }
                    NodeNumberingMode::Restart | NodeNumberingMode::Auto => {
                        if let Some(k) = ch.number_kind && k != cur_kind {
                            cur_kind = k;
                            cur_prefix = None;
                        }
                        if cur_kind == NumberingKind::Decimal
                            && let Some(ref pfx) = ch.number_prefix
                        {
                            cur_prefix = Some(pfx.as_slice());
                        }
                        if let Some(start) = ch.number_start.filter(|&s| s >= 1) {
                            seq = start;
                        } else if ch.number_mode == NodeNumberingMode::Restart {
                            seq = 1;
                        } else {
                            seq += 1;
                        }
                        let base = if cur_kind == NumberingKind::Decimal {
                            cur_prefix.unwrap_or(parent_path)
                        } else {
                            parent_path
                        };
                        let mut my_path = Vec::with_capacity(base.len() + 1);
                        my_path.extend_from_slice(base);
                        my_path.push(seq);
                        if let Some(lbl) = cur_kind.format(&my_path) {
                            out.insert(ch.id.clone(), lbl);
                        }
                        if !ch.children.is_empty() {
                            let next_k = ch.numbering.unwrap_or(cur_kind);
                            let child_parent: &[usize] = if ch.numbering.is_some() && next_k != NumberingKind::Decimal {
                                &[]
                            } else {
                                &my_path
                            };
                            walk_labels(&ch.children, child_parent, next_k, out);
                        }
                    }
                }
            }
        }
        let rk = self.root.numbering.unwrap_or(self.numbering);
        walk_labels(&self.root.children, &[], rk, &mut out);
        for ft in &self.floating {
            let fk = ft.root.numbering.unwrap_or(self.numbering);
            walk_labels(&ft.root.children, &[], fk, &mut out);
        }
        out
    }

    /// Preview what label `id` would display if set to `mode` (`Auto` = continue, `Restart` = restart from 1).
    /// Returns `None` for `Off` or roots. If no numbering style is active yet, previews using `NumberingKind::Number`.
    pub fn preview_node_number(&self, id: &str, mode: NodeNumberingMode) -> Option<String> {
        if mode == NodeNumberingMode::Off || self.is_root(id) || self.is_floating_root(id) || self.is_summary_root(id) {
            return None;
        }
        let (active, base, next_auto_seq) = self.expected_auto_slot(id)?;
        let eff_kind = if active == NumberingKind::None { NumberingKind::Number } else { active };
        let next_seq = match mode {
            NodeNumberingMode::Off => return None,
            NodeNumberingMode::Restart => 1,
            NodeNumberingMode::Auto => next_auto_seq,
        };
        let mut p = if active == NumberingKind::None { vec![] } else { base };
        p.push(next_seq);
        eff_kind.format(&p)
    }

    /// Content fingerprint used by caches (thumbnails, `hash_block`).
    pub fn fingerprint(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        h = h.wrapping_mul(0x100000001b3) ^ (self.layout as u64);
        h = h.wrapping_mul(0x100000001b3) ^ (self.theme as u64);
        h = h.wrapping_mul(0x100000001b3) ^ (self.edge_style as u64);
        h = h.wrapping_mul(0x100000001b3) ^ (self.numbering as u64);
        h = h.wrapping_mul(0x100000001b3) ^ (self.canvas_bg as u64);
        h = h.wrapping_mul(0x100000001b3) ^ (self.grid_style as u64);
        h = h.wrapping_mul(0x100000001b3) ^ (self.show_notes as u64);
        h = h.wrapping_mul(0x100000001b3) ^ (self.hide_completed as u64);
        h = h.wrapping_mul(0x100000001b3) ^ (self.image_display as u64);
        h = h.wrapping_mul(0x100000001b3) ^ (self.default_node_width.unwrap_or(0) as u64);
        self.root.hash_into(&mut h);
        for f in &self.floating {
            h = h.wrapping_mul(0x100000001b3) ^ (f.x.to_bits() as u64);
            h = h.wrapping_mul(0x100000001b3) ^ (f.y.to_bits() as u64);
            f.root.hash_into(&mut h);
        }
        for r in &self.relationships {
            for b in r.id.bytes().chain(r.from.bytes()).chain(r.to.bytes()) {
                h = h.wrapping_mul(0x100000001b3) ^ (b as u64);
            }
            h = h.wrapping_mul(0x100000001b3) ^ (r.dashed as u64);
            h = h.wrapping_mul(0x100000001b3) ^ (r.bidirectional as u64);
            if let Some(col) = &r.color {
                for b in col.bytes() { h = h.wrapping_mul(0x100000001b3) ^ (b as u64); }
            }
            if let Some([dx, dy]) = r.ctrl_offset {
                h = h.wrapping_mul(0x100000001b3) ^ (dx.to_bits() as u64);
                h = h.wrapping_mul(0x100000001b3) ^ (dy.to_bits() as u64);
            }
            if let Some(lbl) = &r.label {
                for b in lbl.bytes() { h = h.wrapping_mul(0x100000001b3) ^ (b as u64); }
            }
        }
        for att in &self.attachments {
            for b in att.id.bytes().chain(att.name.bytes()).chain(att.path.bytes()) {
                h = h.wrapping_mul(0x100000001b3) ^ (b as u64);
            }
            h = h.wrapping_mul(0x100000001b3) ^ (att.kind as u64);
        }
        h
    }

    /// Look up a document-level attachment by ID.
    pub fn attachment(&self, id: &str) -> Option<&MapAttachment> {
        self.attachments.iter().find(|a| a.id == id)
    }

    /// Reverse lookup: all nodes referencing `attachment_id` (optionally filtered to `page`).
    /// Returns `(node_id, clean_title, linked_page)` in DFS order.
    pub fn nodes_for_attachment(&self, attachment_id: &str, page: Option<u32>) -> Vec<(NodeId, String, Option<u32>)> {
        fn walk(n: &MindNode, att_id: &str, page: Option<u32>, out: &mut Vec<(NodeId, String, Option<u32>)>) {
            for r in &n.attachments {
                if r.attachment_id == att_id && (page.is_none() || r.page == page) {
                    let clean = strip_inline_formatting(&n.text);
                    let title = if clean.trim().is_empty() { "主题".to_string() } else { clean };
                    out.push((n.id.clone(), title, r.page));
                    break;
                }
            }
            for c in &n.children { walk(c, att_id, page, out); }
            for sm in &n.summaries { walk(&sm.topic, att_id, page, out); }
        }
        let mut out = vec![];
        walk(&self.root, attachment_id, page, &mut out);
        for f in &self.floating { walk(&f.root, attachment_id, page, &mut out); }
        out
    }

    /// Plain text across all nodes (main tree + floating topics), for global library search.
    pub fn plain_text(&self) -> String {
        let mut out = vec![];
        self.root.collect_text(&mut out);
        for f in &self.floating { f.root.collect_text(&mut out); }
        out.join("\n")
    }

    /// Summary statistics: `(total_nodes, done_todos, total_todos)`.
    pub fn stats(&self) -> (usize, usize, usize) {
        fn walk(n: &MindNode, nodes: &mut usize, done: &mut usize, todos: &mut usize) {
            *nodes += 1;
            if let Some(d) = n.todo {
                *todos += 1;
                if d { *done += 1; }
            }
            for c in &n.children { walk(c, nodes, done, todos); }
            for sm in &n.summaries { walk(&sm.topic, nodes, done, todos); }
        }
        let (mut nodes, mut done, mut todos) = (0, 0, 0);
        walk(&self.root, &mut nodes, &mut done, &mut todos);
        for f in &self.floating { walk(&f.root, &mut nodes, &mut done, &mut todos); }
        (nodes, done, todos)
    }

    pub fn next_id(&self) -> NodeId {
        let mut ids = HashSet::new();
        self.root.collect_ids(&mut ids);
        for f in &self.floating { f.root.collect_ids(&mut ids); }
        let mut n = ids.len() as u64 + 1;
        loop {
            let cand = format!("n{n}");
            if !ids.contains(&cand) { return cand; }
            n += 1;
        }
    }

    pub fn find(&self, id: &str) -> Option<&MindNode> {
        self.root.find(id).or_else(|| self.floating.iter().find_map(|f| f.root.find(id)))
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut MindNode> {
        if let Some(n) = self.root.find_mut(id) { return Some(n); }
        self.floating.iter_mut().find_map(|f| f.root.find_mut(id))
    }

    pub fn parent_of(&self, id: &str) -> Option<(&MindNode, usize)> {
        self.root.parent_of(id).or_else(|| self.floating.iter().find_map(|f| f.root.parent_of(id)))
    }

    pub fn parent_of_mut(&mut self, id: &str) -> Option<(&mut MindNode, usize)> {
        if let Some(p) = self.root.parent_of_mut(id) { return Some(p); }
        self.floating.iter_mut().find_map(|f| f.root.parent_of_mut(id))
    }

    pub fn depth_of(&self, id: &str) -> Option<usize> {
        if let Some(d) = self.root.depth_of(id) { return Some(d); }
        self.floating.iter().find_map(|f| f.root.depth_of(id).map(|d| d + 1))
    }

    pub fn is_root(&self, id: &str) -> bool { self.root.id == id }
    pub fn is_floating_root(&self, id: &str) -> bool { self.floating.iter().any(|f| f.root.id == id) }
    pub fn is_summary_root(&self, id: &str) -> bool {
        self.root.is_summary_root(id) || self.floating.iter().any(|f| f.root.is_summary_root(id))
    }
    pub fn remove_summary_by_id(&mut self, id: &str) -> Option<NodeId> {
        if let Some(owner) = self.root.remove_summary_by_id(id) { return Some(owner); }
        self.floating.iter_mut().find_map(|f| f.root.remove_summary_by_id(id))
    }

    pub fn node_count(&self) -> usize {
        self.root.node_count() + self.floating.iter().map(|f| f.root.node_count()).sum::<usize>()
    }

    /// Whether any node in the map has an explicit `cloze` mark set.
    pub fn has_cloze_marks(&self) -> bool {
        fn walk(n: &MindNode) -> bool {
            n.cloze || n.children.iter().any(walk) || n.summaries.iter().any(|sm| walk(&sm.topic))
        }
        walk(&self.root) || self.floating.iter().any(|f| walk(&f.root))
    }

    /// Ordered list of all `(node_id, cloze_index)` inline `{{...}}` blanks across visible nodes
    /// (covering titles, card bodies / notes, embedded table cells, and callouts).
    /// Canonical cloze reveal key owner ID for a cross-branch relationship label.
    pub fn rel_cloze_key(rel_id: &str) -> String {
        format!("rel:{rel_id}")
    }

    pub fn inline_cloze_items(&self) -> Vec<(NodeId, usize)> {
        fn walk(n: &MindNode, out: &mut Vec<(NodeId, usize)>) {
            let count = n.total_inline_cloze_count();
            for i in 0..count {
                out.push((n.id.clone(), i));
            }
            if !n.collapsed {
                for c in &n.children { walk(c, out); }
                for sm in &n.summaries { walk(&sm.topic, out); }
            }
        }
        let mut out = vec![];
        walk(&self.root, &mut out);
        for f in &self.floating { walk(&f.root, &mut out); }
        for rel in &self.relationships {
            if let Some(lbl) = rel.label.as_deref().filter(|s| s.contains("{{")) {
                let count = inline_cloze_count(lbl);
                let key_id = Self::rel_cloze_key(&rel.id);
                for i in 0..count {
                    out.push((key_id.clone(), i));
                }
            }
        }
        out
    }

    /// Ordered DFS pre-order sequence of all nodes for Presentation Mode.
    pub fn presentation_order(&self) -> Vec<NodeId> {
        fn walk(n: &MindNode, out: &mut Vec<NodeId>) {
            out.push(n.id.clone());
            for c in &n.children { walk(c, out); }
            for sm in &n.summaries { walk(&sm.topic, out); }
        }
        let mut out = Vec::with_capacity(self.node_count());
        walk(&self.root, &mut out);
        for f in &self.floating { walk(&f.root, &mut out); }
        out
    }

    /// Ancestor breadcrumb path from root down to `id` (inclusive).
    pub fn ancestor_path(&self, id: &str) -> Vec<NodeId> {
        fn walk(n: &MindNode, target: &str, path: &mut Vec<NodeId>) -> bool {
            path.push(n.id.clone());
            if n.id == target { return true; }
            for c in &n.children {
                if walk(c, target, path) { return true; }
            }
            for sm in &n.summaries {
                if walk(&sm.topic, target, path) { return true; }
            }
            path.pop();
            false
        }
        let mut path = vec![];
        if walk(&self.root, id, &mut path) { return path; }
        for f in &self.floating {
            path.clear();
            if walk(&f.root, id, &mut path) { return path; }
        }
        vec![]
    }

    /// Highlight set for Presentation Mode: ancestor path + current node + its direct children.
    pub fn presentation_focus_set(&self, id: &str) -> HashSet<NodeId> {
        let mut set: HashSet<NodeId> = self.ancestor_path(id).into_iter().collect();
        if let Some(n) = self.find(id) {
            for c in &n.children {
                set.insert(c.id.clone());
            }
        }
        set
    }

    /// All unique tags present across the map (explicit `tags` + inline `#tags`, in first-seen order).
    pub fn all_tags(&self) -> Vec<String> {
        let mut out = vec![];
        let mut seen = HashSet::new();
        fn walk(n: &MindNode, out: &mut Vec<String>, seen: &mut HashSet<String>) {
            for t in n.all_effective_tags() {
                if seen.insert(t.clone()) {
                    out.push(t);
                }
            }
            for c in &n.children { walk(c, out, seen); }
            for sm in &n.summaries { walk(&sm.topic, out, seen); }
        }
        walk(&self.root, &mut out, &mut seen);
        for f in &self.floating { walk(&f.root, &mut out, &mut seen); }
        out
    }

    /// Number of non-root nodes currently marked as completed todos (`todo == Some(true)`).
    pub fn completed_todo_count(&self) -> usize {
        fn walk(n: &MindNode, is_root: bool) -> usize {
            let self_done = usize::from(!is_root && n.todo == Some(true));
            self_done
                + n.children.iter().map(|c| walk(c, false)).sum::<usize>()
                + n.summaries.iter().map(|sm| walk(&sm.topic, false)).sum::<usize>()
        }
        walk(&self.root, true) + self.floating.iter().map(|f| walk(&f.root, false)).sum::<usize>()
    }

    /// Whether `id` is currently visible (no ancestor is collapsed).
    pub fn is_visible(&self, id: &str) -> bool {
        fn walk(n: &MindNode, target: &str) -> Option<bool> {
            if n.id == target { return Some(true); }
            for c in &n.children {
                if let Some(vis) = walk(c, target) { return Some(vis && !n.collapsed); }
            }
            for sm in &n.summaries {
                if let Some(vis) = walk(&sm.topic, target) { return Some(vis && !n.collapsed); }
            }
            None
        }
        walk(&self.root, id)
            .or_else(|| self.floating.iter().find_map(|f| walk(&f.root, id)))
            .unwrap_or(false)
    }

    /// Expand every collapsed ancestor of `id` so it becomes visible.
    pub fn reveal(&mut self, id: &str) -> bool {
        fn walk(n: &mut MindNode, target: &str) -> (bool, bool) {
            if n.id == target { return (true, false); }
            for c in &mut n.children {
                let (found, mut changed) = walk(c, target);
                if found {
                    if n.collapsed { n.collapsed = false; changed = true; }
                    return (true, changed);
                }
            }
            for sm in &mut n.summaries {
                let (found, mut changed) = walk(&mut sm.topic, target);
                if found {
                    if n.collapsed { n.collapsed = false; changed = true; }
                    return (true, changed);
                }
            }
            (false, false)
        }
        let (found, changed) = walk(&mut self.root, id);
        if found { return changed; }
        for f in &mut self.floating {
            let (found, changed) = walk(&mut f.root, id);
            if found { return changed; }
        }
        false
    }
}

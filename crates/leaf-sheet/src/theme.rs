//! Colours, type, and icons.

use std::sync::Arc;

use gpui_kit::*;

use crate::engine::Tint;

pub type Color = Hsla;

fn srgb(hex: u32) -> Color {
    rgb(hex).into()
}

fn srgba(hex: u32) -> Color {
    rgba(hex).into()
}

/// Blends `a` toward `b` by `t`, in HSL space.
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        h: a.h + (b.h - a.h) * t,
        s: a.s + (b.s - a.s) * t,
        l: a.l + (b.l - a.l) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color,
    pub sidebar: Color,
    pub header: Color,
    pub text: Color,
    pub muted: Color,
    /// `muted` on the sidebar, made of translucent text so a selected row's colour shows through.
    pub secondary: Color,
    pub faint: Color,
    /// Lines between cells. See-through, so they also show on a cell's fill.
    pub line: Color,
    /// Lines between parts of the window.
    pub edge: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub hover: Color,
    pub press: Color,
    pub field: Color,
    pub panel: Color,
    pub shadow: Color,
    pub danger: Color,
    /// The faces of the buttons a swipe uncovers: Delete, the quiet first button, Recover.
    pub swipe_delete: Color,
    pub swipe_neutral: Color,
    pub swipe_recover: Color,
    /// Glyphs on those faced buttons.
    pub on_color: Color,
}

pub fn theme(dark: bool) -> Theme {
    if dark {
        Theme {
            dark,
            bg: srgb(0x1C1C1E),
            sidebar: srgb(0x262628),
            header: srgb(0x222224),
            text: srgb(0xF2F2F5),
            muted: srgb(0xA1A1A8),
            secondary: srgba(0xF2F2F59A),
            faint: srgb(0x75757C),
            line: srgba(0xF5F5FF14),
            edge: srgb(0x37373A),
            accent: srgb(0x34C15A),
            on_accent: srgb(0x06270F),
            hover: srgba(0xFFFFFF12),
            press: srgba(0xFFFFFF1F),
            field: srgba(0xFFFFFF14),
            panel: srgb(0x2C2C2F),
            shadow: srgba(0x00000073),
            danger: srgb(0xFF6961),
            swipe_delete: srgb(0xFF3B30),
            swipe_neutral: srgb(0x8E8E93),
            swipe_recover: srgb(0x007AFF),
            on_color: srgb(0xFFFFFF),
        }
    } else {
        Theme {
            dark,
            bg: srgb(0xFFFFFF),
            sidebar: srgb(0xF5F5F7),
            header: srgb(0xFBFBFC),
            text: srgb(0x1D1D1F),
            muted: srgb(0x6E6E73),
            secondary: srgba(0x1D1D1F9F),
            faint: srgb(0x98989D),
            line: srgba(0x00002614),
            edge: srgb(0xE1E1E5),
            accent: srgb(0x1F9D4D),
            on_accent: srgb(0xFFFFFF),
            hover: srgba(0x0000000D),
            press: srgba(0x0000001A),
            field: srgba(0x0000000D),
            panel: srgb(0xFFFFFF),
            shadow: srgba(0x00000026),
            danger: srgb(0xD70015),
            swipe_delete: srgb(0xFF3B30),
            swipe_neutral: srgb(0x8E8E93),
            swipe_recover: srgb(0x007AFF),
            on_color: srgb(0xFFFFFF),
        }
    }
}

impl Theme {
    pub fn fill(&self, t: Tint) -> Color {
        if let Some(rgb) = t.fixed() {
            return srgb(rgb);
        }
        // Each of `Tint::ALL`, pale to deep. A shade has one lightness across colours, so
        // default text reads on every one, except that yellow sits a little lighter: a yellow
        // as dark as the others turns mustard.
        #[rustfmt::skip]
        const LIGHT: [[u32; 4]; 9] = [
            [0xF6F6F8, 0xE6E6EA, 0xCDCDD6, 0xB0B0BD], // Gray
            [0xFEF4F3, 0xFFDDDB, 0xFFB9B6, 0xFF8987], // Red
            [0xFEF7F2, 0xFFE1D0, 0xFFC09A, 0xFF934A], // Orange
            [0xFFF9E2, 0xFFECB3, 0xFFD86C, 0xF8C20D], // Yellow
            [0xEFFAF1, 0xD0F0D5, 0x9FE0AC, 0x5FCC7C], // Green
            [0xECFAFA, 0xC5F0EF, 0x84E0DF, 0x07CACA], // Teal
            [0xF2F7FE, 0xD7E8FE, 0xADD1FE, 0x7AB4FE], // Blue
            [0xF8F5FF, 0xE9E1FF, 0xD4C2FF, 0xBC9CFF], // Purple
            [0xFFF3F8, 0xFFDBEA, 0xFFB4D7, 0xFB83BF], // Pink
        ];
        #[rustfmt::skip]
        const DARK: [[u32; 4]; 9] = [
            [0x202021, 0x323235, 0x48484E, 0x61616A], // Gray
            [0x271E1D, 0x472928, 0x6D3635, 0x984343], // Red
            [0x261F1A, 0x452C1D, 0x6A3B1D, 0x934C17], // Orange
            [0x29210D, 0x443203, 0x614700, 0x825E00], // Yellow
            [0x1C221D, 0x233927, 0x285433, 0x2A733F], // Green
            [0x1A2222, 0x193939, 0x065454, 0x047070], // Teal
            [0x1C2128, 0x233449, 0x2A4A73, 0x3063A1], // Blue
            [0x211F27, 0x362E47, 0x4E3F6E, 0x6A519A], // Purple
            [0x261E21, 0x442936, 0x68364F, 0x90436B], // Pink
        ];
        let (color, shade) = t.place().expect("a palette entry");
        let shades = if self.dark { &DARK } else { &LIGHT };
        srgb(shades[color as usize][shade as usize])
    }

    /// Text of no chosen colour, on a cell's fill. A fixed fill can be dark in light mode or the
    /// reverse, so its text is whichever of black and white stands out more.
    pub fn text_on(&self, fill: Option<Tint>) -> Color {
        let Some(rgb) = fill.and_then(Tint::fixed) else {
            return self.text;
        };
        let part = |shift: u32| {
            let c = f64::from(rgb >> shift & 0xFF) / 255.0;
            if c <= 0.040_45 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let light = 0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0);
        // Where both have the same WCAG contrast.
        srgb(if light > 0.205 { 0x1D_1D1F } else { 0xFF_FFFF })
    }

    pub fn ink(&self, t: Tint) -> Color {
        if let Some(rgb) = t.fixed() {
            return srgb(rgb);
        }
        srgb(match (t, self.dark) {
            (Tint::Gray, false) => 0x75757A,
            (Tint::Red, false) => 0xD0021B,
            (Tint::Orange, false) => 0xC04C00,
            (Tint::Yellow, false) => 0x8F6B00,
            (Tint::Green, false) => 0x1B8040,
            (Tint::Teal, false) => 0x0B7A84,
            (Tint::Blue, false) => 0x0A62D0,
            (Tint::Purple, false) => 0x7D3FC2,
            (Tint::Pink, false) => 0xC4276B,
            (Tint::Gray, true) => 0x9A9AA0,
            (Tint::Red, true) => 0xFF7B74,
            (Tint::Orange, true) => 0xFFA24D,
            (Tint::Yellow, true) => 0xF7CE46,
            (Tint::Green, true) => 0x4CD673,
            (Tint::Teal, true) => 0x5CD5DE,
            (Tint::Blue, true) => 0x6CAEFF,
            (Tint::Purple, true) => 0xC79BFF,
            (Tint::Pink, true) => 0xFF86B5,
            (Tint::Shade { color, .. }, _) => return self.ink(Tint::ALL[color as usize]),
            (Tint::Black | Tint::White | Tint::Tailwind { .. }, _) => unreachable!("fixed"),
        })
    }

    /// The outline of the nth reference in a formula being edited.
    pub fn reference(&self, n: usize) -> Color {
        const CYCLE: [Tint; 6] = [
            Tint::Blue,
            Tint::Orange,
            Tint::Purple,
            Tint::Pink,
            Tint::Teal,
            Tint::Red,
        ];
        self.ink(CYCLE[n % CYCLE.len()])
    }
}

/// A size and weight, in the places `font(13.0, 400.0)` is written.
#[derive(Clone, Copy, Debug)]
pub struct FontSpec {
    pub size: f32,
    pub weight: f32,
    pub italic: bool,
    pub tnum: bool,
}

pub const fn font(size: f32, weight: f32) -> FontSpec {
    FontSpec {
        size,
        weight,
        italic: false,
        tnum: false,
    }
}

/// Cell text. Digits share one width so columns of numbers line up.
pub const fn cell_font(bold: bool, italic: bool) -> FontSpec {
    FontSpec {
        size: 13.0,
        weight: if bold { 600.0 } else { 400.0 },
        italic,
        tnum: true,
    }
}

/// Applies a [`FontSpec`] to any GPUI element.
pub trait FontExt: Styled + Sized {
    fn font_spec(self, f: FontSpec) -> Self {
        let mut e = self
            .text_size(px(f.size))
            .font_weight(FontWeight(f.weight))
            .font_family(".SystemUIFont");
        if f.italic {
            e = e.italic();
        }
        if f.tnum {
            e = e.font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
        }
        e
    }
}

impl<E: Styled> FontExt for E {}

/// Roughly how wide `s` draws in [`cell_font`]: enough to tell whether it fits its cell.
pub fn text_width(s: &str, bold: bool) -> f32 {
    let em: f32 = s
        .chars()
        .map(|c| match c {
            'i' | 'j' | 'l' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.29,
            ' ' | 'f' | 't' | 'r' | 'I' | '(' | ')' | '-' | '/' => 0.38,
            'm' | 'w' | 'M' | 'W' | '%' => 0.92,
            '0'..='9' | '$' | '#' | '+' | '=' => 0.64,
            'A'..='Z' => 0.70,
            c if c.is_ascii() => 0.59,
            _ => 1.0,
        })
        .sum();
    em * 13.0 * if bold { 1.04 } else { 1.0 }
}

/// Breaks `text` into lines no wider than `width`, wrapping between words and between wide
/// characters (CJK), and breaking a word longer than a line by character. Newlines stay.
pub fn wrapped(text: &str, width: f32, bold: bool) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        if para.is_empty() {
            out.push(String::new());
            continue;
        }
        // Words, runs of spaces, and single wide characters, each a thing that moves to the next
        // line whole when it doesn't fit.
        let mut tokens: Vec<String> = Vec::new();
        let mut word = String::new();
        for ch in para.chars() {
            if ch.is_ascii() && !ch.is_whitespace() {
                word.push(ch);
            } else {
                if !word.is_empty() {
                    tokens.push(std::mem::take(&mut word));
                }
                tokens.push(ch.to_string());
            }
        }
        if !word.is_empty() {
            tokens.push(word);
        }
        let mut line = String::new();
        let mut line_w = 0.0f32;
        for tok in tokens {
            let tw = text_width(&tok, bold);
            if line.is_empty() && tw > width {
                // Longer than a whole line on its own: break it by character.
                for ch in tok.chars() {
                    let cw = text_width(&ch.to_string(), bold);
                    if !line.is_empty() && line_w + cw > width {
                        out.push(std::mem::take(&mut line));
                        line_w = 0.0;
                    }
                    line.push(ch);
                    line_w += cw;
                }
                continue;
            }
            if !line.is_empty() && line_w + tw > width {
                out.push(line.trim_end().to_string());
                line.clear();
                line_w = 0.0;
                if tok == " " || tok == "\t" {
                    continue;
                }
            }
            line.push_str(&tok);
            line_w += tw;
        }
        out.push(line.trim_end().to_string());
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// One of the window's icons, drawn from inline SVG.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct Icon {
    pub name: &'static str,
    pub svg: &'static str,
}

macro_rules! icons {
    ($($name:ident $body:literal;)*) => {
        $(
        #[allow(dead_code)]
        pub static $name: Icon = Icon {
            name: stringify!($name),
            svg: concat!(
                r#"<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</svg>"
            ),
        };)*
        #[allow(dead_code)]
        pub static ALL: &[Icon] = &[$($name),*];
    };
}

pub mod icons {
    use super::Icon;
    icons! {
        SIDEBAR r#"<rect x="2.5" y="4" width="15" height="12" rx="2.5"/><path d="M7.75 4v12"/>"#;
        COMPOSE r#"<path d="M16.5 10.5v4a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2h4"/><path d="M8.5 11.5l.5-2.5 6.6-6.6 2 2L11 11z"/>"#;
        SEARCH r#"<circle cx="8.75" cy="8.75" r="5"/><path d="M12.5 12.5l4 4"/>"#;
        DOWNLOAD r#"<circle cx="10" cy="10" r="7"/><path d="M10 6.5v7M7 10.5l3 3 3-3"/>"#;
        BOLD r#"<path stroke-width="2" d="M6.25 4h4.5a3 3 0 0 1 0 6h-4.5zM6.25 10h5.25a3 3 0 0 1 0 6H6.25z"/>"#;
        ITALIC r#"<path d="M8.5 4h6M5.5 16h6M11.5 4l-3 12"/>"#;
        LEFT r#"<path d="M3.5 5h13M3.5 10h8M3.5 15h11"/>"#;
        CENTER r#"<path d="M3.5 5h13M6 10h8M4.5 15h11"/>"#;
        RIGHT r#"<path d="M3.5 5h13M8.5 10h8M5.5 15h11"/>"#;
        SUM r#"<path d="M14.5 6V4h-9l5 6-5 6h9v-2"/>"#;
        MORE r#"<circle cx="10" cy="10" r="7"/><path stroke-width="1.8" d="M6.9 10h.01M10 10h.01M13.1 10h.01"/>"#;
        CHEVRON r#"<path d="M6.5 8.25L10 11.75l3.5-3.5"/>"#;
        LETTER r#"<path d="M5.5 12.5L10 2.5l4.5 10M7 9.25h6"/>"#;
        BUCKET r#"<path d="M9 3.5l6.5 6.5-5.4 5.4a1.5 1.5 0 0 1-2.1 0l-4.4-4.4a1.5 1.5 0 0 1 0-2.1zM3.4 10h12M7 1.75L9 3.5"/><path d="M17.25 13.25s1.25 1.5 1.25 2.4a1.25 1.25 0 0 1-2.5 0c0-.9 1.25-2.4 1.25-2.4z"/>"#;
        TRASH r#"<path d="M3.5 5.5h13M7.5 5.5V4.5a2 2 0 0 1 2-2h1a2 2 0 0 1 2 2v1M5 5.5l.75 9.6a1.5 1.5 0 0 0 1.5 1.4h5.5a1.5 1.5 0 0 0 1.5-1.4L15 5.5M8 8.5v5M10 8.5v5M12 8.5v5"/>"#;
        COPY r#"<rect x="7" y="7" width="9.5" height="9.5" rx="2"/><path d="M4.75 13A1.75 1.75 0 0 1 3.5 11.25V5.5a2 2 0 0 1 2-2h5.75A1.75 1.75 0 0 1 13 4.75"/>"#;
        CLOUD r#"<path d="M6 15.5a3.75 3.75 0 0 1-.6-7.45 4.75 4.75 0 0 1 9.2.95 3.3 3.3 0 0 1-.35 6.5z"/>"#;
        LAPTOP r#"<rect x="4" y="4.5" width="12" height="8.5" rx="1.5"/><path d="M2.5 15.5h15"/>"#;
        SPARK r#"<path d="M8.5 3.5c.6 4 1.9 5.3 5.9 5.9-4 .6-5.3 1.9-5.9 5.9-.6-4-1.9-5.3-5.9-5.9 4-.6 5.3-1.9 5.9-5.9zM15.5 13v4M13.5 15h4"/>"#;
        CLOSE r#"<path d="M6 6l8 8M14 6l-8 8"/>"#;
        CHECK r#"<path d="M4.5 10.5l3.5 3.5 7.5-8"/>"#;
        RECOVER r#"<path d="M4.5 8.5h7.25a4 4 0 0 1 0 8H8M7.5 5.25L4.25 8.5l3.25 3.25"/>"#;
        ZOOM_IN r#"<circle cx="8.75" cy="8.75" r="5"/><path d="M12.5 12.5l4 4M6.5 8.75h4.5M8.75 6.5v4.5"/>"#;
        ZOOM_OUT r#"<circle cx="8.75" cy="8.75" r="5"/><path d="M12.5 12.5l4 4M6.5 8.75h4.5"/>"#;
        FIT_PAGE r#"<path d="M7 3.5H5A1.5 1.5 0 0 0 3.5 5v2M13 3.5h2A1.5 1.5 0 0 1 16.5 5v2M7 16.5H5A1.5 1.5 0 0 1 3.5 15v-2M13 16.5h2a1.5 1.5 0 0 0 1.5-1.5v-2"/>"#;
        ONE_TO_ONE r#"<rect x="2.5" y="4.5" width="15" height="11" rx="2"/><path d="M6.4 8.4l1.3-.7v4.6M12.3 8.4l1.3-.7v4.6"/>"#;
        ROTATE r#"<path d="M16.67 7.5V5.83a1.67 1.67 0 0 0-1.67-1.67h-5M12.5 1.67L10 4.17l2.5 2.5M16.67 10.83v4.17a1.67 1.67 0 0 1-1.67 1.67H5a1.67 1.67 0 0 1-1.67-1.67V5.83A1.67 1.67 0 0 1 5 4.17h1.67"/>"#;
        SPINNER r#"<path d="M10 3.5a6.5 6.5 0 1 0 6.5 6.5"/>"#;
        CLIP_TEXT r#"<path d="M3.5 5.5h13M3.5 14.5h13M3.5 10h6"/><circle cx="12.4" cy="10" r=".7" fill="currentColor"/><circle cx="14.8" cy="10" r=".7" fill="currentColor"/><circle cx="17.2" cy="10" r=".7" fill="currentColor"/>"#;
        WRAP_TEXT r#"<path d="M3.5 5h13M3.5 9.5h9.5a2.5 2.5 0 0 1 0 5H6.5M8.5 12.5L6.5 14.5l2 2M3.5 17h1"/>"#;
    }

    /// The toolbar's two colour swatches: the same paths as [`LETTER`] and [`BUCKET`], with
    /// viewBoxes cropped to the drawn ink, so each glyph sits tight above its colour bar and at
    /// the same visual weight as the rest of the toolbar's icons.
    pub static SWATCH_TEXT: Icon = Icon {
        name: "SWATCH_TEXT",
        svg: r#"<svg viewBox="4.5 1.5 11 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 12.5L10 2.5l4.5 10M7 9.25h6"/></svg>"#,
    };
    pub static SWATCH_FILL: Icon = Icon {
        name: "SWATCH_FILL",
        svg: r#"<svg viewBox="2.4 0.9 16.8 17.2" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M9 3.5l6.5 6.5-5.4 5.4a1.5 1.5 0 0 1-2.1 0l-4.4-4.4a1.5 1.5 0 0 1 0-2.1zM3.4 10h12M7 1.75L9 3.5"/><path d="M17.25 13.25s1.25 1.5 1.25 2.4a1.25 1.25 0 0 1-2.5 0c0-.9 1.25-2.4 1.25-2.4z"/></svg>"#,
    };
    #[allow(dead_code)]
    pub static SWATCHES: &[Icon] = &[SWATCH_TEXT, SWATCH_FILL];
}

#[cfg(test)]
mod wrap_tests {
    use super::wrapped;

    #[test]
    fn text_wraps_at_spaces_and_wide_characters() {
        // A narrow column keeps whole words when they fit.
        let lines = wrapped("hello big world", 70.0, false);
        assert_eq!(lines.join("|"), "hello big|world");
        // A word longer than the column breaks by character instead of vanishing.
        let hard = wrapped("abcdefghijklmnopqrstuvwxyz", 60.0, false);
        assert!(hard.len() > 1);
        assert_eq!(hard.concat(), "abcdefghijklmnopqrstuvwxyz");
        // Chinese has no spaces: each character can end a line.
        let cjk = wrapped("这是一个很长的中文句子", 60.0, false);
        assert!(cjk.len() > 1);
        assert_eq!(cjk.concat(), "这是一个很长的中文句子");
        // Line breaks the person typed stay.
        assert_eq!(wrapped("one\ntwo", 500.0, false), vec!["one", "two"]);
        assert_eq!(wrapped("", 100.0, false), vec![""]);
    }
}

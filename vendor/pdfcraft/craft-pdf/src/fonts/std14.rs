//! Standard-14 font metrics (ISO 32000-2 Annex D; the Adobe Core14 AFM metrics), as advance
//! widths in glyph space — thousandths of an em.
//!
//! A PDF may name any of the fourteen standard fonts without embedding a program, and the viewer
//! has to supply the metrics. These are those metrics, exactly, replacing the character-class
//! estimate that generated appearances used before: that estimate had Times at 0.9 x Helvetica,
//! which makes a capital A 600 where the specification says 722.
//!
//! **Generated.** The tables are data, not typefaces, and are the item AGENTS.md §1.1 permits as
//! Adobe-authored non-visual technical data; `ATTRIBUTION.toml` carries the entry with
//! `adobe_data = true`. Each row is indexed by character **code**, not by Unicode: the twelve text
//! fonts are indexed by WinAnsiEncoding, which is what PdfCraft writes into the appearance streams
//! it generates, and Symbol and ZapfDingbats by their own built-in encodings. A zero means the
//! encoding leaves that code undefined.

/// One of the fourteen standard fonts (ISO 32000-2 §9.6.2.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Std14 {
    Helvetica,
    HelveticaBold,
    HelveticaOblique,
    HelveticaBoldOblique,
    TimesRoman,
    TimesBold,
    TimesItalic,
    TimesBoldItalic,
    Courier,
    CourierBold,
    CourierOblique,
    CourierBoldOblique,
    Symbol,
    ZapfDingbats,
}

/// How [`Std14::recognise`] matched a `/BaseFont` name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    /// A standard-14 face or a well-known alias of one (Arial for Helvetica, CourierNew for
    /// Courier). The document is asking for this face.
    Alias,
    /// Only a family hint matched -- "Serif", "Roman" or "Mono" in an otherwise unknown name.
    /// The face is a guess from the name, not the one the document asked for.
    FamilyHint,
}

impl Std14 {
    /// The font a `/BaseFont` name selects, by the spec's names and the common aliases viewers
    /// accept (`Arial` for `Helvetica`, `TimesNewRoman` for `Times`, `CourierNew` for `Courier`).
    /// A subset prefix such as `ABCDEF+Helvetica` is ignored.
    pub fn from_base_font(base: &str) -> Option<Self> {
        Self::recognise(base).map(|(face, _)| face)
    }

    /// [`Std14::from_base_font`], also saying *how* the name matched.
    ///
    /// Reporting needs the difference. "Arial" really is a request for Helvetica, but
    /// "SomeHouseSerif" is a house font whose name merely contains "Serif"; choosing Times for it
    /// is a reasonable guess from the name, not the face the document asked for, and a substitution
    /// report that called it a standard-14 name would be telling the reader something untrue.
    pub fn recognise(base: &str) -> Option<(Self, Match)> {
        let base = base.rsplit('+').next().unwrap_or(base);
        let flat: String = base.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect();
        let has = |w: &str| flat.contains(w);
        let (bold, italic) = (has("bold"), has("italic") || has("oblique"));
        // Two bools index a four-element array, so the subscript is provably 0..=3.
        let styled = |faces: [Self; 4]| faces[usize::from(bold) | usize::from(italic) << 1];
        let courier = || styled([Self::Courier, Self::CourierBold, Self::CourierOblique, Self::CourierBoldOblique]);
        let times = || styled([Self::TimesRoman, Self::TimesBold, Self::TimesItalic, Self::TimesBoldItalic]);
        if has("symbol") {
            return Some((Self::Symbol, Match::Alias));
        }
        if has("zapf") || has("dingbat") {
            return Some((Self::ZapfDingbats, Match::Alias));
        }
        if has("courier") {
            return Some((courier(), Match::Alias));
        }
        if has("mono") {
            return Some((courier(), Match::FamilyHint));
        }
        if has("times") {
            return Some((times(), Match::Alias));
        }
        if (has("serif") && !has("sans")) || has("roman") {
            return Some((times(), Match::FamilyHint));
        }
        if has("helvetica") || has("arial") {
            return Some((styled([Self::Helvetica, Self::HelveticaBold, Self::HelveticaOblique, Self::HelveticaBoldOblique]), Match::Alias));
        }
        None
    }

    /// The advance of one character `code`, in thousandths of an em. Zero where the font's
    /// encoding leaves the code undefined.
    pub fn width(self, code: u8) -> f64 {
        f64::from(super::std14_metrics::WIDTHS[self as usize][code as usize])
    }

    /// The advance of `code` at `size` points.
    pub fn advance(self, code: u8, size: f64) -> f64 {
        self.width(code) * size / 1000.0
    }

    /// The advance of `text` at `size` points, encoded as the twelve text fonts are written:
    /// WinAnsiEncoding, with characters it cannot represent replaced as `win_ansi` replaces them.
    ///
    /// Symbol and ZapfDingbats have their own built-in encodings and are not WinAnsi, so this
    /// measures them as if they were; pass codes to [`Std14::width`] for those.
    pub fn text_width(self, text: &str, size: f64) -> f64 {
        super::win_ansi(text).iter().map(|&c| self.width(c)).sum::<f64>() * size / 1000.0
    }

    /// Courier is the only fixed-pitch family of the fourteen.
    pub fn is_fixed_pitch(self) -> bool {
        matches!(self, Self::Courier | Self::CourierBold | Self::CourierOblique | Self::CourierBoldOblique)
    }

    /// The `/BaseFont` name for this font, as it is written into a PDF.
    pub fn base_font(self) -> &'static str {
        super::std14_metrics::BASE_FONTS[self as usize]
    }
}


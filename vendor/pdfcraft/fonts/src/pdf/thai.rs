//! Recover a narrowly identified legacy Thai exporter map, not arbitrary missing Unicode.
//!
//! Some THSarabunPSK Identity-H subsets retain original glyph IDs but write Latin/control
//! destinations for Thai in ToUnicode (including an accidental 00ff..01ff range). The intact
//! Thai anchors identify the original nominal Thai order. Only that complete fingerprint is
//! accepted, and then only when every glyph the subset kept advances as its assumed character
//! does (a mark takes none); correct maps and unrelated fonts are never changed. No font
//! artwork is bundled.

use super::{Dict, Document, Metrics, Reads, dict, identity_h, only_char, unicode_map};
use pdfcraft_cos::{DecodeBudget, Object};
use std::collections::BTreeMap;

/// Recover the nominal Thai codes and the presentation marks of this damaged legacy export.
/// The caller must record the repair, and attach the map to a copy of the page's font.
pub fn recovered_thai_map(doc: &Document, font: &Dict) -> Option<Vec<(u16, char)>> {
    use skrifa::{MetadataProvider as _, raw::TableProvider as _};
    let base = String::from_utf8_lossy(font.name(b"BaseFont")?);
    let family = base.rsplit('+').next()?;
    if !matches!(family, "THSarabunPSK" | "THSarabunPSK-Bold" | "THSarabunPSK-Italic" | "THSarabunPSK-BoldItalic")
        || font.name(b"Subtype") != Some(b"Type0")
        || !identity_h(doc, font)
    {
        return None;
    }
    let desc = dict(doc, font.get(b"DescendantFonts").and_then(|a| doc.resolve(a).as_array().and_then(|a| a.first()).cloned()).as_ref())?;
    // A map given by reference is the name it refers to. A missing one is taken as Identity, the
    // default of PDF 1.x (ISO 32000-1), as `composite_glyph_maps` and the renderer take it; PDF 2.0
    // gives it no default and requires it with a `/FontFile2`.
    if desc.get(b"CIDToGIDMap").is_some_and(|m| doc.resolve(m).as_name() != Some(b"Identity".as_slice())) {
        return None;
    }
    let map = unicode_map(doc, font, true, &mut Reads::new(doc, &mut DecodeBudget::new(usize::MAX, 0)));
    // Five separated consonants and three contextual marks must agree, together with the
    // corrupt destinations and corrupt range. This is deliberately stricter than font-name
    // detection: a renamed/subsetted font with different glyph order must not be guessed.
    let fingerprint = [
        (217, '\u{0e04}'),
        (226, '\u{0e0d}'),
        (250, '\u{0e25}'),
        (256, '\u{0e2b}'),
        (258, '\u{0e2d}'),
        (356, '\u{0e4c}'),
        (358, '\u{0e31}'),
        (360, '\u{0e47}'),
        (214, '\u{000f}'),
        (240, ')'),
        (248, '#'),
        (261, '>'),
        (263, '@'),
        (265, '>'),
        (273, 'N'),
        (352, 'N'),
        (353, 'O'),
    ];
    let matches = |pairs: &[(u32, char)], last: u16| {
        pairs.iter().all(|&(code, ch)| map.text(code).is_some_and(|t| t.chars().eq([ch])))
            && map.ranges.iter().any(|r| r.lo == 255 && r.hi == 511 && r.units.as_ref() == [last])
    };
    // The same exporter emitted three distinct subset maps. Each must match its entire
    // intact-anchor and corrupt-destination fingerprint, including the oversized range.
    let body = matches(&fingerprint, 0x32);
    let attachment = matches(
        &[
            (217, '\u{0e04}'),
            (256, '\u{0e2b}'),
            (258, '\u{0e2d}'),
            (297, '\u{0e58}'),
            (347, '\u{0e48}'),
            (356, '\u{0e4c}'),
            (358, '\u{0e31}'),
            (360, '\u{0e47}'),
            (214, '\u{000f}'),
            (226, '\u{000f}'),
            (240, '\u{0027}'),
            (248, '/'),
            (250, '1'),
            (265, 'B'),
            (273, 'N'),
            (352, 'N'),
            (353, 'O'),
        ],
        0x32,
    );
    let bold = matches(
        &[
            (217, '\u{0e04}'),
            (226, '\u{0e0d}'),
            (232, '\u{0e13}'),
            (234, '\u{0e15}'),
            (236, '\u{0e17}'),
            (243, '\u{0e1e}'),
            (250, '\u{0e25}'),
            (256, '\u{0e2b}'),
            (258, '\u{0e2d}'),
            (356, '\u{0e4c}'),
            (214, '\u{000f}'),
            (240, '!'),
            (248, '1'),
            (263, '@'),
            (273, 'N'),
            (352, 'N'),
            (353, 'O'),
        ],
        0x30,
    );
    if !(body || attachment || bold) {
        return None;
    }
    let nominal = (214u16..=298).filter_map(|gid| {
        let unicode = u32::from(gid) + if gid <= 271 { 0xd2b } else { 0xd2f };
        char::from_u32(unicode).map(|ch| (gid, ch))
    });
    // Contextual marks have the same character as the nominal mark, with a moved outline.
    let contextual = [
        (343, '\u{0e34}'),
        (344, '\u{0e35}'),
        (347, '\u{0e48}'),
        (351, '\u{0e4c}'),
        (352, '\u{0e48}'),
        (353, '\u{0e49}'),
        (356, '\u{0e4c}'),
        (358, '\u{0e31}'),
        (360, '\u{0e47}'),
    ];
    // The anchors identify the exporter; the font program confirms each glyph's advance class
    // (not its identity, which nothing in such a subset records). Every glyph the
    // subset kept must advance as the character it is given (a vowel or tone mark set on its
    // base takes no advance, every other character does), else the order differs somewhere and
    // nothing is mapped. A glyph the subset dropped is left unmapped: no code can draw it, and
    // its advance is the subsetter's filler, not the glyph's.
    let program = embedded_truetype(doc, &desc)?;
    let face = skrifa::FontRef::new(&program).ok()?;
    let loca = face.loca(None).ok()?;
    let advances = face.glyph_metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default());
    let mut out = Vec::new();
    for (gid, ch) in nominal.chain(contextual) {
        let at = usize::from(gid);
        if loca.get_raw(at).zip(loca.get_raw(at + 1)).is_none_or(|(start, end)| end <= start) {
            continue;
        }
        if advances.advance_width(skrifa::GlyphId::new(u32::from(gid))).is_none_or(|w| (w == 0.0) != is_thai_mark(ch)) {
            return None;
        }
        out.push((gid, ch));
    }
    Some(out)
}

/// The character each legacy Windows Thai presentation form U+F700 + index stands for: ฐ and ญ
/// without descenders, and the vowels and tone marks moved left, lower or both (the PUA
/// assignments of <https://linux.thai.net/~thep/th-otf/shaping.html>).
const PUA_BASES: [char; 27] = ['ฐ', 'ิ', 'ี', 'ึ', 'ื', '่', '้', '๊', '๋', '์', '่', '้', '๊', '๋', '์', 'ญ', 'ั', 'ํ', '็', '่', '้', '๊', '๋', '์', 'ุ', 'ู', 'ฺ'];

/// Whether a Thai character is a vowel or tone mark set above or below its base, with no advance
/// of its own (U+0E31, U+0E34–U+0E3A, U+0E47–U+0E4E). Sara Am and the other vowels advance.
fn is_thai_mark(ch: char) -> bool {
    matches!(u32::from(ch), 0x0e31 | 0x0e34..=0x0e3a | 0x0e47..=0x0e4e)
}

/// The glyph a legacy THSarabunPSK program draws Thai character `ch` with: U+0E01–U+0E3A are
/// glyphs 214–271 and U+0E3F–U+0E5B glyphs 272–298 (the order `recovered_thai_map` assumes).
fn legacy_glyph(ch: u32) -> Option<u32> {
    match ch {
        0x0e01..=0x0e3a => ch.checked_sub(0xd2b),
        0x0e3f..=0x0e5b => ch.checked_sub(0xd2f),
        _ => None,
    }
}

/// The TrueType program (`/FontFile2`) of a CIDFont, decoded within the editor's size cap.
fn embedded_truetype(doc: &Document, descendant: &Dict) -> Option<Vec<u8>> {
    let descriptor = dict(doc, descendant.get(b"FontDescriptor"))?;
    let program = doc.resolve(descriptor.get(b"FontFile2")?);
    let Object::Stream(program) = program.as_ref() else { return None };
    DecodeBudget::new(super::MAX_SFNT, 0).decode_with_damage(doc, program, super::MAX_SFNT).ok().map(|(data, _)| data)
}

/// Source glyph positions and the original PDF character codes that draw them. Empty codes
/// represent whitespace advances: no glyph is added to the font or substituted for a space.
pub struct ExistingThaiRun {
    pub shaped: crate::source_shaping::ShapedRun,
    pub codes: Vec<Vec<u8>>,
}

/// Unicode-to-glyph and glyph-to-PDF-code maps for a two-byte Identity-H TrueType font.
/// Used by the editor-only cmap adapter and by direct source-font shaping.
pub(super) fn composite_glyph_maps(
    doc: &Document,
    font: &Dict,
    bytes: &[u8],
    metrics: &Metrics,
    budget: &mut DecodeBudget,
) -> Option<(BTreeMap<u32, u32>, BTreeMap<u32, u16>)> {
    use skrifa::{MetadataProvider as _, raw::TableProvider as _};
    if !identity_h(doc, font) {
        return None;
    }
    let descendant = dict(doc, font.get(b"DescendantFonts").and_then(|a| doc.resolve(a).as_array().and_then(|a| a.first()).cloned()).as_ref())?;
    let cid_map = match descendant.get(b"CIDToGIDMap").map(|m| doc.resolve(m)).as_deref() {
        None => None,
        Some(Object::Name(n)) if n == b"Identity" => None,
        // Read as the font's other streams are, a map behind several filters too.
        Some(Object::Stream(s)) => Some(Reads::new(doc, budget).decode(s, super::MAX_CID_TO_GID)?),
        _ => return None,
    };
    let face = skrifa::FontRef::new(bytes).ok()?;
    let loca = face.loca(None).ok()?;
    let advances = face.glyph_metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default());
    let outlined = |gid: u32| loca.get_raw(gid as usize).zip(loca.get_raw(gid as usize + 1)).is_some_and(|(a, b)| b > a);
    let glyph_of = |cid: u16| -> Option<u32> {
        match &cid_map {
            None => Some(u32::from(cid)),
            Some(map) => {
                let at = usize::from(cid).checked_mul(2)?;
                Some(u32::from(u16::from_be_bytes(map.get(at..at + 2)?.try_into().ok()?)))
            }
        }
    };
    let mut unicode = BTreeMap::new();
    let mut codes = BTreeMap::new();
    for code in 0..=u16::MAX {
        let Some(gid) = glyph_of(code) else { continue };
        if gid == 0 || gid as usize >= loca.len().saturating_sub(1) {
            continue;
        }
        let text = metrics.text_of(u32::from(code));
        let ch = text.as_deref().and_then(only_char);
        let space = ch == Some(' ') && advances.advance_width(skrifa::GlyphId::new(gid)).is_some_and(|w| w > 0.0);
        if !outlined(gid) && !space {
            continue;
        }
        codes.entry(gid).or_insert(code);
        if let Some(ch) = ch.filter(|c| !c.is_control()) {
            unicode.entry(u32::from(ch)).and_modify(|old: &mut u32| *old = (*old).min(gid)).or_insert(gid);
        }
    }
    // The verified THSarabunPSK glyph order is retained by these PDF subsets. Restore the
    // Windows Thai PUA alternates for HarfRust's legacy shaper, only where outlines survive.
    // See https://linux.thai.net/~thep/th-otf/shaping.html (legacy PUA assignments).
    let family = metrics.base_font.rsplit('+').next().unwrap_or(&metrics.base_font);
    let alternate_meanings = metrics.text_of(352).is_some_and(|t| t == "่") && metrics.text_of(353).is_some_and(|t| t == "้");
    // Each alternate the subset kept must advance as its form does: U+F700 and U+F70F are ฐ and
    // ญ without their descenders, the rest marks with no advance of their own. Any that doesn't
    // means another glyph order, and then none is used: the wrong mark would draw silently.
    let kept: Vec<(usize, u32)> = (342u32..=368).enumerate().filter(|&(_, gid)| outlined(gid)).collect();
    let in_order =
        kept.iter().all(|&(index, gid)| advances.advance_width(skrifa::GlyphId::new(gid)).is_some_and(|w| (w > 0.0) == matches!(index, 0 | 15)));
    // Where the PDF says what an alternate's code is (an intact ToUnicode gives the character it
    // stands for), it must be that alternate's base character: two alternates of the same kind
    // in another order pass the advance check, but not this one.
    let code_of = |gid: u32| match &cid_map {
        None => u16::try_from(gid).ok(),
        Some(_) => codes.get(&gid).copied(),
    };
    let meanings_agree = kept.iter().all(|&(index, gid)| {
        let stated = code_of(gid).and_then(|code| metrics.text_of(u32::from(code))).and_then(|t| only_char(&t));
        stated.filter(|c| matches!(u32::from(*c), 0x0e01..=0x0e5b)).is_none_or(|c| PUA_BASES.get(index) == Some(&c))
    });
    if family.starts_with("THSarabunPSK")
        && unicode.get(&0x0e01) == Some(&214)
        && unicode.get(&0x0e2d) == Some(&258)
        && (alternate_meanings || unicode.contains_key(&0xf70a))
        && in_order
        && meanings_agree
    {
        for (index, gid) in kept {
            let code = match &cid_map {
                None => u16::try_from(gid).ok(),
                Some(_) => codes.get(&gid).copied(),
            };
            if let Some(code) = code {
                unicode.insert(0xf700 + index as u32, gid);
                codes.entry(gid).or_insert(code);
            }
        }
    }
    Some((unicode, codes))
}

/// Shape Thai in a THSarabunPSK source font's own outlines and return codes for that same font.
/// No font program, family, weight or size is replaced. A program with OpenType Thai mark
/// positioning (a complete face loaded with Load font, say) is shaped by that layout; one
/// without it must be a verified legacy positional program, shaped with its nominal glyphs and
/// Windows PUA alternates. A subset missing a glyph the text needs is refused, so the caller can
/// try another subset of the same face or ask for its full font.
pub struct LegacyThaiFont {
    bytes: Vec<u8>,
    codes: BTreeMap<u32, u16>,
    space: f64,
    /// The program positions Thai marks itself (GPOS `mark`/`mkmk`).
    positioned: bool,
}

impl LegacyThaiFont {
    /// Read and verify the source font once for all wrapping/preview measurements. `None` for
    /// another family, a font with no Thai, and a program without Thai mark positioning whose
    /// Thai glyphs are not in the legacy order: the nominal and alternate marks this shaper
    /// assumes can't be trusted there, so it is shaped as an ordinary source font.
    ///
    /// Its streams, its metrics' too, are decoded against `budget`, which the caller shares
    /// between every font it reads: what they keep is the programs decoded and the editor cmaps
    /// added to them. Metrics read past it adapt nothing: the font is refused.
    pub fn from_pdf(doc: &Document, font: &Dict, space: f64, budget: &mut DecodeBudget) -> Result<Option<Self>, String> {
        let m = Metrics::from_dict_within(doc, font, budget);
        if !m.base_font.rsplit('+').next().unwrap_or(&m.base_font).starts_with("THSarabunPSK") {
            return Ok(None);
        }
        if m.past_allowance {
            return Err("the source Thai font's metrics are past the edit's allowance".into());
        }
        if !space.is_finite() || space < 0.0 {
            return Err("the source space width is invalid".into());
        }
        let mut bytes = super::embedded_sfnt_within(doc, font, budget).ok_or("the source Thai font has no readable glyph program")?;
        let positioned = crate::source_shaping::has_thai_layout(&bytes);
        let (unicode, codes) = composite_glyph_maps(doc, font, &bytes, &m, budget).ok_or("the Thai source glyph codes cannot be recovered safely")?;
        // A subset keeps only the glyphs its document used, so no particular letter or alternate
        // is required here: [`Self::shape`] refuses a text whose glyphs, or required alternates
        // ([`require_pua`]), the subset lacks. Without its own positioning, every Thai glyph it
        // does keep must be where the legacy order puts that character, or one of the PUA
        // alternates for a mark (or for ฐ and ญ without their descenders).
        let mut thai = unicode.range(0x0e01..=0x0e5b).peekable();
        if thai.peek().is_none() {
            return Ok(None);
        }
        let usable = positioned
            || thai.all(|(&ch, &gid)| {
                legacy_glyph(ch) == Some(gid)
                    || ((342..=368).contains(&gid) && (char::from_u32(ch).is_some_and(is_thai_mark) || matches!(ch, 0x0e0d | 0x0e10)))
            });
        if !usable {
            return Ok(None);
        }
        if !positioned {
            // Glyphs 342–368 are alternates moved for a context. Mapped as the nominal character
            // (its glyph dropped), one would be drawn out of place where the nominal form is
            // needed: the shaper reaches it only through its PUA form, and that text is refused.
            use skrifa::MetadataProvider as _;
            let alternate = |u: u32, g: skrifa::GlyphId| matches!(u, 0x0e01..=0x0e5b) && (342..=368).contains(&g.to_u32());
            let charmap = skrifa::FontRef::new(&bytes).map_err(|e| e.to_string())?.charmap();
            if charmap.mappings().any(|(u, g)| alternate(u, g)) {
                let nominal: BTreeMap<u32, u32> =
                    charmap.mappings().filter(|&(u, g)| g.to_u32() != 0 && !alternate(u, g)).take(65_537).map(|(u, g)| (u, g.to_u32())).collect();
                super::append_editor_cmap(&mut bytes, &nominal).ok_or("the Thai source glyph map cannot be rebuilt safely")?;
            }
        }
        Ok(Some(Self { bytes, codes, space, positioned }))
    }

    /// Shape into glyphs that are already in this exact source face.
    pub fn shape(&self, text: &str) -> Result<ExistingThaiRun, String> {
        use skrifa::MetadataProvider as _;
        if text.len() > 262_144 || text.contains(['\n', '\r']) {
            return Err("shape one bounded Thai source row at a time".into());
        }
        // Only the legacy shaper needs the PUA alternates; a positioned program moves its marks.
        if !self.positioned {
            let face = skrifa::FontRef::new(&self.bytes).map_err(|e| e.to_string())?;
            require_pua(&face.charmap(), text)?;
        }
        let mut shaped = crate::source_shaping::ShapedRun { glyphs: Vec::new(), advance: 0.0 };
        let mut codes = Vec::new();
        // Legacy PDF subsets often omit the space glyph. Keep its measured PDF advance as a
        // positioning gap, rather than drawing .notdef or changing to another font.
        for piece in text.split_inclusive(' ') {
            let word = piece.strip_suffix(' ').unwrap_or(piece);
            if !word.is_empty() {
                let run = if self.positioned {
                    crate::source_shaping::shape(&self.bytes, word)?
                } else {
                    crate::source_shaping::shape_legacy_thai(&self.bytes, word)?
                };
                for mut glyph in run.glyphs {
                    let code = self
                        .codes
                        .get(&glyph.id.to_u32())
                        .ok_or("the Thai subset lacks a required contextual glyph; load the complete original face")?;
                    glyph.position[0] += shaped.advance;
                    codes.push(code.to_be_bytes().to_vec());
                    shaped.glyphs.push(glyph);
                }
                shaped.advance += run.advance;
            }
            if piece.ends_with(' ') {
                shaped.glyphs.push(crate::source_shaping::ShapedGlyph {
                    id: skrifa::GlyphId::NOTDEF,
                    position: [shaped.advance, 0.0],
                    text: " ".into(),
                });
                codes.push(Vec::new());
                shaped.advance += self.space;
            }
            if shaped.glyphs.len() > 65_534 || !shaped.advance.is_finite() {
                return Err("Thai source row exceeds the shaping budget".into());
            }
        }
        Ok(ExistingThaiRun { shaped, codes })
    }
}

/// Verify every context-dependent PUA alternate before asking the legacy shaper to use it.
/// Otherwise a subset missing an alternate would silently draw the wrong high/left mark.
fn require_pua(cmap: &skrifa::charmap::Charmap<'_>, text: &str) -> Result<(), String> {
    let mut base = 0u32;
    let mut above = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let c = u32::from(ch);
        let ascender = matches!(base, 0xe1b | 0xe1d | 0xe1f);
        let pua = match c {
            0xe31 if ascender => Some(0xf710),
            0xe34..=0xe37 if ascender => Some(0xf701 + c - 0xe34),
            0xe47 if ascender => Some(0xf712),
            0xe4d if ascender => Some(0xf711),
            0xe48..=0xe4c => {
                let high = above || chars.peek().is_some_and(|c| *c == 'ำ');
                if ascender {
                    Some((if high { 0xf713 } else { 0xf705 }) + c - 0xe48)
                } else if !high {
                    Some(0xf70a + c - 0xe48)
                } else {
                    None
                }
            }
            0xe38..=0xe3a if matches!(base, 0xe0e | 0xe0f) => Some(0xf718 + c - 0xe38),
            0xe38..=0xe3a if base == 0xe0d => Some(0xf70f),
            0xe38..=0xe3a if base == 0xe10 => Some(0xf700),
            0xe33 if ascender => Some(0xf711),
            _ => None,
        };
        if pua.is_some_and(|p| char::from_u32(p).is_none_or(|c| cmap.map(c).is_none())) {
            return Err(format!(
                "the Thai subset lacks a required contextual mark for {ch} (U+{c:04X}); load the complete original face or explicitly select a replacement font"
            ));
        }
        if matches!(c, 0xe01..=0xe2e) {
            base = c;
            above = false;
        } else if matches!(c, 0xe31 | 0xe34..=0xe37 | 0xe47 | 0xe4d..=0xe4e) {
            above = true;
        } else if !matches!(c, 0xe38..=0xe3a | 0xe48..=0xe4c) {
            base = 0;
            above = false;
        }
    }
    Ok(())
}


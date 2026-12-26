//! Arabic, Hebrew and Thai text shaping with the matching craft-fonts face and bounded glyph outlines.

use std::sync::OnceLock;

use harfrust::{BufferClusterLevel, Direction, ShapeOptions, ShaperData, UnicodeBuffer, script};
use skrifa::instance::{LocationRef, Size};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider};

use crate::{GlyphError, GlyphOutline};

/// One cluster of shaped text: the glyphs that show one character (a letter's body and
/// dots, say), or several characters for a ligature. Em units.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapedCluster {
    /// Face that owns the glyph ids.
    pub script: ShapedScript,
    /// Glyph ids, each with its offset from the cluster's pen position (marks sit above or below).
    pub glyphs: Vec<(u32, [f64; 2])>,
    pub advance: f64,
    /// The characters it shows, in logical order.
    pub text: String,
}

/// The face owning a shaped glyph id. IDs from different faces must never share a cache key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShapedScript {
    Arabic,
    Hebrew,
    Thai,
    /// Latin, Greek and Cyrillic letters in the bundled Inter face
    /// ([`crate::document_latin_fonts`]), which every build has: for the ones WinAnsiEncoding
    /// lacks, beside the standard font that draws the rest.
    Latin,
    /// quiet: Chinese and kana, in the host's face for them.
    Han,
    /// quiet: Korean.
    Hangul,
}

impl ShapedScript {
    pub fn font(self) -> Option<&'static crate::EmbeddedFace> {
        match self {
            Self::Arabic => crate::document_arabic_font(),
            Self::Hebrew => crate::document_hebrew_font(false),
            Self::Thai => crate::document_thai_font(),
            Self::Latin => crate::document_latin_fonts(false).into_iter().next(),
            Self::Han => crate::craft_fonts().iter().find(|f| f.has_script("Hans")),
            Self::Hangul => crate::craft_fonts().iter().find(|f| f.has_script("Kore")),
        }
    }
}

fn face(script: ShapedScript) -> Option<&'static (FontRef<'static>, ShaperData)> {
    static FACE: OnceLock<Option<(FontRef<'static>, ShaperData)>> = OnceLock::new();
    static HEBREW: OnceLock<Option<(FontRef<'static>, ShaperData)>> = OnceLock::new();
    static THAI: OnceLock<Option<(FontRef<'static>, ShaperData)>> = OnceLock::new();
    static LATIN: OnceLock<Option<(FontRef<'static>, ShaperData)>> = OnceLock::new();
    static HAN: OnceLock<Option<(FontRef<'static>, ShaperData)>> = OnceLock::new();
    static HANGUL: OnceLock<Option<(FontRef<'static>, ShaperData)>> = OnceLock::new();
    let cache = match script {
        ShapedScript::Han => &HAN,
        ShapedScript::Hangul => &HANGUL,
        ShapedScript::Arabic => &FACE,
        ShapedScript::Hebrew => &HEBREW,
        ShapedScript::Thai => &THAI,
        ShapedScript::Latin => &LATIN,
    };
    cache
        .get_or_init(|| {
            let font = FontRef::new(script.font()?.bytes).ok()?;
            let data = ShaperData::new(&font);
            Some((font, data))
        })
        .as_ref()
}

/// Whether the Arabic document face has a glyph for `c` (false without the face).
pub fn arabic_has(c: char) -> bool {
    face(ShapedScript::Arabic).is_some_and(|(font, _)| font.charmap().map(c).is_some())
}

/// Shape one directional run of `text` with the Arabic document face. The clusters come in
/// drawing order, left to right. [`GlyphError::NoFont`] without the face;
/// [`GlyphError::Missing`] when it lacks a character.
pub fn shape_arabic(text: &str, rtl: bool) -> Result<Vec<ShapedCluster>, GlyphError> {
    shape_script(text, rtl, ShapedScript::Arabic)
}

/// Whether the Hebrew document face has a glyph for `c` (false without the face).
pub fn hebrew_has(c: char) -> bool {
    face(ShapedScript::Hebrew).is_some_and(|(font, _)| font.charmap().map(c).is_some())
}

/// Shape one directional run of `text` with the Hebrew document face, clusters in drawing order.
/// Points (niqqud) and cantillation marks stay in their letter's cluster, positioned by the face.
pub fn shape_hebrew(text: &str, rtl: bool) -> Result<Vec<ShapedCluster>, GlyphError> {
    shape_script(text, rtl, ShapedScript::Hebrew)
}

pub fn thai_has(c: char) -> bool {
    face(ShapedScript::Thai).is_some_and(|(font, _)| font.charmap().map(c).is_some())
}

/// Shape Thai with grapheme clusters so Sara Am decomposition and stacked marks keep their
/// original Unicode text exactly once, including when wrapped or copied from the saved PDF.
pub fn shape_thai(text: &str) -> Result<Vec<ShapedCluster>, GlyphError> {
    shape_script(text, false, ShapedScript::Thai)
}

/// Whether the bundled Inter face has a glyph for `c`.
// quiet: or the host's Chinese or Korean face has it, so all that asks here writes those too.
pub fn latin_has(c: char) -> bool { owner(c).is_some() }

/// quiet: the first face that has `c`.
fn owner(c: char) -> Option<ShapedScript> {
    [ShapedScript::Latin, ShapedScript::Han, ShapedScript::Hangul].into_iter()
        .find(|s| face(*s).is_some_and(|(font, _)| font.charmap().map(c).is_some_and(|g| g.to_u32() != 0)))
}

/// Shape a left-to-right run of Latin, Greek or Cyrillic `text` with the bundled Inter face,
/// accents and other marks kept with their letter. [`GlyphError::Missing`] when the face lacks a
/// character.
pub fn shape_latin(text: &str) -> Result<Vec<ShapedCluster>, GlyphError> {
    // quiet: each part in the face that has it, a space in the one before it.
    let mut runs: Vec<(ShapedScript, String)> = Vec::new();
    for c in text.chars() {
        let who = match runs.last() { Some((s, _)) if c == ' ' => *s, _ => owner(c).ok_or(GlyphError::Missing)? };
        match runs.last_mut() { Some((s, t)) if *s == who => t.push(c), _ => runs.push((who, c.to_string())) }
    }
    let mut out = Vec::new();
    for (s, t) in runs { out.extend(shape_script(&t, false, s)?) }
    Ok(out)
}

/// The scripts the bundled face's runs are shaped as.
#[derive(Clone, Copy, PartialEq)]
enum LatinRun {
    Latin,
    Greek,
    Cyrillic,
}

/// The script of a run for the bundled face: that of its first Greek or Cyrillic letter, else
/// Latin.
fn latin_run(text: &str) -> LatinRun {
    text.chars()
        .find_map(|c| match u32::from(c) {
            0x0370..=0x03FF | 0x1F00..=0x1FFF => Some(LatinRun::Greek),
            0x0400..=0x052F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => Some(LatinRun::Cyrillic),
            _ => None,
        })
        .unwrap_or(LatinRun::Latin)
}

fn shape_script(text: &str, rtl: bool, kind: ShapedScript) -> Result<Vec<ShapedCluster>, GlyphError> {
    let (font, data) = face(kind).ok_or(GlyphError::NoFont)?;
    let shaper = data.shaper(font).build();
    let scale = 1.0 / f64::from(shaper.units_per_em().max(1));
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
    buffer.set_script(match kind {
        ShapedScript::Arabic => script::ARABIC,
        ShapedScript::Hebrew => script::HEBREW,
        ShapedScript::Thai => script::THAI,
        ShapedScript::Han => script::HAN,
        ShapedScript::Hangul => script::HANGUL,
        ShapedScript::Latin => match latin_run(text) {
            LatinRun::Greek => script::GREEK,
            LatinRun::Cyrillic => script::CYRILLIC,
            LatinRun::Latin => script::LATIN,
        },
    });
    // Preserve the historical Arabic per-character mapping; Hebrew, Thai and Latin marks stay with their base.
    buffer.set_cluster_level(match kind {
        ShapedScript::Arabic => BufferClusterLevel::Characters,
        _ => BufferClusterLevel::MonotoneGraphemes,
    });
    let shaped = shaper.shape(buffer, ShapeOptions::new());
    // Clusters are byte offsets into `text`; a cluster shows the characters up to the next one.
    let mut starts: Vec<usize> = shaped.glyph_infos().iter().map(|g| g.cluster as usize).collect();
    starts.sort_unstable();
    starts.dedup();
    let mut out: Vec<(usize, ShapedCluster)> = Vec::new();
    for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        if info.glyph_id == 0 {
            return Err(GlyphError::Missing);
        }
        let start = info.cluster as usize;
        // A cluster's glyphs are adjacent in the shaped run.
        let cluster = match out.last_mut() {
            Some((s, c)) if *s == start => c,
            _ => {
                let end = starts.get(starts.partition_point(|s| *s <= start)).copied().unwrap_or(text.len());
                let text = text.get(start..end).unwrap_or_default().to_string();
                out.push((start, ShapedCluster { script: kind, glyphs: Vec::new(), advance: 0.0, text }));
                // Just pushed.
                let Some((_, c)) = out.last_mut() else { continue };
                c
            }
        };
        let at = [cluster.advance + f64::from(pos.x_offset) * scale, f64::from(pos.y_offset) * scale];
        cluster.glyphs.push((info.glyph_id, at));
        cluster.advance += f64::from(pos.x_advance) * scale;
    }
    Ok(out.into_iter().map(|(_, c)| c).collect())
}

/// Glyph `id` of the Arabic document face, bounded like [`crate::japanese_glyph`]. Glyphs without
/// outlines (spaces) come back empty.
pub fn arabic_glyph(id: u32) -> Result<GlyphOutline, GlyphError> {
    shaped_glyph(ShapedScript::Arabic, id)
}

/// A bounded outline from the same face that produced the shaped glyph id.
pub fn shaped_glyph(script: ShapedScript, id: u32) -> Result<GlyphOutline, GlyphError> {
    let (font, _) = face(script).ok_or(GlyphError::NoFont)?;
    glyph(font, id)
}

/// Glyph `id` of the face in `bytes`, bounded like [`shaped_glyph`]: for text shaped with
/// [`crate::source_shaping::shape`] in a face no [`ShapedScript`] names.
pub fn face_glyph(bytes: &[u8], id: u32) -> Result<GlyphOutline, GlyphError> {
    glyph(&FontRef::new(bytes).map_err(|_| GlyphError::NoFont)?, id)
}

fn glyph(font: &FontRef, id: u32) -> Result<GlyphOutline, GlyphError> {
    if font.maxp().map_or(true, |m| id >= u32::from(m.num_glyphs())) {
        return Err(GlyphError::Missing);
    }
    let gid = GlyphId::new(id);
    let loc = LocationRef::default();
    let scale = 1.0 / font.metrics(Size::unscaled(), loc).units_per_em.max(1) as f64;
    let width = font.glyph_metrics(Size::unscaled(), loc).advance_width(gid).unwrap_or(0.0) as f64 * scale;
    // Marks have no advance; the widest ligatures (U+FDFD) span a few em.
    if !width.is_finite() || !(0.0..=8.0).contains(&width) {
        return Err(GlyphError::Missing);
    }
    if font.outline_glyphs().get(gid).is_none() {
        return Ok(GlyphOutline { contours: Vec::new(), width, bbox: [0.0, 0.0, width, 0.0] });
    }
    crate::script::bounded_outline(font, gid, width)
}




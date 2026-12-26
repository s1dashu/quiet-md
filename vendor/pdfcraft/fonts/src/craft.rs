//! Faces for text written into PDFs. quiet: PdfCraft builds its own in (craft-fonts, Inter, Dancing
//! Script); Quiet carries none of them and hands over what the system has (`provide`), once, before
//! the first edit. Callers work with or without.
use std::sync::OnceLock;

/// A font: `scripts` are ISO 15924 codes (`Hans`, `Jpan`, `Latn`…), `role` is `Some("signature")` for
/// the hand typed signatures are drawn in.
#[derive(Clone, Copy, Debug)]
pub struct EmbeddedFace {
    pub family: &'static str,
    pub style: &'static str,
    pub scripts: &'static [&'static str],
    /// Face index in a collection.
    pub index: u32,
    pub bytes: &'static [u8],
    pub role: Option<&'static str>,
}

impl EmbeddedFace {
    pub fn name(&self) -> String { format!("{} {}", self.family, self.style) }
    pub fn has_script(&self, tag: &str) -> bool {
        self.scripts.iter().any(|s| s.strip_prefix(tag).is_some_and(|r| r.is_empty() || r.starts_with('-')))
    }
}

static FACES: OnceLock<Vec<EmbeddedFace>> = OnceLock::new();

/// The host's faces, best first in each script. Only the first call counts.
pub fn provide(faces: Vec<EmbeddedFace>) { let _ = FACES.set(faces); }

pub fn craft_fonts() -> &'static [EmbeddedFace] { FACES.get().map_or(&[], |f| f) }

fn latin(bold: bool) -> Option<&'static EmbeddedFace> {
    let latn = || craft_fonts().iter().filter(|f| f.has_script("Latn") && f.role.is_none());
    latn().find(|f| (f.style == "Bold") == bold).or_else(|| latn().next())
}

/// The plain Latin face's bytes, empty without one (then it reads as no font).
pub fn latin_regular() -> &'static [u8] { latin(false).map_or(&[], |f| f.bytes) }

/// The typed signature's face, else the plain one.
pub fn signature_face() -> &'static [u8] { craft_fonts().iter().find(|f| f.role == Some("signature")).map_or_else(latin_regular, |f| f.bytes) }

/// The `Jpan` craft-fonts faces in the order the interface prefers them: BIZ UDPGothic (a UI
/// face) first, then the rest in manifest order. Empty without craft-fonts.
pub fn ui_japanese_fonts() -> Vec<&'static EmbeddedFace> {
    let mut fonts: Vec<&EmbeddedFace> = craft_fonts().iter().filter(|f| f.has_script("Jpan")).collect();
    // Stable: manifest order within each group.
    fonts.sort_by_key(|f| f.family != "BIZ UDPGothic");
    fonts
}

/// The `Hans` craft-fonts faces for Simplified Chinese interface text, in manifest order.
/// Empty when built without craft-fonts (Chinese text then shows the font system's
/// replacement glyph, the same degraded mode as Japanese without craft-fonts).
pub fn ui_chinese_fonts() -> Vec<&'static EmbeddedFace> {
    craft_fonts().iter().filter(|f| f.has_script("Hans")).collect()
}

/// The `Arab` craft-fonts faces for Arabic-script interface text (file names, document titles),
/// in manifest order. Empty when built without craft-fonts or when it has no Arabic face.
pub fn ui_arabic_fonts() -> Vec<&'static EmbeddedFace> {
    arabic(craft_fonts().iter())
}

/// The face for Arabic text written into PDFs: the first `Arab` face. `None` when built without
/// craft-fonts or when its revision has no Arabic face.
pub fn document_arabic_font() -> Option<&'static EmbeddedFace> {
    ui_arabic_fonts().into_iter().next()
}

fn arabic<'a>(faces: impl IntoIterator<Item = &'a EmbeddedFace>) -> Vec<&'a EmbeddedFace> {
    faces.into_iter().filter(|f| f.has_script("Arab")).collect()
}

/// The `Telu` craft-fonts faces for Telugu interface text (the Telugu catalog, file names,
/// document titles), in manifest order. Empty when built without craft-fonts or when it has no
/// Telugu face.
pub fn ui_telugu_fonts() -> Vec<&'static EmbeddedFace> {
    craft_fonts().iter().filter(|f| f.has_script("Telu")).collect()
}

/// Thai faces shared by the interface and PDF text writer.
pub fn ui_thai_fonts() -> Vec<&'static EmbeddedFace> {
    craft_fonts().iter().filter(|f| f.has_script("Thai")).collect()
}

pub fn document_thai_font() -> Option<&'static EmbeddedFace> {
    ui_thai_fonts().into_iter().next()
}

/// The `Deva` craft-fonts faces for Devanagari interface text (the Hindi catalog, file names,
/// document titles), in manifest order. Empty when built without craft-fonts or when its revision
/// has no Devanagari face; a desktop build then falls back to one font already installed on the
/// machine (`SYSTEM_DEVANAGARI_FALLBACK`), and the web build shows replacement boxes.
pub fn ui_devanagari_fonts() -> Vec<&'static EmbeddedFace> {
    craft_fonts().iter().filter(|f| f.has_script("Deva")).collect()
}

/// The face for Devanagari text written into PDFs: the first `Deva` face. `None` when built
/// without craft-fonts or when its revision has no Devanagari face.
pub fn document_devanagari_font() -> Option<&'static EmbeddedFace> {
    ui_devanagari_fonts().into_iter().next()
}

/// The `Hebr` craft-fonts faces for Hebrew interface text (file names, document titles, text
/// being edited), in manifest order. Empty when built without craft-fonts or when it has no
/// Hebrew face.
pub fn ui_hebrew_fonts() -> Vec<&'static EmbeddedFace> {
    craft_fonts().iter().filter(|f| f.has_script("Hebr")).collect()
}

/// The face for Hebrew text written into PDFs: the `Hebr` face of the asked weight, else its
/// Regular, else any `Hebr` face. `None` without craft-fonts or without a Hebrew face.
pub fn document_hebrew_font(bold: bool) -> Option<&'static EmbeddedFace> {
    hebrew_face(craft_fonts(), bold)
}

fn hebrew_face(faces: &[EmbeddedFace], bold: bool) -> Option<&EmbeddedFace> {
    let hebr = || faces.iter().filter(|f| f.has_script("Hebr"));
    let style = if bold { "Bold" } else { "Regular" };
    hebr().find(|f| f.style == style).or_else(|| hebr().find(|f| f.style == "Regular")).or_else(|| hebr().next())
}

/// Interface CJK faces in fallback order for the UI language: Simplified Chinese first when
/// `prefer_hans`, otherwise Japanese first (the historical default).
///
/// The order matters beyond glyph shapes. egui renders each character with the FIRST face that
/// has its glyph, so with Japanese first a Simplified-only character (e.g. U+6B22 欢, absent
/// from Japanese faces) lands in a different face than its neighbours; the mixed vertical
/// metrics then sink it below the line. Preferring the UI language's face keeps one line in
/// one face with one baseline.
pub fn ui_cjk_fonts(prefer_hans: bool) -> Vec<&'static EmbeddedFace> {
    order_cjk(craft_fonts().iter(), prefer_hans)
}

fn order_cjk<'a>(faces: impl IntoIterator<Item = &'a EmbeddedFace>, prefer_hans: bool) -> Vec<&'a EmbeddedFace> {
    let mut out: Vec<&'a EmbeddedFace> = faces.into_iter().filter(|f| f.has_script("Hans") || f.has_script("Jpan")).collect();
    let first = if prefer_hans { "Hans" } else { "Jpan" };
    // The preferred script's faces first (a face covering both counts as preferred); within each
    // group the Japanese UI face (BIZ UDPGothic, not a serif) leads, otherwise manifest order
    // (the sort is stable).
    out.sort_by_key(|f| (!f.has_script(first), f.family != "BIZ UDPGothic"));
    out
}

/// The face for Japanese text written into PDFs (serif document text): Shippori Mincho, then
/// BIZ UDMincho, then any other regular `Jpan` face. `None` without craft-fonts.
pub fn document_japanese_font() -> Option<&'static EmbeddedFace> {
    document_face(craft_fonts(), true, false)
}

/// A real Japanese document face matching serif/sans and weight where available.
/// Sans text prefers BIZ UDPGothic Bold or Regular. Missing weights fall back to Regular;
/// serif text keeps the document Mincho preference. No synthetic weight or slant is applied.
/// `None` without craft-fonts. The small web input currently has only Gothic Regular.
pub fn document_japanese_font_for_style(serif: bool, bold: bool) -> Option<&'static EmbeddedFace> {
    document_face(craft_fonts(), serif, bold)
}

/// Every `Jpan` face that can stand in for the document text, the best match for the style first
/// (the face [`document_japanese_font_for_style`] returns), then the others. Not every face has
/// every glyph (their coverage of e.g. Cyrillic differs), so a caller can move on to the next one.
/// Empty without craft-fonts.
pub fn document_japanese_fonts_for_style(serif: bool, bold: bool) -> Vec<&'static EmbeddedFace> {
    document_faces(craft_fonts(), serif, bold)
}

/// The face for Latin, Greek and Cyrillic text written into PDFs.
pub fn document_latin_fonts(bold: bool) -> Vec<&'static EmbeddedFace> { latin(bold).into_iter().collect() }

fn document_face(faces: &[EmbeddedFace], serif: bool, bold: bool) -> Option<&EmbeddedFace> {
    document_faces(faces, serif, bold).into_iter().next()
}

fn document_faces(faces: &[EmbeddedFace], serif: bool, bold: bool) -> Vec<&EmbeddedFace> {
    let jpan = || faces.iter().filter(|f| f.has_script("Jpan"));
    let mut preferred = Vec::new();
    if !serif {
        let style = if bold { "Bold" } else { "Regular" };
        preferred.extend(jpan().find(|f| f.family == "BIZ UDPGothic" && f.style == style));
        preferred.extend(jpan().find(|f| f.family == "BIZ UDPGothic" && f.style == "Regular"));
    }
    for family in ["Shippori Mincho", "BIZ UDMincho"] {
        preferred.extend(jpan().find(|f| f.family == family && f.style == "Regular"));
    }
    let mut out: Vec<&EmbeddedFace> = Vec::new();
    for face in preferred.into_iter().chain(jpan().filter(|f| f.style == "Regular")).chain(jpan()) {
        if !out.iter().any(|f| std::ptr::eq(*f, face)) {
            out.push(face);
        }
    }
    out
}


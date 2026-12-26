//! Visual and logical order for Indic scripts in Edit text (Devanagari, Bengali, Gurmukhi, Gujarati, Oriya, Tamil, Malayalam).
//!
//! Legacy PDF producers often output glyphs in *visual* display order when using fonts without
//! OpenType GSUB layout tables. In visual order, pre-base vowel signs (such as Devanagari short 'i'
//! `ि` U+093F) appear in the stream *before* the consonant cluster they modify, matching their visual
//! placement to the left of the glyph.
//!
//! Standard Unicode text is *logical* (typing order): the pre-base vowel sign follows the consonant
//! cluster. The editor presents and edits text in logical order. When a source font is flagged with
//! `visual_order`, [`to_logical`] converts extracted stream text to logical order for editing, and
//! [`to_visual`] converts logical edits back into the visual glyph sequence the font expects.

/// Whether `c` is an Indic consonant across covered scripts.
pub fn is_indic_consonant(c: char) -> bool {
    matches!(
        c,
        '\u{0915}'..='\u{0939}' | '\u{0958}'..='\u{095F}' | '\u{0978}'..='\u{097F}' // Devanagari
        | '\u{0995}'..='\u{09B9}' | '\u{09DC}'..='\u{09DF}' | '\u{09F0}'..='\u{09F1}' // Bengali / Assamese
        | '\u{0A15}'..='\u{0A39}' | '\u{0A59}'..='\u{0A5E}' // Gurmukhi
        | '\u{0A95}'..='\u{0AB9}' | '\u{0AF9}' // Gujarati
        | '\u{0B15}'..='\u{0B39}' | '\u{0B5C}'..='\u{0B5F}' | '\u{0B71}' // Oriya
        | '\u{0B95}'..='\u{0BB9}' // Tamil
        | '\u{0C15}'..='\u{0C39}' | '\u{0C58}'..='\u{0C5A}' // Telugu
        | '\u{0C95}'..='\u{0CB9}' | '\u{0CDE}' // Kannada
        | '\u{0D15}'..='\u{0D3A}' // Malayalam
    )
}

/// Whether `c` is an Indic nukta (diacritic dot modifying a consonant).
pub fn is_indic_nukta(c: char) -> bool {
    matches!(
        c,
        '\u{093C}' // Devanagari
        | '\u{09BC}' // Bengali
        | '\u{0A3C}' // Gurmukhi
        | '\u{0ABC}' // Gujarati
        | '\u{0B3C}' // Oriya
        | '\u{0CBC}' // Kannada
    )
}

/// Whether `c` is an Indic virama (halant / vowel killer).
pub fn is_indic_virama(c: char) -> bool {
    matches!(
        c,
        '\u{094D}' // Devanagari
        | '\u{09CD}' // Bengali
        | '\u{0A4D}' // Gurmukhi
        | '\u{0ACD}' // Gujarati
        | '\u{0B4D}' // Oriya
        | '\u{0BCD}' // Tamil
        | '\u{0C4D}' // Telugu
        | '\u{0CCD}' // Kannada
        | '\u{0D4D}' // Malayalam
    )
}

/// Whether `c` is an Indic pre-base vowel sign that appears visually to the left of its consonant.
pub fn is_indic_pre_base_vowel(c: char) -> bool {
    matches!(
        c,
        '\u{093F}' // Devanagari short I
        | '\u{09BF}' | '\u{09C7}' | '\u{09C8}' // Bengali short I, E, AI
        | '\u{0A3F}' // Gurmukhi short I
        | '\u{0ABF}' // Gujarati short I
        | '\u{0B3F}' // Oriya short I
        | '\u{0BC6}' | '\u{0BC7}' | '\u{0BC8}' // Tamil E, EE, AI
        | '\u{0D46}' | '\u{0D47}' | '\u{0D48}' // Malayalam E, EE, AI
    )
}

/// Modifiers that attach to an Indic vowel sign (such as candrabindu, anusvara, or visarga).
fn is_indic_vowel_modifier(c: char) -> bool {
    matches!(
        c,
        '\u{0900}'..='\u{0903}' // Devanagari candrabindu, anusvara, visarga
        | '\u{0981}'..='\u{0983}' // Bengali
        | '\u{0A01}'..='\u{0A03}' | '\u{0A70}'..='\u{0A71}' // Gurmukhi (including tippi, addak)
        | '\u{0A81}'..='\u{0A83}' // Gujarati
        | '\u{0B01}'..='\u{0B03}' // Oriya
        | '\u{0B82}' // Tamil (anusvara; U+0B83 aytham is a standalone letter)
        | '\u{0C00}'..='\u{0C04}' // Telugu
        | '\u{0C80}'..='\u{0C83}' // Kannada
        | '\u{0D00}'..='\u{0D01}' // Malayalam (non-spacing marks; anusvara/visarga U+0D02..U+0D03 are spacing marks that stay after the syllable)
    )
}

/// The character at `i`, if any.
fn at(chars: &[char], i: usize) -> Option<char> {
    chars.get(i).copied()
}

/// The end of the consonant cluster starting at `start` (consonants with their nuktas, joined by
/// viramas and optional ZWNJ/ZWJ); `start` itself when no consonant starts there.
fn cluster_end(chars: &[char], start: usize) -> usize {
    let mut end = start;
    while at(chars, end).is_some_and(is_indic_consonant) {
        end += 1;
        if at(chars, end).is_some_and(is_indic_nukta) {
            end += 1;
        }
        if at(chars, end).is_some_and(is_indic_virama) {
            end += 1;
            if at(chars, end).is_some_and(|c| matches!(c, '\u{200C}' | '\u{200D}')) {
                end += 1;
            }
            if at(chars, end).is_some_and(is_indic_consonant) {
                continue;
            }
        }
        break;
    }
    end
}

/// The end of the vowel-modifier run (candrabindu, anusvara, visarga) starting at `start`.
fn modifiers_end(chars: &[char], start: usize) -> usize {
    let mut end = start;
    while at(chars, end).is_some_and(is_indic_vowel_modifier) {
        end += 1;
    }
    end
}

/// Convert Indic text from visual glyph order (pre-base vowels before their consonant cluster)
/// to standard Unicode logical order.
pub fn to_logical(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while let Some(ch) = at(&chars, i) {
        if is_indic_pre_base_vowel(ch) {
            let v_end = modifiers_end(&chars, i + 1);
            let c_end = cluster_end(&chars, v_end);
            if c_end > v_end {
                out.extend_from_slice(chars.get(v_end..c_end).unwrap_or_default());
                out.extend_from_slice(chars.get(i..v_end).unwrap_or_default());
                i = c_end;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out.into_iter().collect()
}

/// Convert Indic text from standard Unicode logical order to visual display order for fonts
/// that expect pre-base vowels before their consonant cluster.
pub fn to_visual(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while let Some(ch) = at(&chars, i) {
        if is_indic_consonant(ch) {
            let c_end = cluster_end(&chars, i);
            if at(&chars, c_end).is_some_and(is_indic_pre_base_vowel) {
                let v_end = modifiers_end(&chars, c_end + 1);
                out.extend_from_slice(chars.get(c_end..v_end).unwrap_or_default());
                out.extend_from_slice(chars.get(i..c_end).unwrap_or_default());
                i = v_end;
            } else {
                out.extend_from_slice(chars.get(i..c_end).unwrap_or_default());
                i = c_end;
            }
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out.into_iter().collect()
}


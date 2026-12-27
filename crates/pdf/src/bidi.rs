//! A line of Arabic or Hebrew, found left to right on the page, put in the order it is read and typed
//! in: a small version of the Unicode bidirectional algorithm run backwards (rules W4, W5, W7, N1, N2
//! and L2; reversing the runs of each level takes logical to visual order and back).
//!
//! After PdfCraft's `text/order.rs` (`reverse_rtl`), <https://github.com/storytold/pdfcraft> at
//! 5843caa8, used under the MIT license: Copyright (c) 2026 ArtCraft Team and the PdfCraft contributors.

#[derive(Clone, Copy, PartialEq)]
enum Class { L, R, Num, Neutral }

/// A letter of a script written right to left (Hebrew, Arabic, Syriac, Thaana, N'Ko, Samaritan, their
/// presentation forms, and the historic ones in the supplementary plane).
pub(crate) fn rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF) && c.is_alphabetic()
}

/// A vowel point or other mark drawn over a letter of those scripts.
fn mark(c: char) -> bool {
    matches!(c as u32, 0x0591..=0x05BD | 0x05BF | 0x05C1 | 0x05C2 | 0x05C4 | 0x05C5 | 0x05C7 | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06DC | 0x06DF..=0x06E4 | 0x06E7 | 0x06E8 | 0x06EA..=0x06ED | 0x08D3..=0x08FF)
}

fn class(s: &str) -> Class {
    if s.chars().any(rtl) || s.chars().any(mark) { Class::R }
    else if s.chars().any(char::is_numeric) { Class::Num }
    else if s.chars().any(char::is_alphabetic) { Class::L }
    else { Class::Neutral }
}

/// The order to read `items` in (a line's glyphs and the gaps between words, as " ", left to right),
/// as indices into it; None when nothing in it runs right to left.
pub(crate) fn logical(items: &[&str]) -> Option<Vec<usize>> {
    if !items.iter().any(|s| s.chars().any(rtl)) { return None }
    let n = items.len();
    let mut cl: Vec<Class> = items.iter().map(|s| class(s)).collect();
    // The line's own direction: that of most of its letters.
    let (r, l) = items.iter().flat_map(|s| s.chars()).fold((0, 0), |(r, l), c| if rtl(c) { (r + 1, l) } else if c.is_alphabetic() && !mark(c) { (r, l + 1) } else { (r, l) });
    let para = if r > l { Class::R } else { Class::L };
    // W4: one separator between two digits is the number's.
    for k in 1..n.saturating_sub(1) {
        if matches!(items[k], "." | "," | ":" | "/" | "+" | "-" | "\u{066B}" | "\u{066C}") && cl[k - 1] == Class::Num && cl[k + 1] == Class::Num { cl[k] = Class::Num }
    }
    // W5: so are the percent and currency signs beside it.
    let sign = |s: &str| !s.is_empty() && s.chars().all(|c| matches!(c, '%' | '‰' | '#' | '$' | '¢'..='¥' | '°' | '\u{066A}' | '\u{20A0}'..='\u{20CF}'));
    for k in 1..n { if cl[k] == Class::Neutral && cl[k - 1] == Class::Num && sign(items[k]) { cl[k] = Class::Num } }
    for k in (0..n - 1).rev() { if cl[k] == Class::Neutral && cl[k + 1] == Class::Num && sign(items[k]) { cl[k] = Class::Num } }
    // W7: a number after left-to-right text is left-to-right.
    let mut strong = para;
    for c in &mut cl {
        match *c { Class::L | Class::R => strong = *c, Class::Num if strong == Class::L => *c = Class::L, _ => {} }
    }
    // N1, N2: neutrals between text of one direction take it (a number counts as right-to-left), else the line's.
    let dir = |c: Class| if c == Class::L { Class::L } else { Class::R };
    let mut k = 0;
    while k < n {
        if cl[k] != Class::Neutral { k += 1; continue }
        let e = (k..n).find(|e| cl[*e] != Class::Neutral).unwrap_or(n);
        let before = if k == 0 { para } else { dir(cl[k - 1]) };
        let after = if e == n { para } else { dir(cl[e]) };
        cl[k..e].fill(if before == after { before } else { para });
        k = e;
    }
    // L2: every run at or above each level turned round, the highest first.
    let level: Vec<u8> = cl.iter().map(|c| match c { Class::R => 1, Class::Num => 2, _ if para == Class::R => 2, _ => 0 }).collect();
    let mut order: Vec<usize> = (0..n).collect();
    for at in (1..=2).rev() {
        let mut k = 0;
        while k < n {
            if level[order[k]] < at { k += 1; continue }
            let e = (k..n).find(|e| level[order[*e]] < at).unwrap_or(n);
            order[k..e].reverse();
            k = e;
        }
    }
    Some(order)
}

#[cfg(test)]
mod tests {
    /// `s` as it is seen on the page, read back.
    fn read(s: &str) -> String {
        let chars: Vec<String> = s.chars().map(String::from).collect();
        let items: Vec<&str> = chars.iter().map(String::as_str).collect();
        super::logical(&items).map_or_else(|| s.to_string(), |o| o.into_iter().map(|i| items[i]).collect())
    }

    #[test]
    fn lines_seen_on_the_page_read_in_order() {
        assert_eq!(read("plain 12, text"), "plain 12, text");
        // שלום עולם, drawn from the right
        assert_eq!(read("םלוע םולש"), "שלום עולם");
        // a number and a Latin word inside keep their own order
        assert_eq!(read("12.5% הנחה".chars().rev().collect::<String>().replace("%5.21", "12.5%").as_str()), "12.5% הנחה");
        assert_eq!(read("ףוס Quiet הלחתה"), "התחלה Quiet סוף");
        // a Hebrew word in an English line
        assert_eq!(read("the word םולש means"), "the word שלום means");
    }
}

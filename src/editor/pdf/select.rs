//! Selecting a PDF's text: positions in a page's text (`quiet_pdf::TextPage`), found from where the
//! pointer is. Pure; the view keeps the selection and draws it.

use quiet_pdf::{Glyph, TextPage};
use std::ops::Range;

/// A place between two characters: a page and a byte of its text.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub(super) struct Pos { pub page: usize, pub at: usize }

/// What a press started and a drag goes on by: characters, words (a double click), lines (a third).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) enum By { #[default] Char, Word, Line }

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Sel { pub anchor: (Pos, Pos), pub head: (Pos, Pos), pub by: By }

impl Sel {
    pub fn new(at: (Pos, Pos), by: By) -> Self { Sel { anchor: at, head: at, by } }
    pub fn ends(&self) -> (Pos, Pos) { (self.anchor.0.min(self.head.0), self.anchor.1.max(self.head.1)) }
    pub fn is_empty(&self) -> bool { let (a, b) = self.ends(); a == b }
    /// What of page `n`, whose text is `len` long, is in it.
    pub fn on(&self, n: usize, len: usize) -> Option<Range<usize>> {
        let (a, b) = self.ends();
        if n < a.page || n > b.page { return None }
        let r = (if n == a.page { a.at.min(len) } else { 0 })..(if n == b.page { b.at.min(len) } else { len });
        (r.start < r.end).then_some(r)
    }
}

fn rtl(s: &str) -> bool { s.chars().any(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC)) }

/// Whether the line `i` is in runs down the page.
fn down(t: &TextPage, i: usize) -> bool {
    let g = &t.glyphs[i];
    let near = |j: Option<usize>| j.and_then(|j| t.glyphs.get(j)).filter(|o| o.line == g.line);
    near(i.checked_add(1)).or(near(i.checked_sub(1))).is_some_and(|o| {
        let d = |a: f32, b: f32, c: f32, e: f32| ((a + b) - (c + e)).abs();
        d(o.rect.y0, o.rect.y1, g.rect.y0, g.rect.y1) > d(o.rect.x0, o.rect.x1, g.rect.x0, g.rect.x1)
    })
}

/// The byte of `t` nearest to a point of its page, before or after the glyph there by which half of
/// it the point is in. A point off to the side counts for the line beside it.
pub(super) fn nearest(t: &TextPage, x: f32, y: f32) -> Option<usize> {
    let away = |g: &Glyph| {
        let d = |v: f32, a: f32, b: f32| if v < a { a - v } else if v > b { v - b } else { 0. };
        // up and down counts for far more: in the margin beside a short line is at its end, not on
        // the longer one above; not infinitely, so a gap in one column isn't the line across the gutter
        let (dx, dy) = (d(x, g.rect.x0, g.rect.x1), 40. * d(y, g.rect.y0, g.rect.y1));
        dx * dx + dy * dy
    };
    let (i, g) = t.glyphs.iter().enumerate().min_by(|a, b| away(a.1).total_cmp(&away(b.1)))?;
    let after = if down(t, i) { y > (g.rect.y0 + g.rect.y1) / 2. }
        else { (x > (g.rect.x0 + g.rect.x1) / 2.) != rtl(t.text.get(g.start as usize..g.end as usize).unwrap_or("")) };
    Some(if after { g.end } else { g.start } as usize)
}

/// Whether a point is on text: where the pointer is an I-beam.
pub(super) fn on_text(t: &TextPage, x: f32, y: f32) -> bool { t.glyph_at(x, y).is_some() }

#[derive(PartialEq, Clone, Copy)]
enum Kind { Word, Cjk, Space, Other }

fn kind(c: char) -> Kind {
    if c.is_whitespace() { Kind::Space }
    else if matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF) { Kind::Cjk }
    else if c.is_alphanumeric() || matches!(c, '_' | '\'' | '’') { Kind::Word }
    else { Kind::Other }
}

/// The word under a point: letters and digits together, a run of Chinese or Japanese between
/// punctuation, or one mark.
pub(super) fn word(t: &TextPage, x: f32, y: f32) -> Option<Range<usize>> {
    let g = t.glyph_at(x, y).map(|g| g.start as usize).or_else(|| nearest(t, x, y))?;
    let s = &t.text;
    let c = s.get(g..)?.chars().next().or_else(|| s.chars().next_back())?;
    let k = kind(c);
    if k == Kind::Other { return Some(g..(g + c.len_utf8()).min(s.len())) }
    let start = s[..g].char_indices().rev().take_while(|(_, c)| kind(*c) == k && *c != '\n').last().map_or(g, |(i, _)| i);
    let end = s[g..].char_indices().take_while(|(_, c)| kind(*c) == k && *c != '\n').last().map_or(g, |(i, c)| g + i + c.len_utf8());
    Some(start..end)
}

/// The line under a point, without its break.
pub(super) fn line(t: &TextPage, x: f32, y: f32) -> Option<Range<usize>> {
    let at = nearest(t, x, y)?;
    let start = t.text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = t.text[at..].find('\n').map_or(t.text.len(), |i| at + i);
    Some(start..end)
}

/// What a press or a drag at a point covers.
pub(super) fn span(t: &TextPage, page: usize, x: f32, y: f32, by: By) -> Option<(Pos, Pos)> {
    let r = match by { By::Char => nearest(t, x, y).map(|a| a..a), By::Word => word(t, x, y), By::Line => line(t, x, y) }?;
    Some((Pos { page, at: r.start }, Pos { page, at: r.end }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use quiet_pdf::Rect;

    /// Lines of glyphs 10 wide and 12 tall, 20 apart.
    fn page(lines: &[&str]) -> TextPage {
        let mut t = TextPage::default();
        for (n, l) in lines.iter().enumerate() {
            if n > 0 { t.text.push('\n') }
            for (i, c) in l.chars().enumerate() {
                let start = t.text.len() as u32;
                t.text.push(c);
                let (x, y) = (i as f32 * 10., n as f32 * 20.);
                t.glyphs.push(Glyph { start, end: t.text.len() as u32, rect: Rect { x0: x, y0: y, x1: x + 10., y1: y + 12. }, line: n as u32 });
            }
        }
        t
    }

    #[test]
    fn a_point_to_a_place() {
        let t = page(&["hello world", "二行 text"]);
        assert_eq!((nearest(&t, 2., 5.), nearest(&t, 8., 5.)), (Some(0), Some(1)));
        // past the end of a line, and well below the last
        assert_eq!((nearest(&t, 400., 5.), nearest(&t, 400., 300.)), (Some(11), Some(t.text.len())));
        assert_eq!(nearest(&TextPage::default(), 1., 1.), None);
        assert!(on_text(&t, 5., 5.) && !on_text(&t, 5., 15.));
    }

    #[test]
    fn words_and_lines() {
        let t = page(&["it's fine, 你好世界。", "next"]);
        let w = |x: f32| word(&t, x, 5.).map(|r| &t.text[r]);
        assert_eq!((w(15.), w(95.), w(125.), w(155.)), (Some("it's"), Some(","), Some("你好世界"), Some("。")));
        assert_eq!(line(&t, 15., 5.).map(|r| &t.text[r]), Some("it's fine, 你好世界。"));
        assert_eq!(line(&t, 15., 25.).map(|r| &t.text[r]), Some("next"));
    }

    #[test]
    fn a_selection_over_pages() {
        let p = |page, at| Pos { page, at };
        let mut s = Sel::new((p(2, 5), p(2, 5)), By::Char);
        assert!(s.is_empty());
        s.head = (p(0, 3), p(0, 3));
        assert_eq!((s.on(0, 10), s.on(1, 7), s.on(2, 9), s.on(3, 9)), (Some(3..10), Some(0..7), Some(0..5), None));
        // back over the word it began with, all of it stays
        let mut s = Sel::new((p(1, 4), p(1, 9)), By::Word);
        s.head = (p(1, 0), p(1, 3));
        assert_eq!(s.ends(), (p(1, 0), p(1, 9)));
    }
}

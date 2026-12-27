//! Caret geometry for lines that contain right-to-left scripts. GPUI's
//! `x_for_index` and `closest_index_for_x` assume glyphs run left to right in
//! byte order; the platform returns right-to-left glyphs in visual order with
//! their byte indices running backwards, so those answers land on the wrong
//! side of a word. Lines without such scripts keep GPUI's answers.

use gpui::{LineLayout, Pixels};
use std::collections::HashMap;
use std::ops::Range;

/// Characters of right-to-left scripts (Hebrew, Arabic, Syriac, Thaana, N'Ko
/// and their presentation forms), as in GPUI's `line_layout::is_rtl`.
pub fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
}

pub fn has_rtl(text: &str) -> bool {
    !text.is_ascii() && text.chars().any(is_rtl)
}

/// The line reads right to left: its first letter belongs to such a script
/// (the rule CoreText and GPUI's `WrappedLine` use for the paragraph).
pub fn rtl_line(text: &str) -> bool {
    text.chars().find(|c| c.is_alphabetic()).is_some_and(is_rtl)
}

/// One glyph cluster: bytes `ix..end`, drawn between `x0` and `x1`.
#[derive(Clone, Debug)]
struct Cluster {
    ix: usize,
    end: usize,
    x0: Pixels,
    x1: Pixels,
    rtl: bool,
}

/// The clusters drawn in `span` (one wrapped row), left to right.
fn clusters(layout: &LineLayout, text: &str, span: &Range<Pixels>) -> Vec<Cluster> {
    let glyphs: Vec<(usize, Pixels)> = layout.runs.iter().flat_map(|r| r.glyphs.iter()).map(|g| (g.index, g.position.x)).collect();
    let mut starts: Vec<usize> = glyphs.iter().map(|g| g.0).collect();
    starts.sort_unstable();
    starts.dedup();
    let end_of = |ix: usize| starts.get(starts.partition_point(|&s| s <= ix)).copied().unwrap_or(text.len());
    let mut out: Vec<Cluster> = vec![];
    for (i, &(ix, x)) in glyphs.iter().enumerate() {
        let next = glyphs.get(i + 1).map_or(layout.width, |g| g.1);
        let (x0, x1) = (x, next.max(x));
        // Marks and multi-glyph clusters join their base.
        if let Some(last) = out.last_mut().filter(|c| c.ix == ix) {
            last.x0 = last.x0.min(x0);
            last.x1 = last.x1.max(x1);
            continue;
        }
        out.push(Cluster { ix, end: end_of(ix), x0, x1, rtl: false });
    }
    out.retain(|c| c.x0 >= span.start && c.x0 < span.end);
    // A cluster reads right to left when the next character in the text sits
    // to its left (or the previous one to its right); a cluster alone in its
    // direction falls back to its own script, then to the line's.
    let at: HashMap<usize, usize> = out.iter().enumerate().map(|(k, c)| (c.ix, k)).collect();
    let ending: HashMap<usize, usize> = out.iter().enumerate().map(|(k, c)| (c.end, k)).collect();
    let line_rtl = rtl_line(text);
    for k in 0..out.len() {
        let (next, prev) = (at.get(&out[k].end).copied(), ending.get(&out[k].ix).copied());
        out[k].rtl = if next == Some(k + 1) || prev.is_some_and(|p| p + 1 == k) {
            false
        } else if next.is_some_and(|n| n + 1 == k) || prev == Some(k + 1) {
            true
        } else {
            match text[out[k].ix..].chars().next() {
                Some(c) if is_rtl(c) => true,
                Some(c) if c.is_alphabetic() => false,
                _ => line_rtl,
            }
        };
    }
    out
}

/// x of the caret before byte `index`, among the clusters in `span`: the
/// leading edge of the cluster that starts there (its right edge when it
/// reads right to left), or the trailing edge of the last one at the end.
pub fn x_for_index(layout: &LineLayout, text: &str, span: Range<Pixels>, index: usize) -> Option<Pixels> {
    let cs = clusters(layout, text, &span);
    if let Some(c) = cs.iter().find(|c| c.ix <= index && index < c.end) {
        // Inside a ligature (لا): share its width out.
        let f = (index - c.ix) as f32 / (c.end - c.ix) as f32;
        let w = c.x1 - c.x0;
        return Some(if c.rtl { c.x1 - w * f } else { c.x0 + w * f });
    }
    if let Some(c) = cs.iter().filter(|c| c.ix > index).min_by_key(|c| c.ix) {
        return Some(if c.rtl { c.x1 } else { c.x0 });
    }
    cs.iter().max_by_key(|c| c.end).map(|c| if c.rtl { c.x0 } else { c.x1 })
}

/// Byte offset of the caret stop nearest to `x` in `span`.
pub fn index_for_x(layout: &LineLayout, text: &str, span: Range<Pixels>, x: Pixels) -> Option<usize> {
    let cs = clusters(layout, text, &span);
    let dist = |c: &Cluster| if x < c.x0 { c.x0 - x } else if x >= c.x1 { x - c.x1 } else { Pixels::ZERO };
    let c = cs.iter().min_by(|a, b| dist(a).partial_cmp(&dist(b)).unwrap_or(std::cmp::Ordering::Equal))?;
    let left_half = x < c.x0 + (c.x1 - c.x0) / 2.;
    Some(if left_half != c.rtl { c.ix } else { c.end })
}

/// Horizontal extents of `range` in `span`: a selection that crosses a change
/// of direction covers separate pieces of the row.
pub fn ranges_for(layout: &LineLayout, text: &str, span: Range<Pixels>, range: Range<usize>) -> Vec<(Pixels, Pixels)> {
    let mut out: Vec<(Pixels, Pixels)> = vec![];
    let mut joined = false;
    for c in clusters(layout, text, &span) {
        if c.ix >= range.start && c.ix < range.end {
            match out.last_mut() {
                Some(last) if joined => last.1 = c.x1,
                _ => out.push((c.x0, c.x1)),
            }
            joined = true;
        } else {
            joined = false;
        }
    }
    out
}

/// Width to keep from the reading edge when clipping an overflowing bidi line
/// to `room` for an ellipsis, stopping on a whole cluster boundary.
pub fn ellipsis_keep(layout: &LineLayout, text: &str, room: Pixels, rtl: bool) -> Pixels {
    if room <= Pixels::ZERO { return Pixels::ZERO }
    let cs = clusters(layout, text, &(Pixels::ZERO..layout.width));
    if rtl {
        cs.iter().filter(|c| layout.width - c.x0 <= room).map(|c| layout.width - c.x0).fold(Pixels::ZERO, Pixels::max)
    } else {
        cs.iter().filter(|c| c.x1 <= room).map(|c| c.x1).fold(Pixels::ZERO, Pixels::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{FontId, GlyphId, ShapedGlyph, ShapedRun, point, px};

    /// A layout with one 10pt glyph per (byte index, x), in the given order.
    fn layout(glyphs: &[(usize, f32)], width: f32, len: usize) -> LineLayout {
        let glyphs = glyphs.iter().map(|&(index, x)| ShapedGlyph { id: GlyphId(0), position: point(px(x), px(0.)), index, is_emoji: false }).collect();
        LineLayout { font_size: px(16.), width: px(width), ascent: px(12.), descent: px(4.), runs: vec![ShapedRun { font_id: FontId(0), glyphs }], len }
    }

    #[test]
    fn arabic_caret_runs_right_to_left() {
        // "ابت": three 2-byte letters, drawn right to left.
        let text = "ابت";
        let l = layout(&[(4, 0.), (2, 10.), (0, 20.)], 30., text.len());
        let all = px(0.)..px(30.);
        let xs: Vec<f32> = (0..=6).step_by(2).map(|i| f32::from(x_for_index(&l, text, all.clone(), i).unwrap())).collect();
        assert_eq!(xs, [30., 20., 10., 0.]);
        assert_eq!(index_for_x(&l, text, all.clone(), px(28.)), Some(0));
        assert_eq!(index_for_x(&l, text, all.clone(), px(22.)), Some(2));
        assert_eq!(index_for_x(&l, text, all.clone(), px(-5.)), Some(6));
        assert_eq!(ranges_for(&l, text, all, 2..6), [(px(0.), px(20.))]);
    }

    #[test]
    fn latin_inside_arabic() {
        // "اب ab": the Latin word sits at the left end of a right-to-left line.
        let text = "اب ab";
        let l = layout(&[(5, 0.), (6, 10.), (4, 20.), (2, 30.), (0, 40.)], 50., text.len());
        let all = px(0.)..px(50.);
        assert!(rtl_line(text));
        assert_eq!(x_for_index(&l, text, all.clone(), 0), Some(px(50.)));
        assert_eq!(x_for_index(&l, text, all.clone(), 5), Some(px(0.)));
        assert_eq!(x_for_index(&l, text, all.clone(), 6), Some(px(10.)));
        // The end of the line is after "b", at its right edge.
        assert_eq!(x_for_index(&l, text, all.clone(), 7), Some(px(20.)));
        // Selecting "ب a" covers two pieces of the row.
        assert_eq!(ranges_for(&l, text, all, 2..6), [(px(0.), px(10.)), (px(20.), px(40.))]);
    }

    /// The text system of Linux, Android and the web gives a right-to-left line's glyphs from left to right as the
    /// others do, so a wrapped paragraph's rows each start at their left end (#721: on Android every row but the last
    /// stood its own width too far left). The font here has no Arabic: its empty boxes are laid out the same.
    #[cfg(any(target_os = "macos", target_os = "linux"))] // gpui_renderer_wgpu is a dev-dependency there only
    #[test]
    fn wrapped_rtl_rows_start_at_their_left_end() {
        use gpui::{FontRun, PlatformTextSystem};
        use std::{borrow::Cow, sync::Arc};
        let platform = Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new_without_system_fonts("Inter"));
        platform.add_fonts(vec![Cow::Borrowed(include_bytes!("../web/fonts/Inter-Regular.ttf"))]).unwrap();
        let font_id = platform.font_id(&gpui::font("Inter")).unwrap();
        let arabic = "ربنا لا تزغ قلوبنا بعد أن هديتنا وهب لنا من لدنك رحمة إنك أنت الوهاب";
        for text in [arabic.to_string(), format!("{arabic} Quiet 2026 {arabic}"), format!("Latin first {arabic}")] {
            let l = platform.layout_line(&text, px(16.), &[FontRun { font_id, len: text.len() }]);
            let xs: Vec<f32> = l.runs.iter().flat_map(|r| &r.glyphs).map(|g| f32::from(g.position.x)).collect();
            assert!(xs.len() > 20 && xs.windows(2).all(|w| w[0] <= w[1]), "{text}: {xs:?}");
            let ts = gpui::WindowTextSystem::new(Arc::new(gpui::TextSystem::new(platform.clone())));
            let run = gpui::TextRun { len: text.len(), font: gpui::font("Inter"), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
            let line = ts.shape_text(text.clone().into(), px(16.), &[run], Some(px(200.)), None).unwrap().remove(0);
            let runs = &line.unwrapped_layout.runs;
            let glyphs: Vec<(usize, usize, f32)> = runs.iter().enumerate().flat_map(|(r, run)| run.glyphs.iter().enumerate().map(move |(g, x)| (r, g, f32::from(x.position.x)))).collect();
            let starts: Vec<usize> = std::iter::once(0).chain(line.wrap_boundaries().iter().map(|b| glyphs.iter().position(|g| (g.0, g.1) == (b.run_ix, b.glyph_ix)).unwrap())).collect();
            assert!(starts.len() > 2, "{text}: wraps");
            for (i, &at) in starts.iter().enumerate() {
                let row = &glyphs[at..starts.get(i + 1).copied().unwrap_or(glyphs.len())];
                assert!(row.iter().all(|g| g.2 >= row[0].2 && g.2 < row[0].2 + 201.), "{text}: row {i} runs off its left end: {row:?}");
            }
        }
    }

    /// A paragraph with Arabic in it wraps inside the page when the editor lays its glyphs out itself (inline
    /// code, an inline object, justified text): those lines used to keep to one row, running off the page.
    #[cfg(any(target_os = "macos", target_os = "linux"))] // gpui_renderer_wgpu is a dev-dependency there only
    #[test]
    fn rtl_lines_the_editor_spaces_itself_wrap_inside_the_page() {
        use crate::editor::view::Editor;
        use gpui::{AppContext, PlatformTextSystem, TestAppContext, TestDispatcher, size};
        use std::{borrow::Cow, sync::Arc};
        let platform = Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new_without_system_fonts("Inter"));
        platform.add_fonts(vec![Cow::Borrowed(include_bytes!("../web/fonts/Inter-Regular.ttf"))]).unwrap();
        let english = "Two VMs on the same Unraid server can look like one PC, because the app identifies a PC by its processor";
        let arabic = "ربنا لا تزغ قلوبنا بعد أن هديتنا وهب لنا من لدنك رحمة إنك أنت الوهاب";
        let mixed = format!("<b>{english}.</b> Compare معرف الجهاز on both sign-in screens before");
        let page = format!("<title>t</title><p>{mixed} you run <code>quiet sync</code>, as {english}</p><p align=\"justify\">{mixed} {english}</p>\
            <p>{mixed} <latex>E=mc^2</latex> {english}</p><p>{arabic} <code>quiet</code> {arabic} {arabic}</p>");
        let doc = fdl_core::docxml::parse(&page).unwrap();
        let blocks: Vec<_> = doc.blocks.iter().map(|b| (b.id, b.text.text.clone())).collect();
        let mut cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, platform);
        let (editor, mut vcx) = crate::design::kit::test_window(&mut cx, move |window, cx| cx.new(|cx| Editor::new(doc, 0, None, window, cx)));
        vcx.simulate_resize(size(px(700.), px(1200.)));
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let cache = editor.read(cx).cache.borrow();
            let mut formulas = 0;
            for (id, text) in &blocks {
                let l = &cache[id];
                let width = l.bounds.size.width;
                assert!(l.rows.len() > 2, "{text}: {} rows in {width:?}", l.rows.len());
                assert_eq!((l.rows[0].range.start, l.rows[l.rows.len() - 1].range.end), (0, text.len()), "{text}");
                for (i, r) in l.rows.iter().enumerate() {
                    let line = &l.lines[r.hard].1;
                    if rtl_line(&text[r.range.clone()]) {
                        let left = line.unwrapped_layout.runs.iter().flat_map(|x| x.glyphs.iter()).find(|g| g.position.x >= r.x0).unwrap();
                        assert!(!text[left.index..].starts_with(' '), "{text}: row {i} reads right to left and has a space at its left edge");
                    }
                    if let Some(at) = text[r.range.clone()].find('\u{fffc}').map(|at| r.range.start + at) {
                        let slot = ranges_for(&line.unwrapped_layout, &line.text, r.x0..r.x1, at..at + 3)[0];
                        let formula = l.equation_bounds(at).unwrap().size.width;
                        assert!(i > 0 && slot.1 - slot.0 >= formula, "{text}: the formula in row {i} is {formula:?} wide in {:?}", slot.1 - slot.0);
                        formulas += 1;
                    }
                    assert!(i == 0 || l.rows[i - 1].range.end == r.range.start, "{text}: the rows follow each other in reading order");
                    // A space at the row's end may hang past the edge.
                    assert!(r.x1 > r.x0 && r.x1 - r.x0 <= width + px(8.), "{text}: row {i} is {:?} wide in {width:?}", r.x1 - r.x0);
                    for (at, _) in text[r.range.clone()].char_indices() {
                        let x = l.position_for(r.range.start + at).x - l.bounds.left();
                        assert!(x >= px(-1.) && x <= width + px(8.), "{text}: the caret at {} stands at {x:?}", r.range.start + at);
                    }
                }
            }
            assert_eq!(formulas, 1, "the formula stands in a row after the first");
        });
        cx.quit();
    }

    /// Trailing ASCII spaces hang past `wrap_width` instead of pulling the preceding
    /// word/character onto a new line (vendor patch 0132, #764).
    #[test]
    #[cfg(any(target_os = "macos", target_os = "linux"))] // gpui_renderer_wgpu is a dev-dependency there only
    fn trailing_spaces_hang_without_pulling_last_word() {
        use gpui::PlatformTextSystem;
        use std::{borrow::Cow, sync::Arc};
        let platform = Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new_without_system_fonts("Inter"));
        platform.add_fonts(vec![Cow::Borrowed(include_bytes!("../web/fonts/Inter-Regular.ttf"))]).unwrap();
        let ts = gpui::WindowTextSystem::new(Arc::new(gpui::TextSystem::new(platform)));
        let shape = |s: &str, w: Option<f32>| {
            let run = gpui::TextRun { len: s.len(), font: gpui::font("Inter"), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
            ts.shape_text(s.to_string().into(), px(16.), &[run], w.map(px), None).unwrap().remove(0)
        };
        let plain = "alpha beta.";
        let padded = "alpha beta.        ";
        let plain_w = f32::from(shape(plain, None).width());
        let padded_w = f32::from(shape(padded, None).width());
        assert!(padded_w > plain_w + 10., "trailing spaces should widen the unwrapped line");
        // Width fits `plain` with 2px to spare, while `padded` overflows: neither should wrap.
        let wrap_w = plain_w + 2.;
        assert!(shape(plain, Some(wrap_w)).wrap_boundaries().is_empty());
        assert!(shape(padded, Some(wrap_w)).wrap_boundaries().is_empty());
        // Spaces followed by another word still wrap cleanly onto the next line.
        let next = "alpha        beta";
        assert_eq!(shape(next, Some(wrap_w)).wrap_boundaries().len(), 1);
    }

    /// A right-to-left title keeps its word order as one line (the sidebar, tabs, the path
    /// above a page: #597, where Windows drew the second word first). One run, and a run
    /// per word (each set a hair larger, as a run after another is); Arabic, Hebrew, and
    /// Chinese before Arabic. Windows has the same check in `gpui_platform_windows`.
    #[cfg(target_os = "macos")]
    #[test]
    fn rtl_titles_keep_their_word_order() {
        use gpui::{FontRun, PlatformTextSystem};
        let fonts = gpui_platform_apple::AppleTextSystem::new();
        let mut bad = vec![];
        for family in [".SystemUIFont", "PingFang SC", "Menlo"] {
            let font_id = fonts.font_id(&gpui::font(family)).unwrap();
            // (text, two of its words from left to right on screen)
            for (text, words) in [
                ("الاولى الثانية", ["الثانية", "الاولى"]),
                ("שלום עולם", ["עולם", "שלום"]),
                ("笔记 الاولى الثانية", ["笔记", "الثانية"]),
                ("笔记 الاولى الثانية", ["الثانية", "الاولى"]),
                ("الاولى 笔记", ["笔记", "الاولى"]),
            ] {
                let spaces: Vec<usize> = text.char_indices().filter(|(_, c)| *c == ' ').flat_map(|(i, _)| [i, i + 1]).collect();
                for cuts in [vec![], spaces] {
                    let mut at = 0;
                    let runs: Vec<FontRun> = cuts.iter().copied().chain([text.len()]).map(|e| { let r = FontRun { font_id, len: e - at }; at = e; r }).collect();
                    let l = fonts.layout_line(text, px(14.), &runs);
                    let x: Vec<f32> = words.iter().map(|w| {
                        let start = text.find(w).unwrap();
                        let xs: Vec<f32> = l.runs.iter().flat_map(|r| r.glyphs.iter()).filter(|g| (start..start + w.len()).contains(&g.index)).map(|g| f32::from(g.position.x)).collect();
                        xs.iter().sum::<f32>() / xs.len().max(1) as f32
                    }).collect();
                    if x[0] >= x[1] { bad.push(format!("{family} {text:?} cuts {cuts:?}: {words:?} at {x:?}")); }
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn row_span_limits_the_clusters() {
        // Two rows of a wrapped right-to-left line, laid end to end.
        let text = "ابتث";
        let l = layout(&[(2, 0.), (0, 10.), (6, 20.), (4, 30.)], 40., text.len());
        assert_eq!(x_for_index(&l, text, px(0.)..px(20.), 0), Some(px(20.)));
        assert_eq!(x_for_index(&l, text, px(0.)..px(20.), 4), Some(px(0.)));
        assert_eq!(x_for_index(&l, text, px(20.)..px(40.), 4), Some(px(40.)));
    }

    #[test]
    fn ellipsis_keep_stops_at_whole_clusters() {
        // "ابتث": four 10pt Arabic letters, drawn right to left.
        let text = "ابتث";
        let l = layout(&[(6, 0.), (4, 10.), (2, 20.), (0, 30.)], 40., text.len());
        assert_eq!(ellipsis_keep(&l, text, px(25.), true), px(20.));
        assert_eq!(ellipsis_keep(&l, text, px(9.), true), px(0.));
        // Mixed LTR-first line "ab ابت": Latin on left, Arabic on right.
        let mixed = "ab ابت";
        let lm = layout(&[(0, 0.), (1, 10.), (2, 20.), (7, 30.), (5, 40.), (3, 50.)], 60., mixed.len());
        assert_eq!(ellipsis_keep(&lm, mixed, px(35.), false), px(30.));
        assert_eq!(ellipsis_keep(&lm, mixed, px(45.), false), px(40.));
    }
}

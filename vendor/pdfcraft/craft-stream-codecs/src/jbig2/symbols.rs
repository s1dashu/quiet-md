//! JBIG2 symbol coding, lossless: each distinct mark of an image (a group of black pixels that
//! touch, side by side or at a corner) is stored once, as a symbol in a symbol dictionary, and
//! text regions place a copy of it wherever it occurs. Marks too large to be symbols (rules,
//! frames, pictures) are left to a generic region beside them, and so, in [`encode`]'s second
//! plan, are marks that occur only once. Only exact copies share a symbol, so the image decodes to the
//! same bits. Written from the committee draft's 6.4 (the text region decoding procedure), 6.5
//! (the symbol dictionary decoding procedure), 7.4.2 and 7.4.3 (their segments) and Annex A (the
//! arithmetic integer coders).

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use super::{at_pixels, code_generic, generic_region, page_information, region_information, segment, segment_of};
use crate::mq::{Context, MqEncoder};

/// The longest side of a mark stored as a symbol. A larger one is left to the generic region.
const MAX_SYMBOL_SIDE: u32 = 256;

/// The most black runs looked at. Past it (halftones, noise) the image is left to generic coding,
/// which suits it better anyway; this bounds the memory the marks take.
const MAX_RUNS: usize = 1 << 20;

/// The most distinct marks sorted into symbols, and the most pixels their bitmaps may hold
/// together: past either the image is left to generic coding. These bound the memory they take.
pub(super) const MAX_SYMBOLS: usize = 1 << 16;
pub(super) const MAX_SYMBOL_PIXELS: usize = 1 << 24;

/// The most symbols one plan codes. `hayro-jbig2`, the decoder the Craft apps render JBIG2 with,
/// refuses a dictionary whose new and exported symbols pass 65,535 together, and a plan exports
/// every symbol it codes, so it refuses 32,768 or more; others may too, so a plan with more isn't
/// made.
pub(super) const MAX_CODED_SYMBOLS: usize = (1 << 15) - 1;

/// The most symbol instances one text region places. `hayro-jbig2`, the decoder the Craft apps render JBIG2 with,
/// refuses a text region of more than 10,000 (a page it then draws blank), so a page with more is
/// placed by several regions, each over a band of rows, all referring to the one dictionary.
const MAX_REGION_INSTANCES: usize = 10_000;

/// The most symbols a group's shared dictionary holds ([`encode_shared`]): half of what a page may
/// place, so each page keeps room for its own.
const MAX_SHARED_SYMBOLS: usize = MAX_CODED_SYMBOLS / 2;

// Segment numbers stay at most 256, so a referred-to one takes a byte (7.2.5): the shared
// dictionary, the page, its own dictionary, a text region for each MAX_REGION_INSTANCES of at most
// MAX_RUNS marks, and the generic region.
const _: () = assert!(MAX_RUNS.div_ceil(MAX_REGION_INSTANCES) + 4 <= 256);

/// The integer coders' ranges (Table A.1): how many 1 bits pick the range, how many bits give the
/// offset into it, and its first value. The last range has no 0 after its prefix.
const RANGES: [(u32, u32, u32); 6] = [(0, 2, 0), (1, 4, 4), (2, 6, 20), (3, 8, 84), (4, 12, 340), (5, 32, 4436)];

/// A run of black pixels on row `y`, from `x0` up to but not including `x1`.
#[derive(Clone, Copy, Debug)]
struct Run {
    y: u32,
    x0: u32,
    x1: u32,
}

/// A mark: its box (`x1` and `y1` just past it) and its runs, as a range of the run order
/// [`marks`] gives.
#[derive(Debug)]
struct Mark {
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
    runs: Range<usize>,
}

/// A distinct mark's bitmap, a byte a pixel (1 black), and how many marks are exact copies of it.
#[derive(Debug)]
struct Symbol {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    uses: u32,
}

/// An image's marks, sorted out: its black runs, its marks with the run order they index, the
/// distinct marks of at most [`MAX_SYMBOL_SIDE`] a side as symbols, each such mark as (its
/// symbol, the mark), and the marks too large to be symbols.
struct Page {
    runs: Vec<Run>,
    marks: Vec<Mark>,
    order: Vec<u32>,
    symbols: Vec<Symbol>,
    copies: Vec<(u32, u32)>,
    large: Vec<u32>,
}

/// A symbol instance (6.4.5): the symbol, and where its bottom-left pixel goes on the page, as S
/// (the column) and T (the row). `width` and `height` are the symbol's.
#[derive(Clone, Copy, Debug)]
struct Instance {
    id: u32,
    s: u32,
    t: u32,
    width: u32,
    height: u32,
}

/// A group of images coded by [`encode_shared`]: the globals' data, and each image's stream.
type SharedCoding = (Vec<u8>, Vec<Option<Vec<u8>>>);

/// The symbols of a group's shared dictionary, as one image's [`plan`] places them: the ID each of
/// the image's symbols has there, if it is there, and how many symbols that dictionary exports.
struct Shared {
    ids: Vec<Option<u32>>,
    count: u32,
}

/// `rows` rows of `columns` 1-bit PDF samples (black 0), symbol coded: the smaller of two plans,
/// every mark of at most [`MAX_SYMBOL_SIDE`] a side as a symbol, or only those with a copy.
/// `None` when neither plan has from two to [`MAX_CODED_SYMBOLS`] symbols, or the image is too
/// large or too busy to look at.
pub(super) fn encode(
    samples: &[u8],
    columns: u32,
    rows: u32,
    max_symbols: usize,
    max_symbol_pixels: usize,
    max_coded_symbols: usize,
) -> Option<Vec<u8>> {
    let page = page_with_limits(samples, columns, max_symbols, max_symbol_pixels)?;
    [1, 2].into_iter().filter_map(|copies| plan_within(&page, columns, rows, copies, None, None, max_coded_symbols)).min_by_key(Vec::len)
}

/// Images, each as [`encode`] takes one, symbol coded sharing one dictionary: the globals' data, a
/// symbol dictionary segment associated with no page (number 0) holding the distinct marks found
/// in more than one image, and each image's stream placing them from there, the smaller of
/// [`encode`]'s two plans for its other marks. The group's marks are held within the limits one
/// image's are ([`MAX_SYMBOLS`], [`MAX_SYMBOL_PIXELS`]): past them, later marks aren't shared. Past
/// [`MAX_SHARED_SYMBOLS`] shared marks, those in the most images are kept.
///
/// An image too large or too busy to look at, or that places none of the shared marks, gets `None`;
/// `None` overall when fewer than two marks are shared.
pub(super) fn encode_shared(images: &[(&[u8], u32, u32)]) -> Option<SharedCoding> {
    // The group's distinct marks, each with how many images hold it (as its uses), looked at an
    // image at a time.
    let mut table: Vec<Symbol> = Vec::new();
    let mut by_hash: HashMap<u64, Vec<u32>> = HashMap::new();
    let mut held = 0usize;
    for (samples, columns, _) in images {
        let Some(page) = page(samples, *columns) else { continue };
        // An image's symbols are distinct, so each counts an image once.
        for symbol in page.symbols {
            match find(&table, &by_hash, &symbol) {
                Some(t) => {
                    if let Some(s) = table.get_mut(t as usize) {
                        s.uses = s.uses.saturating_add(1);
                    }
                }
                None => {
                    let Some(more) = held.checked_add(symbol.pixels.len()).filter(|h| *h <= MAX_SYMBOL_PIXELS && table.len() < MAX_SYMBOLS) else {
                        continue;
                    };
                    held = more;
                    let t = u32::try_from(table.len()).ok()?;
                    by_hash.entry(fingerprint(&symbol)).or_default().push(t);
                    table.push(Symbol { uses: 1, ..symbol });
                }
            }
        }
    }
    let uses = |t: &u32| table.get(*t as usize).map_or(0, |s| s.uses);
    let mut shared: Vec<u32> = (0..u32::try_from(table.len()).ok()?).filter(|t| uses(t) >= 2).collect();
    if shared.len() < 2 {
        return None;
    }
    shared.sort_by_key(|t| std::cmp::Reverse(uses(t)));
    shared.truncate(MAX_SHARED_SYMBOLS);
    // The dictionary's order, as `plan` keeps it.
    shared.sort_by_key(|t| table.get(*t as usize).map(|s| (s.height, s.width)));
    let mut global = vec![None; table.len()];
    for (k, t) in shared.iter().enumerate() {
        if let Some(slot) = global.get_mut(*t as usize) {
            *slot = u32::try_from(k).ok();
        }
    }
    let symbols: Vec<&Symbol> = shared.iter().filter_map(|t| table.get(*t as usize)).collect();
    let mut globals = Vec::new();
    segment_of(&mut globals, 0, 0, 0, &[], true, &symbol_dictionary(&symbols)?);
    let count = u32::try_from(symbols.len()).ok()?;
    let streams = images
        .iter()
        .map(|(samples, columns, rows)| {
            let page = page(samples, *columns)?;
            let ids = page.symbols.iter().map(|s| find(&table, &by_hash, s).and_then(|t| global.get(t as usize).copied().flatten())).collect();
            let shared = Shared { ids, count };
            [1, 2].into_iter().filter_map(|copies| plan(&page, *columns, *rows, copies, None, Some(&shared))).min_by_key(Vec::len)
        })
        .collect();
    Some((globals, streams))
}

/// What sorts a symbol's bitmap ([`symbols`] and [`encode_shared`] look exact copies up by it).
fn fingerprint(s: &Symbol) -> u64 {
    let mut hasher = DefaultHasher::new();
    (s.width, s.height, &s.pixels).hash(&mut hasher);
    hasher.finish()
}

/// The index in `table` of the symbol with `s`'s bitmap, looked up by its [`fingerprint`].
fn find(table: &[Symbol], by_hash: &HashMap<u64, Vec<u32>>, s: &Symbol) -> Option<u32> {
    by_hash
        .get(&fingerprint(s))?
        .iter()
        .copied()
        .find(|t| table.get(*t as usize).is_some_and(|t| (t.width, t.height) == (s.width, s.height) && t.pixels == s.pixels))
}

/// The image's marks and symbols; `None` past the limits above.
fn page(samples: &[u8], columns: u32) -> Option<Page> {
    page_with_limits(samples, columns, MAX_SYMBOLS, MAX_SYMBOL_PIXELS)
}

fn page_with_limits(samples: &[u8], columns: u32, max_symbols: usize, max_symbol_pixels: usize) -> Option<Page> {
    let width = usize::try_from(columns).ok()?;
    let stride = width.div_ceil(8);
    if stride == 0 {
        return None;
    }
    let runs = black_runs(samples, width, stride)?;
    let (marks, order) = marks(&runs);
    let mut page = Page { runs, marks, order, symbols: Vec::new(), copies: Vec::new(), large: Vec::new() };
    symbols(&mut page, max_symbols, max_symbol_pixels)?;
    Some(page)
}

/// The black runs of each row (0 samples), row by row and left to right; `None` past [`MAX_RUNS`].
fn black_runs(samples: &[u8], width: usize, stride: usize) -> Option<Vec<Run>> {
    let black = |row: &[u8], x: usize| row.get(x / 8).is_some_and(|b| b & (0x80 >> (x % 8)) == 0);
    let mut runs = Vec::new();
    for (y, row) in samples.chunks_exact(stride).enumerate() {
        let y = u32::try_from(y).ok()?;
        let mut x = 0;
        while x < width {
            // Whole white bytes at once.
            if x % 8 == 0 && row.get(x / 8) == Some(&0xFF) {
                x += 8;
                continue;
            }
            if !black(row, x) {
                x += 1;
                continue;
            }
            let start = x;
            while x < width && black(row, x) {
                x += 1;
            }
            if runs.len() == MAX_RUNS {
                return None;
            }
            runs.push(Run { y, x0: u32::try_from(start).ok()?, x1: u32::try_from(x).ok()? });
        }
    }
    Some(runs)
}

/// The marks the runs make, in the order their first runs come (so from the top), and the run
/// order: the runs' indexes, mark by mark, each mark's in row order.
fn marks(runs: &[Run]) -> (Vec<Mark>, Vec<u32>) {
    // Union–find over the runs; a set's root is its first run, as the larger root always joins
    // the smaller. Runs on adjacent rows join when they overlap, counting a corner.
    let mut parent: Vec<u32> = (0..runs.len()).map(|i| i as u32).collect();
    let (mut above, mut above_at, mut above_y): (&[Run], usize, Option<u32>) = (&[], 0, None);
    let mut at = 0;
    for row in runs.chunk_by(|a, b| a.y == b.y) {
        let y = row.first().map(|r| r.y);
        if above_y.and_then(|a| a.checked_add(1)) == y {
            let mut i = 0;
            for (j, b) in row.iter().enumerate() {
                while above.get(i).is_some_and(|a| a.x1 < b.x0) {
                    i += 1;
                }
                let mut k = i;
                while above.get(k).is_some_and(|a| a.x0 <= b.x1) {
                    union(&mut parent, above_at + k, at + j);
                    k += 1;
                }
            }
        }
        (above, above_at, above_y) = (row, at, y);
        at += row.len();
    }
    let mut mark_of = vec![0u32; runs.len()];
    let mut marks: Vec<Mark> = Vec::new();
    let mut counts: Vec<usize> = Vec::new();
    for (i, r) in runs.iter().enumerate() {
        let root = find_root(&mut parent, i);
        let m = if root == i {
            marks.push(Mark { x0: r.x0, x1: r.x1, y0: r.y, y1: r.y.saturating_add(1), runs: 0..0 });
            counts.push(0);
            marks.len() - 1
        } else {
            mark_of.get(root).map_or(0, |m| *m as usize)
        };
        if let Some(slot) = mark_of.get_mut(i) {
            *slot = m as u32;
        }
        if let (Some(mark), Some(count)) = (marks.get_mut(m), counts.get_mut(m)) {
            mark.x0 = mark.x0.min(r.x0);
            mark.x1 = mark.x1.max(r.x1);
            mark.y1 = mark.y1.max(r.y.saturating_add(1));
            *count += 1;
        }
    }
    let mut next = 0;
    for (mark, count) in marks.iter_mut().zip(&counts) {
        mark.runs = next..next + count;
        next += count;
    }
    let mut order = vec![0u32; runs.len()];
    let mut fill: Vec<usize> = marks.iter().map(|m| m.runs.start).collect();
    for (i, m) in mark_of.iter().enumerate() {
        if let Some(n) = fill.get_mut(*m as usize) {
            if let Some(slot) = order.get_mut(*n) {
                *slot = i as u32;
            }
            *n += 1;
        }
    }
    (marks, order)
}

/// The root of `i`'s set, halving the path to it as it goes. Parents are never above their
/// children, so the walk ends.
fn find_root(parent: &mut [u32], mut i: usize) -> usize {
    loop {
        let Some(&p) = parent.get(i) else { return i };
        let p = p as usize;
        if p == i {
            return i;
        }
        let grandparent = parent.get(p).copied().unwrap_or(p as u32);
        if let Some(slot) = parent.get_mut(i) {
            *slot = grandparent;
        }
        i = grandparent as usize;
    }
}

fn union(parent: &mut [u32], a: usize, b: usize) {
    let (a, b) = (find_root(parent, a), find_root(parent, b));
    if let Some(slot) = parent.get_mut(a.max(b)) {
        *slot = a.min(b) as u32;
    }
}

/// Each mark's own pixels in its box: those of its runs, not of other marks the box overlaps.
fn pixels(mark: &Mark, runs: &[Run], order: &[u32]) -> Vec<u8> {
    // A mark's box holds its runs, so these don't go below 0; a symbol is at most 256 a side.
    let width = mark.x1.saturating_sub(mark.x0) as usize;
    let height = mark.y1.saturating_sub(mark.y0) as usize;
    let mut pixels = vec![0u8; width * height];
    for r in order.get(mark.runs.clone()).unwrap_or_default().iter().filter_map(|i| runs.get(*i as usize)) {
        let row = r.y.saturating_sub(mark.y0) as usize * width;
        let from = row + r.x0.saturating_sub(mark.x0) as usize;
        let to = row + r.x1.saturating_sub(mark.x0) as usize;
        pixels.get_mut(from..to).unwrap_or_default().fill(1);
    }
    pixels
}

/// Sorts the marks into symbols: exact copies share one. `None` past [`MAX_SYMBOLS`] or
/// [`MAX_SYMBOL_PIXELS`].
fn symbols(page: &mut Page, max_symbols: usize, max_symbol_pixels: usize) -> Option<()> {
    let mut by_hash: HashMap<u64, Vec<u32>> = HashMap::new();
    let mut kept = 0usize;
    for (m, mark) in page.marks.iter().enumerate() {
        let m = u32::try_from(m).ok()?;
        let (width, height) = (mark.x1.saturating_sub(mark.x0), mark.y1.saturating_sub(mark.y0));
        if width > MAX_SYMBOL_SIDE || height > MAX_SYMBOL_SIDE {
            page.large.push(m);
            continue;
        }
        let symbol = Symbol { width, height, pixels: pixels(mark, &page.runs, &page.order), uses: 0 };
        let symbols = &mut page.symbols;
        let id = match find(symbols, &by_hash, &symbol) {
            Some(id) => id,
            None => {
                kept = kept.checked_add(symbol.pixels.len())?;
                if kept > max_symbol_pixels || symbols.len() == max_symbols {
                    return None;
                }
                let id = u32::try_from(symbols.len()).ok()?;
                by_hash.entry(fingerprint(&symbol)).or_default().push(id);
                symbols.push(symbol);
                id
            }
        };
        if let Some(s) = symbols.get_mut(id as usize) {
            s.uses = s.uses.saturating_add(1);
        }
        page.copies.push((id, m));
    }
    Some(())
}

/// One plan's stream: the symbols with at least `copies` uses in a symbol dictionary, text
/// regions placing them (in strips of 2^`log_strips` rows, or whichever size codes smallest), and
/// the other marks in a generic region. `None` with fewer than two such symbols (their IDs would
/// take no bits at all, SBSYMCODELEN 0, a corner of the standard left alone here) or more than
/// [`MAX_CODED_SYMBOLS`].
///
/// With `shared`, the symbols a group's dictionary holds are placed from there, whatever their uses
/// here, and the page's own dictionary holds only the others (none, when it has none), as
/// [`encode_shared`] writes them; `None` too for a page that places none of the shared ones.
fn plan(page: &Page, columns: u32, rows: u32, copies: u32, log_strips: Option<u32>, shared: Option<&Shared>) -> Option<Vec<u8>> {
    plan_within(page, columns, rows, copies, log_strips, shared, MAX_CODED_SYMBOLS)
}

/// [`plan`] coding at most `max` symbols.
fn plan_within(page: &Page, columns: u32, rows: u32, copies: u32, log_strips: Option<u32>, shared: Option<&Shared>, max: usize) -> Option<Vec<u8>> {
    let symbol = |s: u32| page.symbols.get(s as usize);
    let global = |s: u32| shared.and_then(|g| g.ids.get(s as usize).copied().flatten());
    let globals = shared.map_or(0, |g| g.count);
    // The dictionary's order (6.5.5): height classes from the shortest, each narrowest first.
    let mut kept: Vec<u32> =
        (0..page.symbols.len() as u32).filter(|s| global(*s).is_none() && symbol(*s).is_some_and(|s| s.uses >= copies)).collect();
    let count = usize::try_from(globals).ok()?.checked_add(kept.len())?;
    if !(2..=max).contains(&count) {
        return None;
    }
    kept.sort_by_key(|s| symbol(*s).map(|s| (s.height, s.width)));
    // The shared symbols' IDs come first, as their dictionary is referred to first (Table 31's
    // SBSYMS).
    let mut id: Vec<Option<u32>> = (0..page.symbols.len() as u32).map(global).collect();
    for (k, s) in kept.iter().enumerate() {
        if let Some(slot) = id.get_mut(*s as usize) {
            *slot = u32::try_from(k).ok().and_then(|k| k.checked_add(globals));
        }
    }
    let mut instances = Vec::new();
    let mut left = page.large.clone();
    for (s, m) in &page.copies {
        match (id.get(*s as usize).copied().flatten(), page.marks.get(*m as usize), symbol(*s)) {
            (Some(id), Some(mark), Some(symbol)) => {
                instances.push(Instance { id, s: mark.x0, t: mark.y1.saturating_sub(1), width: symbol.width, height: symbol.height })
            }
            _ => left.push(*m),
        }
    }
    if shared.is_some() && !instances.iter().any(|i| i.id < globals) {
        return None;
    }
    let kept: Vec<&Symbol> = kept.iter().filter_map(|s| symbol(*s)).collect();
    let dictionary = if kept.is_empty() { None } else { Some(symbol_dictionary(&kept)?) };
    let count = u32::try_from(count).ok()?;
    // Bands of at most MAX_REGION_INSTANCES, from the top.
    instances.sort_by_key(|i| (i.t, i.s));
    let mut regions = Vec::new();
    for band in instances.chunks_mut(MAX_REGION_INSTANCES) {
        let top = band.iter().map(|i| i.t.saturating_add(1).saturating_sub(i.height)).min()?;
        let height = band.iter().map(|i| i.t).max()?.checked_sub(top)?.checked_add(1)?;
        regions.push(match log_strips {
            Some(l) => text_region(band, count, columns, top, height, l)?,
            None => (0..4).filter_map(|l| text_region(band, count, columns, top, height, l)).min_by_key(Vec::len)?,
        });
    }
    let mut out = Vec::new();
    // The shared dictionary is segment 0, in the globals, and a segment refers only to lower
    // numbers (7.2.5): the page's own follow it.
    let mut number = u32::from(shared.is_some());
    segment(&mut out, number, 48, &[], false, &page_information(columns, rows));
    number += 1;
    let mut dictionaries: Vec<u8> = shared.map(|_| 0).into_iter().collect();
    if let Some(dictionary) = &dictionary {
        segment(&mut out, number, 0, &[], true, dictionary);
        dictionaries.push(u8::try_from(number).ok()?);
        number += 1;
    }
    for (k, text) in regions.iter().enumerate() {
        // The dictionaries stay retained for the next region, until the last (7.2.4).
        let refers_to: Vec<(u8, bool)> = dictionaries.iter().map(|n| (*n, k + 1 < regions.len())).collect();
        segment(&mut out, number, 7, &refers_to, false, text);
        number += 1;
    }
    if !left.is_empty() {
        segment(&mut out, number, 39, &[], false, &leftover_region(&left, page)?);
    }
    Some(out)
}

/// A symbol dictionary segment's data (7.4.2) defining `symbols` (in dictionary order) and
/// exporting them all: arithmetic coded, no refinement or aggregation, each bitmap a generic
/// region with template 0, its nominal AT pixels and no typical prediction (Table 16), the
/// bitmaps sharing one set of contexts.
fn symbol_dictionary(symbols: &[&Symbol]) -> Option<Vec<u8>> {
    let count = u32::try_from(symbols.len()).ok()?;
    let mut data = vec![0, 0];
    at_pixels(&mut data);
    data.extend_from_slice(&count.to_be_bytes());
    data.extend_from_slice(&count.to_be_bytes());
    let mut mq = MqEncoder::new();
    let mut contexts: Vec<Context> = vec![0; 1 << 16];
    let (mut iadh, mut iadw, mut iaex) = (IntCoder::new(), IntCoder::new(), IntCoder::new());
    let mut height = 0;
    for class in symbols.chunk_by(|a, b| a.height == b.height) {
        let h = class.first()?.height;
        iadh.encode(&mut mq, Some(int(i64::from(h) - i64::from(height))?));
        height = h;
        let mut width = 0;
        for s in class {
            iadw.encode(&mut mq, Some(int(i64::from(s.width) - i64::from(width))?));
            width = s.width;
            let w = s.width as usize;
            code_generic(&mut mq, &mut contexts, w, s.height as usize, false, |y, row| {
                let line = s.pixels.get(y * w..).unwrap_or_default();
                row.iter_mut().zip(line).for_each(|(p, v)| *p = *v);
            });
        }
        iadw.encode(&mut mq, None);
    }
    // The export flags (6.5.10): a run of no symbols not exported, then a run of all of them.
    iaex.encode(&mut mq, Some(0));
    iaex.encode(&mut mq, Some(int(i64::from(count))?));
    data.extend_from_slice(&mq.finish());
    Some(data)
}

/// An immediate lossless text region segment's data (7.4.3) placing `instances` in the band of
/// `height` rows from row `top` (which holds them): arithmetic coded, no refinement, strips of
/// 2^`log_strips` rows, each symbol's bottom-left pixel at (S, T) (REFCORNER BOTTOMLEFT, so a
/// line's letters share their T), not transposed, OR, default pixel 0, SBDSOFFSET 0. Sorts
/// `instances` into strips, each left to right.
fn text_region(instances: &mut [Instance], symbols: u32, columns: u32, top: u32, height: u32, log_strips: u32) -> Option<Vec<u8>> {
    // LOGSBSTRIPS has two bits: strips of 1, 2, 4 or 8 rows.
    if log_strips > 3 {
        return None;
    }
    let strips = 1i64 << log_strips;
    // T counts from the band's top row.
    let t = |i: &Instance| i.t.saturating_sub(top);
    instances.sort_by_key(|i| (t(i) >> log_strips, i.s));
    let mut data = Vec::new();
    region_information(&mut data, columns, height, 0, top);
    data.extend_from_slice(&((log_strips as u16) << 2).to_be_bytes());
    data.extend_from_slice(&u32::try_from(instances.len()).ok()?.to_be_bytes());
    // SBSYMCODELEN (Table 31): ⌈log2 SBNUMSYMS⌉.
    let length = symbols.checked_next_power_of_two()?.trailing_zeros();
    let mut ids: Vec<Context> = vec![0; 1 << length];
    let (mut iadt, mut iafs, mut iads, mut iait) = (IntCoder::new(), IntCoder::new(), IntCoder::new(), IntCoder::new());
    let mut mq = MqEncoder::new();
    // The initial STRIPT (6.4.5 step 2) is 0, so each strip's delta T is its first row over the
    // strip size, from the strip before.
    iadt.encode(&mut mq, Some(0));
    let (mut strip_t, mut first_s) = (0i64, 0i64);
    for strip in instances.chunk_by(|a, b| t(a) >> log_strips == t(b) >> log_strips) {
        let first = i64::from(t(strip.first()?) >> log_strips << log_strips);
        iadt.encode(&mut mq, Some(int((first - strip_t) / strips)?));
        strip_t = first;
        let mut cur_s = 0;
        for (k, instance) in strip.iter().enumerate() {
            let s = i64::from(instance.s);
            if k == 0 {
                iafs.encode(&mut mq, Some(int(s - first_s)?));
                first_s = s;
            } else {
                iads.encode(&mut mq, Some(int(s - cur_s)?));
            }
            if strips > 1 {
                iait.encode(&mut mq, Some(int(i64::from(t(instance)) - strip_t)?));
            }
            encode_id(&mut mq, &mut ids, length, instance.id);
            // The next S counts from this symbol's last column (6.4.5 step 3c x).
            cur_s = s + i64::from(instance.width) - 1;
        }
        iads.encode(&mut mq, None);
    }
    data.extend_from_slice(&mq.finish());
    Some(data)
}

/// A generic region segment's data holding the marks `left`, over their box.
fn leftover_region(left: &[u32], page: &Page) -> Option<Vec<u8>> {
    let left: Vec<&Mark> = left.iter().filter_map(|m| page.marks.get(*m as usize)).collect();
    let x0 = left.iter().map(|m| m.x0).min()?;
    let y0 = left.iter().map(|m| m.y0).min()?;
    let x1 = left.iter().map(|m| m.x1).max()?;
    let y1 = left.iter().map(|m| m.y1).max()?;
    let (width, height) = (x1.saturating_sub(x0) as usize, y1.saturating_sub(y0) as usize);
    let stride = width.div_ceil(8);
    // Packed, 1 for black: no larger than the image's own samples.
    let mut packed = vec![0u8; stride.checked_mul(height)?];
    for mark in &left {
        for r in page.order.get(mark.runs.clone()).unwrap_or_default().iter().filter_map(|i| page.runs.get(*i as usize)) {
            let row = r.y.saturating_sub(y0) as usize * stride;
            for x in r.x0.saturating_sub(x0) as usize..r.x1.saturating_sub(x0) as usize {
                if let Some(b) = packed.get_mut(row + x / 8) {
                    *b |= 0x80 >> (x % 8);
                }
            }
        }
    }
    let mut mq = MqEncoder::new();
    let mut contexts: Vec<Context> = vec![0; 1 << 16];
    code_generic(&mut mq, &mut contexts, width, height, true, |y, row| {
        let line = packed.get(y * stride..).unwrap_or_default();
        for (x, p) in row.iter_mut().enumerate() {
            *p = u8::from(line.get(x / 8).is_some_and(|b| b & (0x80 >> (x % 8)) != 0));
        }
    });
    Some(generic_region(u32::try_from(width).ok()?, u32::try_from(height).ok()?, x0, y0, &mq.finish()))
}

fn int(v: i64) -> Option<i32> {
    i32::try_from(v).ok()
}

/// An arithmetic integer coder other than IAID (A.2): its 512 contexts, indexed by PREV.
struct IntCoder([Context; 512]);

impl IntCoder {
    fn new() -> Self {
        IntCoder([0; 512])
    }

    /// Codes `value`, or OOB for `None`.
    fn encode(&mut self, mq: &mut MqEncoder, value: Option<i32>) {
        for (cx, d) in decisions(value) {
            if let Some(state) = self.0.get_mut(cx) {
                mq.encode(state, d);
            }
        }
    }
}

/// The decisions that code `value`, or OOB for `None`, with their contexts (A.2, Table A.1): the
/// sign, the prefix that picks the range, then the offset into it, most significant bit first;
/// OOB is a negative 0. Each decision's context is PREV: a leading 1 and the decisions before it,
/// at most the last eight once there are more.
fn decisions(value: Option<i32>) -> Vec<(usize, bool)> {
    let (negative, magnitude) = value.map_or((true, 0), |v| (v < 0, v.unsigned_abs()));
    let (ones, bits, first) =
        RANGES.into_iter().find(|(_, bits, first)| *bits == 32 || u64::from(magnitude) < u64::from(*first) + (1 << bits)).unwrap_or(RANGES[5]);
    let offset = magnitude - first;
    let mut d = vec![negative];
    d.extend(std::iter::repeat_n(true, ones as usize));
    if ones < 5 {
        d.push(false);
    }
    d.extend((0..bits).rev().map(|i| offset >> i & 1 == 1));
    let mut prev = 1usize;
    d.into_iter()
        .map(|bit| {
            let cx = prev;
            prev = if prev < 256 { prev << 1 | usize::from(bit) } else { ((prev << 1 | usize::from(bit)) & 511) | 256 };
            (cx, bit)
        })
        .collect()
}

/// Codes symbol ID `id` in `length` bits, most significant first, through IAID (A.3): each
/// decision's context is a leading 1 and all the bits before it.
fn encode_id(mq: &mut MqEncoder, contexts: &mut [Context], length: u32, id: u32) {
    let mut prev = 1usize;
    for i in (0..length).rev() {
        let d = id >> i & 1 == 1;
        if let Some(state) = contexts.get_mut(prev) {
            mq.encode(state, d);
        }
        prev = prev << 1 | usize::from(d);
    }
}


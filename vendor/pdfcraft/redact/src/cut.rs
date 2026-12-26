//! quiet: what a redaction leaves of a drawing. PdfCraft removes a path whole when any of it lies
//! under a mark, which takes a page's coloured ground, a table's rules or a chart with it. Here a
//! path is cut: its fill clipped to the page less the marks, its lines broken where they enter one.
//! What is written back holds only points outside the marks, so nothing of what was under them
//! stays in the file, clipped away or otherwise.

use pdfcraft_content::{Matrix, Op, contains, overlaps};
use pdfcraft_cos::Object;

type Pt = (f64, f64);
/// Cut lines stay this far off a mark, in points.
const OFF: f64 = 0.02;
/// Past this much work a path is removed whole, as PdfCraft does.
const MOST: usize = 400_000;

/// One subpath, flat, in page space.
pub(crate) struct Sub { pub pts: Vec<Pt>, pub closed: bool }

/// The path's subpaths with its curves made lines. `None`: something in it can't be read.
pub(crate) fn flat(path: &[Op], ctm: &Matrix) -> Option<Vec<Sub>> {
    let mut out: Vec<Sub> = Vec::new();
    // where the path is, in its own space, and where its subpath began
    let (mut at, mut from) = ((0., 0.), (0., 0.));
    let mut fresh = true;
    let to = |p: Pt| ctm.apply(p.0, p.1);
    let line = |out: &mut Vec<Sub>, fresh: &mut bool, at: Pt, p: Pt| {
        if std::mem::take(fresh) { out.push(Sub { pts: vec![to(at)], closed: false }) }
        if let Some(s) = out.last_mut() { s.pts.push(to(p)) }
    };
    for op in path {
        match op.op.as_slice() {
            b"m" => { let [x, y] = op.nums::<2>()?; (at, from, fresh) = ((x, y), (x, y), true) }
            b"l" => { let [x, y] = op.nums::<2>()?; line(&mut out, &mut fresh, at, (x, y)); at = (x, y) }
            o @ (b"c" | b"v" | b"y") => {
                let (a, b, c) = if o == b"c" { let [x1, y1, x2, y2, x3, y3] = op.nums::<6>()?; ((x1, y1), (x2, y2), (x3, y3)) }
                    else { let [x1, y1, x2, y2] = op.nums::<4>()?; if o == b"v" { (at, (x1, y1), (x2, y2)) } else { ((x1, y1), (x2, y2), (x2, y2)) } };
                let [p0, p1, p2, p3] = [at, a, b, c].map(to);
                let long = (p1.0 - p0.0).hypot(p1.1 - p0.1) + (p2.0 - p1.0).hypot(p2.1 - p1.1) + (p3.0 - p2.0).hypot(p3.1 - p2.1);
                if !long.is_finite() { return None }
                let n = (long.sqrt() * 3.).ceil().clamp(4., 96.) as usize;
                let start = at;
                for i in 1..=n {
                    let t = i as f64 / n as f64;
                    let u = 1. - t;
                    let mix = |v: [f64; 4]| u * u * u * v[0] + 3. * u * u * t * v[1] + 3. * u * t * t * v[2] + t * t * t * v[3];
                    let p = (mix([start.0, a.0, b.0, c.0]), mix([start.1, a.1, b.1, c.1]));
                    line(&mut out, &mut fresh, at, p);
                    at = p;
                }
            }
            b"re" => {
                let [x, y, w, h] = op.nums::<4>()?;
                out.push(Sub { pts: [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(to).to_vec(), closed: true });
                (at, from, fresh) = ((x, y), (x, y), true);
            }
            b"h" => { if !fresh && let Some(s) = out.last_mut() { s.closed = true } (at, fresh) = (from, true) }
            b"W" | b"W*" => {}
            _ => return None,
        }
    }
    out.iter().flat_map(|s| &s.pts).all(|p| p.0.is_finite() && p.1.is_finite()).then_some(out)
}

/// `area` less `rects`, as boxes that don't overlap: bands across, each between the tops and bottoms
/// of the marks, cut where a mark crosses it.
fn left(area: [f64; 4], rects: &[[f64; 4]]) -> Vec<[f64; 4]> {
    let rects: Vec<[f64; 4]> = rects.iter().map(|r| [r[0] - OFF, r[1] - OFF, r[2] + OFF, r[3] + OFF]).filter(|r| overlaps(*r, area, 0.)).collect();
    let mut ys: Vec<f64> = rects.iter().flat_map(|r| [r[1], r[3]]).filter(|y| *y > area[1] && *y < area[3]).chain([area[1], area[3]]).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup();
    let mut out = Vec::new();
    for (y0, y1) in ys.iter().zip(ys.iter().skip(1)) {
        let mid = (y0 + y1) / 2.;
        let mut across: Vec<[f64; 4]> = rects.iter().filter(|r| r[1] < mid && r[3] > mid).copied().collect();
        across.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut x = area[0];
        for r in across { if r[0] > x { out.push([x, *y0, r[0], *y1]) } x = x.max(r[2]) }
        if x < area[2] { out.push([x, *y0, area[2], *y1]) }
    }
    out
}

/// The part of a filled outline inside `b` (Sutherland and Hodgman's).
fn within(pts: &[Pt], b: [f64; 4]) -> Vec<Pt> {
    let mut pts = pts.to_vec();
    for (axis, limit, keep_over) in [(0, b[0], true), (0, b[2], false), (1, b[1], true), (1, b[3], false)] {
        let v = |p: &Pt| if axis == 0 { p.0 } else { p.1 };
        let inside = |p: &Pt| if keep_over { v(p) >= limit } else { v(p) <= limit };
        let cross = |p: &Pt, q: &Pt| { let t = (limit - v(p)) / (v(q) - v(p)); if axis == 0 { (limit, p.1 + t * (q.1 - p.1)) } else { (p.0 + t * (q.0 - p.0), limit) } };
        let Some(last) = pts.last().copied() else { return pts };
        let (mut out, mut was) = (Vec::with_capacity(pts.len() + 4), last);
        for p in &pts {
            if inside(p) != inside(&was) { out.push(cross(&was, p)) }
            if inside(p) { out.push(*p) }
            was = *p;
        }
        pts = out;
    }
    pts
}

/// Where the line from `p` to `q` is inside `r`, as parts of its length.
fn inside(p: Pt, q: Pt, r: [f64; 4]) -> Option<(f64, f64)> {
    let (mut a, mut b) = (0f64, 1f64);
    for (from, by, lo, hi) in [(p.0, q.0 - p.0, r[0], r[2]), (p.1, q.1 - p.1, r[1], r[3])] {
        if by == 0. { if from <= lo || from >= hi { return None } continue }
        let (t, u) = ((lo - from) / by, (hi - from) / by);
        (a, b) = (a.max(t.min(u)), b.min(t.max(u)));
    }
    (a < b).then_some((a, b))
}

fn op(name: &str, v: &[f64]) -> Op { Op::new(name, v.iter().map(|v| Object::Real((v * 1e5).round() / 1e5)).collect()) }

fn draw(pts: &[Pt], closed: bool, back: &Matrix, out: &mut Vec<Op>) {
    for (i, p) in pts.iter().enumerate() { let (x, y) = back.apply(p.0, p.1); out.push(op(if i == 0 { "m" } else { "l" }, &[x, y])) }
    if closed { out.push(Op::new("h", vec![])) }
}

fn bounds(subs: &[Sub]) -> Option<[f64; 4]> {
    subs.iter().flat_map(|s| &s.pts).fold(None, |b: Option<[f64; 4]>, p| Some(b.map_or([p.0, p.1, p.0, p.1], |b| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)])))
}

/// The outline of `subs`' fill less `rects`, to be filled by the rule the whole was.
pub(crate) fn fill(subs: &[Sub], rects: &[[f64; 4]], ctm: &Matrix) -> Option<Vec<Op>> {
    let back = ctm.invert()?;
    let mut out = Vec::new();
    let Some(b) = bounds(subs) else { return Some(out) };
    let cells = left(b, rects);
    if cells.len().saturating_mul(subs.iter().map(|s| s.pts.len()).sum::<usize>()) > MOST { return None }
    for c in cells {
        for s in subs {
            let p = within(&s.pts, c);
            if p.len() > 2 { draw(&p, true, &back, &mut out) }
        }
    }
    Some(out)
}

/// The lines of `subs`, a pen's width of `pad` to each side, where they are clear of `rects`.
pub(crate) fn stroke(subs: &[Sub], rects: &[[f64; 4]], pad: f64, ctm: &Matrix) -> Option<Vec<Op>> {
    let back = ctm.invert()?;
    let near: Vec<[f64; 4]> = rects.iter().map(|r| [r[0] - pad - OFF, r[1] - pad - OFF, r[2] + pad + OFF, r[3] + pad + OFF]).collect();
    if near.len().saturating_mul(subs.iter().map(|s| s.pts.len()).sum::<usize>()) > MOST { return None }
    let mut out = Vec::new();
    for s in subs {
        let ends: Vec<Pt> = s.pts.iter().copied().chain(s.closed.then(|| s.pts.first().copied()).flatten()).collect();
        let mut runs: Vec<Vec<Pt>> = vec![Vec::new()];
        let mut whole = true;
        for (p, q) in ends.iter().zip(ends.iter().skip(1)) {
            let mut gone: Vec<(f64, f64)> = near.iter().filter_map(|r| inside(*p, *q, *r)).collect();
            gone.sort_by(|a, b| a.0.total_cmp(&b.0));
            let at = |t: f64| (p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1));
            let mut t = 0.;
            for (a, b) in gone.into_iter().chain([(1., 1.)]) {
                if a > t || (a == 1. && t < 1.) {
                    if let Some(run) = runs.last_mut() { if run.is_empty() { run.push(at(t)) } run.push(at(a)) }
                }
                if a < 1. { whole = false; if runs.last().is_some_and(|r| !r.is_empty()) { runs.push(Vec::new()) } t = f64::max(t, b) }
            }
        }
        // a dot, drawn by a round pen
        if ends.len() == 1 && let Some(p) = ends.first() && !near.iter().any(|r| contains(*r, [p.0, p.1, p.0, p.1], 0.)) { draw(&[*p, *p], false, &back, &mut out) }
        if whole && s.closed { draw(&s.pts, true, &back, &mut out) } else { for r in runs.iter().filter(|r| r.len() > 1) { draw(r, false, &back, &mut out) } }
    }
    Some(out)
}

/// Whether any of `subs`, filled or drawn along, is inside `r`.
pub(crate) fn touches(subs: &[Vec<Pt>], fills: bool, r: [f64; 4]) -> bool {
    let r = [r[0] + 0.01, r[1] + 0.01, r[2] - 0.01, r[3] - 0.01];
    if r[0] >= r[2] || r[1] >= r[3] { return true }
    let mid = ((r[0] + r[2]) / 2., (r[1] + r[3]) / 2.);
    subs.iter().any(|s| {
        let close = (fills && s.len() > 1).then(|| Some((*s.last()?, *s.first()?))).flatten();
        let mut turns = 0i32;
        for (p, q) in s.iter().copied().zip(s.iter().skip(1).copied()).chain(close) {
            if !(p.0.is_finite() && p.1.is_finite() && q.0.is_finite() && q.1.is_finite()) || inside(p, q, r).is_some() { return true }
            if (p.1 > mid.1) != (q.1 > mid.1) && p.0 + (mid.1 - p.1) / (q.1 - p.1) * (q.0 - p.0) > mid.0 { turns += if q.1 > p.1 { 1 } else { -1 } }
        }
        // no line of it crosses the mark, so its middle speaks for all of it
        fills && turns != 0
    })
}

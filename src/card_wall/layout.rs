//! Where each card of a 卡片墙 goes. The 瀑布流 deals its pictures from the first to the shortest
//! column, so one more at the front deals every other again; a wall gets one more at the front with
//! each ⌘↩. Here the oldest is dealt first and each newer one is laid on top of the shortest
//! column: a new card only pushes its own column down, and no card changes column.
use rustc_hash::FxHashMap;

/// Each card's column, kept while the wall has as many columns: by its id.
#[derive(Default)]
pub(crate) struct Deal { cols: usize, of: FxHashMap<String, usize>,
    /// Dealt from the first on, so they read in order across the columns: any order but newest first.
    across: bool }

pub(crate) struct Placed {
    /// Each card's x, y, width and height from the area's top left, as `ids` were given.
    pub rects: Vec<[f32; 4]>,
    pub height: f32,
}

impl Deal {
    pub fn new(across: bool) -> Self { Self { across, ..Default::default() } }

    /// `ids`: newest first, `h` their heights. `first`: the height of the blank card, which heads
    /// the first column. A card keeps the column it has; one without takes the shortest.
    pub fn place(&mut self, ids: &[&str], h: &[f32], first: f32, cols: usize, col_w: f32, gap: f32) -> Placed {
        if self.cols != cols { self.of.clear(); self.cols = cols; }
        let mut run = vec![0f32; cols];
        run[0] = first + gap;
        // those already dealt weigh in before a new one looks for the shortest
        for (id, h) in ids.iter().zip(h) { if let Some(c) = self.of.get(*id) { run[*c] += h + gap; } }
        let n = ids.len();
        for i in 0..n {
            let i = if self.across { i } else { n - 1 - i };
            let (id, h) = (&ids[i], &h[i]);
            if self.of.contains_key(*id) { continue }
            let c = (0..cols).min_by(|a, b| run[*a].total_cmp(&run[*b])).unwrap_or(0);
            run[c] += h + gap;
            self.of.insert(id.to_string(), c);
        }
        if self.of.len() > ids.len() * 2 + 64 {
            let live: rustc_hash::FxHashSet<&str> = ids.iter().copied().collect();
            self.of.retain(|id, _| live.contains(id.as_str()));
        }
        let mut y = vec![0f32; cols];
        y[0] = first + gap;
        let rects = ids.iter().zip(h).map(|(id, h)| {
            let c = self.of[*id];
            let r = [c as f32 * (col_w + gap), y[c], col_w, *h];
            y[c] += h + gap;
            r
        }).collect();
        Placed { rects, height: (y.into_iter().fold(0., f32::max) - gap).max(first) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_new_card_moves_no_other_to_another_column() {
        let names: Vec<String> = (0..60).map(|i| format!("c{i}")).collect();
        let high = |i: usize| 60. + (i * 37 % 200) as f32;
        let mut deal = Deal::default();
        let mut was: FxHashMap<&str, f32> = Default::default();
        for n in 1..=60 {
            let ids: Vec<&str> = (0..n).rev().map(|i| names[i].as_str()).collect();
            let hs: Vec<f32> = (0..n).rev().map(high).collect();
            let p = deal.place(&ids, &hs, 100., 4, 240., 14.);
            for (id, r) in ids.iter().zip(&p.rects) { if let Some(x) = was.get(id) { assert_eq!(*x, r[0], "{id}"); } }
            // the new one is at the top of its column (under the blank card in the first)
            assert_eq!(p.rects[0][1], if p.rects[0][0] == 0. { 114. } else { 0. });
            was = ids.iter().zip(&p.rects).map(|(id, r)| (*id, r[0])).collect();
        }
    }

    #[test]
    fn columns_end_about_level_and_nothing_overlaps() {
        let names: Vec<String> = (0..200).map(|i| format!("c{i}")).collect();
        let ids: Vec<&str> = names.iter().map(String::as_str).collect();
        let hs: Vec<f32> = (0..200).map(|i| 60. + (i * 53 % 240) as f32).collect();
        let p = Deal::default().place(&ids, &hs, 100., 5, 240., 14.);
        let mut ends = [100f32; 5];
        ends[1..].fill(-14.);
        for r in &p.rects { let c = (r[0] / 254.) as usize; assert_eq!(r[1], ends[c] + 14.); ends[c] = r[1] + r[3]; }
        let (lo, hi) = (ends.iter().copied().fold(f32::MAX, f32::min), ends.iter().copied().fold(0., f32::max));
        assert!(hi - lo < 320., "{ends:?}");
    }

    #[test]
    fn dealt_across_the_first_ones_head_the_columns() {
        let mut d = Deal::new(true);
        let p = d.place(&["a", "b", "c", "d"], &[50.; 4], 100., 3, 100., 10.);
        assert_eq!(p.rects.iter().map(|r| (r[0], r[1])).collect::<Vec<_>>(), [(110., 0.), (220., 0.), (110., 60.), (220., 60.)]);
    }

    #[test]
    fn a_card_that_grows_or_goes_leaves_the_others_columns() {
        let mut d = Deal::default();
        let a = d.place(&["c", "b", "a"], &[50., 50., 50.], 100., 3, 100., 10.);
        let b = d.place(&["c", "b", "a"], &[400., 50., 50.], 100., 3, 100., 10.);
        for (x, y) in a.rects.iter().zip(&b.rects) { assert_eq!(x[0], y[0]); }
        let c = d.place(&["c", "a"], &[400., 50.], 100., 3, 100., 10.);
        assert_eq!((c.rects[0][0], c.rects[1][0]), (a.rects[0][0], a.rects[2][0]));
    }
}

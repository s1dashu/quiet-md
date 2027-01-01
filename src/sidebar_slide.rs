//! The sidebar slides in both motion modes unless the system requests reduced motion.
//! Lay out the page at its final width once, then move it with the sidebar edge.

use std::time::Duration;
use web_time::Instant;

const SLIDE: Duration = Duration::from_millis(180);

/// A slide under way: towards `open`, from `from` of the sidebar showing (a toggle half way turns round there).
#[derive(Clone, Copy)]
pub struct Slide { pub(crate) open: bool, pub(crate) from: f32, pub(crate) since: Instant }

impl Slide {
    pub(crate) fn start(open: bool, previous: Option<Self>, now: Instant, reduced: bool) -> Option<Self> {
        if reduced { return None }
        let from = previous.and_then(|s| s.out(now - s.since)).unwrap_or(if open { 0. } else { 1. });
        Some(Self { open, from, since: now })
    }

    /// How much of the sidebar shows (0 to 1) `t` after it began; None once it is there.
    pub(crate) fn out(&self, t: Duration) -> Option<f32> {
        if t >= SLIDE { return None }
        let k = t.as_secs_f32() / SLIDE.as_secs_f32();
        let e = 1. - (1. - k).powi(3);
        Some(self.from + (if self.open { 1. } else { 0. } - self.from) * e)
    }
}

/// Where the page and the sidebar are drawn from where they are laid out, `out` of `w` showing: closing, the
/// page has the whole window already and starts `w` to the right; opening, it starts where it was without it.
pub fn shift(open: bool, out: f32, w: f32) -> f32 { (w * (out - if open { 1. } else { 0. })).round() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_motion_slides_and_reverses_without_a_jump() {
        let now = Instant::now();
        let opening = Slide::start(true, None, now, false).unwrap();
        let elapsed = Duration::from_millis(60);
        let visible = opening.out(elapsed).unwrap();
        let closing = Slide::start(false, Some(opening), now + elapsed, false).unwrap();
        assert_eq!(closing.out(Duration::ZERO), Some(visible));
        assert_eq!(280. + shift(true, visible, 280.), shift(false, closing.from, 280.));
        for open in [true, false] {
            assert!(Slide::start(open, Some(opening), now + elapsed, true).is_none());
        }
    }

    #[test]
    fn slides_from_where_it_is_to_where_it_goes() {
        let at = |open, from, ms| Slide { open, from, since: Instant::now() }.out(Duration::from_millis(ms));
        assert_eq!((at(true, 0., 0), at(false, 1., 0)), (Some(0.), Some(1.)));
        // ends exactly there, with no frame after
        assert_eq!((at(true, 0., 180), at(false, 1., 5000)), (None, None));
        // only ever towards its end
        for open in [true, false] {
            let v: Vec<f32> = (0..18).map(|i| at(open, 0.4, i * 10).unwrap()).collect();
            assert_eq!(v[0], 0.4);
            assert!(v.windows(2).all(|p| if open { p[1] > p[0] } else { p[1] < p[0] }) && v.iter().all(|x| (0. ..=1.).contains(x)), "{v:?}");
        }
    }

    /// The first frame looks like the one before the toggle, the last like the one after: no jump at either end.
    #[test]
    fn the_page_starts_where_it_was() {
        let w = 280.;
        // opening: laid out at `w`, drawn at 0; closing: laid out at 0, drawn at `w`
        assert_eq!((w + shift(true, 0., w), shift(false, 1., w)), (0., w));
        assert_eq!((shift(true, 1., w), shift(false, 0., w)), (0., 0.));
        // turned round half way, the page stays where it is
        assert_eq!(w + shift(true, 0.5, w), shift(false, 0.5, w));
    }
}

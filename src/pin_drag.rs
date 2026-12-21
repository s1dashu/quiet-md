//! 置顶's rows dragged into an order of their own (`fdl_core::pins`), as the tree's rows are
//! (`sidebar_drag`): a press opens the page unless it moves, the row lifts and follows the
//! pointer up and down, the others make room, and the drop writes the moved pin's key alone
//! (the first among pins from before 置顶 had an order places them all). One ⌘Z puts it back.

use crate::design::motion::{Fade, Spring};
use gpui::{prelude::FluentBuilder, *};
use rustc_hash::FxHashMap;
use std::{cell::RefCell, rc::Rc};
use web_time::Instant;

pub(crate) const PITCH: f32 = crate::sidebar::ROW_H + crate::sidebar::ROW_GAP;

pub(crate) struct PinDrag {
    pub(crate) id: String,
    /// 置顶's order when it was picked up.
    pub(crate) order: Vec<String>,
    pub(crate) start: Point<Pixels>,
    pub(crate) at: Point<Pixels>,
    /// The pointer from the row's top left.
    pub(crate) offset: Point<Pixels>,
    pub(crate) left: Pixels,
    pub(crate) width: Pixels,
    pub(crate) started: bool,
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) lift: Fade,
}

#[derive(Default)]
pub(crate) struct PinRows {
    pub active: Option<PinDrag>,
    /// Each row's place as laid out last frame (before it is moved aside), by id.
    pub(crate) laid: Rc<RefCell<FxHashMap<String, Bounds<Pixels>>>>,
    /// How far each row stands from its place: making room, or settling after a drop.
    pub(crate) springs: FxHashMap<String, Spring<1>>,
    pub(crate) last_frame: Option<Instant>,
}

/// Where the row picked up at `from` goes when its middle is at `y`, among rows whose
/// middles are `mids` (in order, its own included): before the first of the others below it.
pub(crate) fn slot(mids: &[f32], from: usize, y: f32) -> usize {
    mids.iter().enumerate().filter(|(i, m)| *i != from && **m < y).count()
}

/// How far row `i` moves aside while the one picked up at `from` is held over slot `to`.
pub(crate) fn aside(i: usize, from: usize, to: usize) -> f32 {
    if from < to && i > from && i <= to { -PITCH } else if to < from && i >= to && i < from { PITCH } else { 0. }
}

impl PinRows {
    /// A press on row `id` of 置顶 (in `order`) at `at`: a click unless it moves.
    pub(crate) fn arm(&mut self, id: &str, order: Vec<String>, at: Point<Pixels>) -> bool {
        let Some(from) = order.iter().position(|x| x == id) else { return false };
        let Some(b) = self.laid.borrow().get(id).copied() else { return false };
        self.active = Some(PinDrag { id: id.to_string(), order, start: at, at, offset: at - b.origin, left: b.left(), width: b.size.width,
            started: false, from, to: from, lift: Fade::new(0., 520., 24.) });
        true
    }

    /// The pointer at `at`, the button down: the row held follows it, lifting once it has moved
    /// 4pt (and there is another to trade places with). None while it hasn't; else whether it
    /// lifted just now.
    pub(crate) fn move_to(&mut self, at: Point<Pixels>) -> Option<bool> {
        let d = self.active.as_mut()?;
        d.at = at;
        let mut lifted = false;
        if !d.started {
            if d.order.len() < 2 || f32::from(at.x - d.start.x).hypot(f32::from(at.y - d.start.y)) < 4. { return None; }
            d.started = true; d.lift.to = 1.;
            lifted = true;
        }
        let laid = self.laid.borrow();
        let mids: Vec<f32> = d.order.iter().map(|id| laid.get(id).map_or(f32::MAX, |b| f32::from(b.center().y))).collect();
        d.to = slot(&mids, d.from, f32::from(at.y - d.offset.y) + crate::sidebar::ROW_H / 2.);
        Some(lifted)
    }

    /// The press let go without moving: the row it clicked.
    pub(crate) fn click(&mut self) -> Option<String> {
        let id = self.active.as_ref().filter(|d| !d.started).map(|d| d.id.clone())?;
        self.active = None;
        Some(id)
    }

    /// Let go (or Esc, `cancel`): the row settles into its new place from where it was let go, the
    /// others standing where they made room. None when nothing was held; else 置顶's order now and
    /// whether it changed.
    pub(crate) fn drop(&mut self, cancel: bool) -> Option<Option<Vec<String>>> {
        let d = self.active.take()?;
        if !d.started { return Some(None); }
        let to = if cancel { d.from } else { d.to };
        let mut order = d.order.clone();
        let id = order.remove(d.from);
        order.insert(to, id.clone());
        let laid = self.laid.borrow().clone();
        // The others stand where they made room, which is their new place.
        self.springs.clear();
        let top = laid.get(&d.order[0]).map_or(0., |b| f32::from(b.top()));
        let mut s = Spring::new([f32::from(d.at.y - d.offset.y) - (top + to as f32 * PITCH)]);
        s.target = [0.];
        self.springs.insert(id, s);
        Some((to != d.from).then_some(order))
    }

    /// Steps the rows' springs for this frame: each row's offset by id, and whether any is still moving.
    pub(crate) fn offsets(&mut self, ids: &[String]) -> (Vec<f32>, bool) {
        let now = crate::design::motion::now();
        let dt = self.last_frame.replace(now).map_or(1. / 120., |last| now.duration_since(last).as_secs_f32().min(0.032));
        let held = self.active.as_ref().filter(|d| d.started).map(|d| (d.from, d.to));
        let mut moving = false;
        if let Some(d) = self.active.as_mut() { moving |= d.lift.step(dt); }
        let springs = &mut self.springs;
        let out = ids.iter().enumerate().map(|(i, id)| {
            let target = held.map_or(0., |(from, to)| aside(i, from, to));
            let s = springs.entry(id.clone()).or_insert_with(|| Spring::new([0.]));
            s.target = [target];
            if !crate::prefs::motion_high() { s.p = [target]; s.v = [0.]; }
            moving |= s.step(dt);
            s.p[0]
        }).collect();
        self.springs.retain(|id, _| ids.contains(id));
        if !moving { self.last_frame = None; }
        (out, moving)
    }

    /// A 置顶 row in place: its laid-out place recorded, moved aside by `off`, hidden while it is the one held.
    pub(crate) fn row(&self, id: &str, off: f32, row: impl IntoElement) -> Div {
        let laid = self.laid.clone();
        let key = id.to_string();
        let held = self.active.as_ref().is_some_and(|d| d.started && d.id == id);
        div().relative()
            .child(canvas(move |b, _, _| { laid.borrow_mut().insert(key.clone(), b); }, |_, _, _, _| {}).absolute().inset_0())
            .child(div().relative().top(px(off)).when(held, |d| d.opacity(0.)).child(row))
    }

    /// The row held, lifted: its id, its box (x, y, width) and how far it has lifted.
    pub(crate) fn held(&self) -> Option<(String, [f32; 3], f32)> {
        let d = self.active.as_ref().filter(|d| d.started)?;
        Some((d.id.clone(), [f32::from(d.left), f32::from(d.at.y - d.offset.y), f32::from(d.width)], d.lift.p.max(0.)))
    }
}

#[cfg(test)]
mod tests {
    use super::{PITCH, aside, slot};

    #[test]
    fn a_held_pin_lands_where_its_middle_is() {
        let mids = [15., 45., 75., 105.];
        // picked up second, held over the fourth's middle and past it
        assert_eq!(slot(&mids, 1, 50.), 1);
        assert_eq!(slot(&mids, 1, 80.), 2);
        assert_eq!(slot(&mids, 1, 200.), 3);
        assert_eq!(slot(&mids, 3, 0.), 0);
        // the rows between make room, toward where it came from
        assert_eq!([0, 1, 2, 3].map(|i| aside(i, 1, 3)), [0., 0., -PITCH, -PITCH]);
        assert_eq!([0, 1, 2, 3].map(|i| aside(i, 3, 0)), [PITCH, PITCH, PITCH, 0.]);
    }
}

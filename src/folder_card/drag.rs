//! A card or list row carried on a folder page, the state's side: picked up, moved, let go,
//! the others making room, the carried paper's flight. The window says what is under it
//! (the level shown, a pane's edge) and does what a drop asks (`DragEnd`).
use super::{CHIP_H, CHIP_W, CardDrag, FolderCards, FolderFx, MINI_H, MINI_W, SPRING, aim_reorder, drag_order};
use crate::design::motion::Spring;
use crate::store::Entry;
use gpui::{prelude::FluentBuilder, *};
use std::collections::HashSet;
use web_time::Instant;

/// What letting go of a carried card asks of the window.
pub(crate) enum DragEnd {
    /// Nothing carried, or nothing to do.
    Nothing,
    /// The carried card flies back to its place.
    Back,
    /// 手动排序: `id` into the gap, before `before` (the end when `None`).
    Reorder { id: String, before: Option<String> },
    /// Into `folder` (its card took it, or the touch-opened folder's page).
    Into { id: String, folder: String, opened: bool },
}

/// How a card is picked up: what the window knows of the page under it.
pub(crate) struct Pickup {
    /// Shown as a list (a row is carried as its face).
    pub list: bool,
    /// A folder's card (no 正文): carried as its row's face.
    pub folder_card: bool,
    /// 手动排序: the level's ids in order, the gaps a drop can take; empty otherwise.
    pub order: Vec<String>,
    /// A folder carried: it and every folder inside it, which cannot take it.
    pub excluded: HashSet<String>,
}

impl FolderCards {
    /// The card's bounds, kept for picking it up (and for the flight back).
    pub(crate) fn record_card(&self, id: &str) -> impl IntoElement + use<> {
        let (record, id) = (self.bounds.clone(), id.to_string());
        canvas(move |b, _, _| { record.borrow_mut().insert(id.clone(), b); }, |_, _, _, _| {}).absolute().inset_0()
    }

    /// A card or list row pressed on a folder page: armed, carried once it moves 5pt. Dropped on
    /// a folder's middle it goes inside; under 手动排序, put anywhere else it takes the gap the
    /// others opened for it (Finder's icon view: the half of a card the pointer is on says
    /// before or after it).
    pub(crate) fn arm(&mut self, id: &str, at: Point<Pixels>, p: Pickup) {
        let Some(origin) = self.bounds.borrow().get(id).copied() else { return };
        let grab = (((at.x - origin.left()) / origin.size.width).clamp(0., 1.), ((at.y - origin.top()) / origin.size.height).clamp(0., 1.));
        let r = [f32::from(origin.left()), f32::from(origin.top()), f32::from(origin.size.width), f32::from(origin.size.height)];
        let slots: Vec<_> = { let placed = self.slots.borrow(); p.order.into_iter().map(|k| { let b = placed.get(&k).copied(); (k, b) }).collect() };
        let target = slots.iter().position(|(k, _)| k == id).unwrap_or(0);
        // the ways up of pages left behind
        self.ups.borrow_mut().clear();
        let chip = p.list || p.folder_card;
        self.drag = Some(CardDrag { id: id.to_string(), start: at, at, started: false, grab, origin, rect: Spring::new(r), over: None, returning: false, last: None, slots, target, chip, list: p.list, touch: false, excluded: p.excluded, dwell: None, into: None, up: None });
    }

    /// Touch: what `arm` picked up, carried at once (no pointer to move 5pt first). Says whether it did.
    pub(crate) fn lift(&mut self) -> bool {
        self.drag.as_mut().map(|d| { d.started = true; d.touch = true; }).is_some()
    }

    /// The pointer moving before the drag starts; true when it just started (5pt away).
    pub(crate) fn track_press(&mut self, ev: &MouseMoveEvent) -> bool {
        if !self.drag.as_ref().is_some_and(|d| !d.started) { return false }
        if ev.pressed_button != Some(MouseButton::Left) { self.drag = None; return false; }
        let Some(d) = self.drag.as_mut() else { return false };
        d.at = ev.position;
        if f32::from(d.at.x - d.start.x).hypot(f32::from(d.at.y - d.start.y)) >= 5. { d.started = true; true } else { false }
    }

    /// A folder that would take what is carried (its card or list row lights up).
    pub(crate) fn drop_over(&self, id: &str) -> bool {
        self.drag.as_ref().is_some_and(|d| d.started && !d.returning && d.over.as_deref() == Some(id))
    }

    /// `id` is the one carried (its place an empty slot).
    pub(crate) fn dragging(&self, id: &str) -> bool { self.drag.as_ref().is_some_and(|d| d.started && d.id == id) }

    /// Touch: a carried card is held on `folder`'s way up: it lights up.
    pub(crate) fn up_lit(&self, folder: &str) -> bool {
        self.drag.as_ref().is_some_and(|d| d.started && !d.returning && d.up.as_ref().is_some_and(|u| u.0 == folder))
    }

    /// Touch: `folder`'s way up (「‹」, a path's folder), which a carried card held on goes back to.
    pub(crate) fn up_target(&self, folder: &str) -> impl IntoElement + use<> {
        let (ups, key) = (self.ups.clone(), folder.to_string());
        canvas(move |b, _, _| { ups.borrow_mut().insert(key.clone(), b); }, |_, _, _, _| {}).absolute().inset_0()
    }

    /// How far `id` stands from its own place in the drag's order (0 when nothing is reordered).
    fn offset(&self, id: &str) -> [f32; 2] {
        let Some(d) = self.drag.as_ref().filter(|d| d.started && !d.returning && !d.slots.is_empty()) else { return [0., 0.] };
        let (Some(from), Some(to)) = (d.slots.iter().position(|(k, _)| k == id), drag_order(d).iter().position(|k| *k == id)) else { return [0., 0.] };
        match (d.slots[from].1, d.slots.get(to).and_then(|s| s.1)) {
            (Some(a), Some(b)) => [f32::from(b.left() - a.left()), f32::from(b.top() - a.top())],
            _ => [0., 0.],
        }
    }

    /// A card or list row in its layout place, moved aside by its spring while a drag reorders;
    /// `lit`: the keyboard's cursor item (`page_keys`).
    pub(crate) fn motion(&self, id: &str, child: AnyElement, lit: bool) -> AnyElement {
        let target = self.offset(id);
        let now = crate::design::motion::now();
        let mut motions = self.motion.borrow_mut();
        let (spring, last) = motions.entry(id.to_string()).or_insert((Spring::new([0., 0.]), now));
        spring.target = target;
        let dt = now.duration_since(*last).as_secs_f32().min(0.032);
        *last = now;
        let moving = spring.step(dt);
        let [x, y] = spring.p;
        if !moving && target == [0., 0.] { motions.remove(id); }
        let (slots, key) = (self.slots.clone(), id.to_string());
        div().relative().w_full().min_w_0()
            .child(canvas(move |b, _, _| { slots.borrow_mut().insert(key.clone(), b); }, move |_, _, window, _| if moving { window.request_animation_frame(); }).absolute().inset_0())
            .child(div().relative().left(px(x)).top(px(y)).child(child)
                .when(lit, |d| d.child(crate::design::focus::ring(crate::ui::ROW_RADIUS + 4.))))
            .into_any_element()
    }

    /// The layout changed under the springs (a drop reordered the page, or took the carried
    /// card away): each keeps where it is drawn, measured from its new place.
    fn settle(&self, order: &[&str]) {
        let Some(d) = self.drag.as_ref() else { return };
        let mut motions = self.motion.borrow_mut();
        for (to, id) in order.iter().enumerate() {
            let (Some(from), Some((spring, _))) = (d.slots.iter().position(|(k, _)| k == id), motions.get_mut(*id)) else { continue };
            if let (Some(a), Some(b)) = (d.slots[from].1, d.slots.get(to).and_then(|s| s.1)) {
                spring.p[0] -= f32::from(b.left() - a.left()); spring.p[1] -= f32::from(b.top() - a.top());
            }
            spring.target = [0., 0.];
        }
    }

    /// The carried card moved to `at`, over the level `shown`; `pages`: held by a pane's edge or on
    /// a strip, where it would open (not into a folder, nor among the others). True when it is carried.
    pub(crate) fn move_to(&mut self, at: Point<Pixels>, shown: &[Entry], pages: bool) -> bool {
        let Some(d) = self.drag.as_ref().filter(|d| d.started && !d.returning) else { return false };
        // Only folders on the page now: bounds linger for cards of pages left behind; never into
        // itself or a folder inside it.
        let takes = |id: &str| id != d.id && !d.excluded.contains(id) && shown.iter().any(|e| e.id == id && e.meta.folder.is_some() && e.note.is_none() && !e.meta.is_gallery());
        let (over, target) = if d.slots.is_empty() {
            (shown.iter().filter(|e| takes(&e.id)).find(|e| self.bounds.borrow().get(&e.id).is_some_and(|b| b.contains(&at))).map(|e| e.id.clone()), None)
        } else { aim_reorder(d, at, &takes) };
        // Touch: a way up under the finger (never one into itself or a folder inside it).
        let up = if d.touch { self.ups.borrow().iter().find(|(k, b)| b.contains(&at) && **k != d.id && !d.excluded.contains(*k)).map(|(k, _)| k.clone()) } else { None };
        let (over, target) = if pages { (None, d.slots.iter().position(|(k, _)| *k == d.id)) } else { (over, target) };
        let Some(d) = self.drag.as_mut() else { return false };
        d.at = at;
        if let Some(t) = target { d.target = t; }
        if up.as_ref() != d.up.as_ref().map(|u| &u.0) {
            if up.is_some() { crate::platform::haptic(crate::platform::Haptic::Light); }
            d.up = up.map(|k| (k, Instant::now()));
        }
        if over != d.over {
            // The folder notices: a small dip as its mouth opens.
            if let Some(f) = over.as_ref().and_then(|k| self.fx.get_mut(k)) { f.dip.v -= 1.6; }
            // Touch: a tick as the card snaps to a folder, and the wait before it opens starts.
            if over.is_some() { crate::platform::haptic(crate::platform::Haptic::Light); }
            d.dwell = over.clone().filter(|_| d.touch).map(|k| (k, Instant::now()));
            d.over = over;
        }
        true
    }

    /// The carried card, if it is carried and not on its way back.
    pub(crate) fn carried(&self) -> Option<String> { self.drag.as_ref().filter(|d| d.started && !d.returning).map(|d| d.id.clone()) }

    /// Let go: where it goes. The springs settle from where things are drawn, and a card
    /// handed to a folder slides in behind its glass.
    pub(crate) fn end(&mut self) -> DragEnd {
        let Some(d) = self.drag.as_ref().filter(|d| d.started && !d.returning) else { self.drag = None; return DragEnd::Nothing };
        let target = d.over.clone().and_then(|f| self.bounds.borrow().get(&f).copied().map(|b| (f, b)));
        let source = d.slots.iter().position(|(k, _)| *k == d.id);
        if target.is_none() && source.is_some_and(|s| s != d.target) {
            // 手动排序: into the gap. The others stay where they are drawn; the card
            // comes down from where the carried one was let go.
            let (id, order) = (d.id.clone(), drag_order(d).into_iter().map(str::to_string).collect::<Vec<_>>());
            let before = order.iter().skip_while(|k| **k != id).nth(1).cloned();
            let [x, y, ..] = d.rect.p;
            let landing = d.slots.get(d.target).and_then(|s| s.1).map(|b| [x - f32::from(b.left()), y - f32::from(b.top())]);
            self.settle(&order.iter().map(String::as_str).collect::<Vec<_>>());
            if let Some(p) = landing { self.motion.borrow_mut().insert(id.clone(), (Spring::from_to(p, [0., 0.]), Instant::now())); }
            self.drag = None;
            return DragEnd::Reorder { id, before };
        }
        // Let go on the page of a folder it opened (touch, held over that folder): it goes in there.
        if target.is_none() && let Some(into) = d.into.clone() {
            let id = d.id.clone();
            self.drag = None;
            return DragEnd::Into { id, folder: into, opened: true };
        }
        let Some((folder, b)) = target else {
            // Not over a folder, nor moved: the carried one flies back and becomes the card again.
            if let Some(d) = self.drag.as_mut() { d.returning = true; d.rect.target = rest_rect(d); }
            return DragEnd::Back;
        };
        let id = d.id.clone();
        // Hand the paper to the folder where it is; it slides in behind the glass.
        let [x, y, w, h] = d.rect.p;
        let local = [x - f32::from(b.left()), y - f32::from(b.top()), w, h];
        // The others close the gap it leaves, from where they are drawn.
        let rest: Vec<String> = d.slots.iter().map(|(k, _)| k.clone()).filter(|k| *k != id).collect();
        self.settle(&rest.iter().map(String::as_str).collect::<Vec<_>>());
        self.drag = None;
        let fx = self.fx.entry(folder.clone()).or_insert_with(FolderFx::new);
        fx.arrival = Some((id.clone(), Spring::new(local)));
        fx.front = Some(id.clone());
        fx.dip.v += 5.5;
        DragEnd::Into { id, folder, opened: false }
    }

    /// Touch: the folder a card has been held over (or the way up held) long enough to open
    /// under it, as Finder's spring-loaded folders do; frames keep coming while it waits.
    pub(crate) fn spring_due(&mut self, window: &mut Window) -> Option<String> {
        let d = self.drag.as_ref()?;
        // Held on 「‹」 or a path's folder: back up there, again and again while it stays.
        let (folder, since) = d.up.clone().or_else(|| d.dwell.clone().filter(|(k, _)| d.over.as_ref() == Some(k)))?;
        if SPRING - since.elapsed().as_secs_f32() > 0. { window.request_animation_frame(); return None; }
        log::info!("touch: card held over folder {folder}: opening it");
        if let Some(f) = self.fx.get_mut(&folder) { f.dip.v += 4.; }
        crate::platform::haptic(crate::platform::Haptic::Medium);
        // The ways up are drawn again for the page opened: the one held now goes a level further.
        self.ups.borrow_mut().clear();
        Some(folder)
    }

    /// Touch: `folder` (from `spring_due`) opened, or not: the drag goes on there (only into a
    /// folder from then on, or into the opened folder itself where it is let go). True when it did.
    pub(crate) fn sprung(&mut self, folder: String, opened: bool) -> bool {
        let Some(d) = self.drag.as_mut() else { return false };
        d.dwell = None;
        d.up = None;
        if !opened { return false }
        // The page under it is another: no gap among the cards left behind, nothing held over yet.
        d.slots.clear();
        d.target = 0;
        d.over = None;
        d.into = Some(folder);
        true
    }

    /// One frame of the carried paper's flight toward the pointer (drawn toward the folder under
    /// it, `folder`'s bounds), or back home: (still moving, on its way back, its rect, its id, a chip).
    pub(crate) fn fly(&mut self, folder: Option<Bounds<Pixels>>) -> Option<(bool, bool, [f32; 4], String, bool)> {
        let now = crate::design::motion::now();
        let d = self.drag.as_mut().filter(|d| d.started)?;
        let dt = d.last.map_or(1. / 120., |t| now.duration_since(t).as_secs_f32().min(0.032));
        d.last = Some(now);
        if !d.returning {
            // The size a paper has inside a folder, from pickup to drop; a row's face, a chip's.
            let (w, h) = if d.chip { (CHIP_W.min(f32::from(d.origin.size.width)), CHIP_H) } else { (MINI_W, MINI_H) };
            let grab_x = if d.chip { (d.grab.0 * f32::from(d.origin.size.width)).min(w - 24.).max(24.) / w } else { d.grab.0 };
            let (mut x, mut y) = (f32::from(d.at.x) - grab_x * w, f32::from(d.at.y) - if d.chip { 0.5 } else { d.grab.1 } * h);
            if let Some(b) = folder {
                // Drawn toward the folder's mouth, held just above the glass (a list row: toward its row).
                let (fx, fy) = if d.list { (x, f32::from(b.center().y) - h / 2.) } else { (f32::from(b.center().x) - w / 2., f32::from(b.top()) + 0.56 * f32::from(b.size.height) - h) };
                x += (fx - x) * 0.45; y += (fy - y) * 0.45;
            }
            d.rect.target = [x, y, w, h];
        }
        let moving = d.rect.step(dt);
        Some((moving, d.returning, d.rect.p, d.id.clone(), d.chip))
    }

    /// The time since the last frame of the flight, for the edge scroll.
    pub(crate) fn frame_dt(&self) -> f32 {
        self.drag.as_ref().and_then(|d| d.last).map_or(1. / 120., |t| crate::design::motion::now().duration_since(t).as_secs_f32().min(0.032))
    }
}

/// Where the carried one flies back to: its card, or its row's face over its row.
fn rest_rect(d: &CardDrag) -> [f32; 4] {
    let o = d.origin;
    if !d.chip { return [f32::from(o.left()), f32::from(o.top()), f32::from(o.size.width), f32::from(o.size.height)]; }
    let w = CHIP_W.min(f32::from(o.size.width));
    let x = f32::from(o.left()) + if d.list { 0. } else { (f32::from(o.size.width) - w) / 2. };
    [x, f32::from(o.top()) + (f32::from(o.size.height) - CHIP_H) / 2., w, CHIP_H]
}

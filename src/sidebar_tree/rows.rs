//! The tree's rows as the sidebar lays them out: built from the library (kept until it, the order
//! or the open folders change), where a row carried or files dragged in would land, and every
//! row's springs stepped for a frame into what is drawn (`Laid`), drawn by `rows_view`.
use super::Sidebar;
use crate::design::motion::{Fade, HOVER_IN, HOVER_OUT, HOVER_SWITCH, QUICK, SHOW, Spring, VANISH};
use crate::sidebar_drag::{DWELL, Drag, Drawer, Leaving, PITCH, Pill, Row, RowCache, RowFx, animate_folding, faded, group_gaps, row_face, slot_depth, takes_drop, top_slot, vx};
use crate::sidebar_drop::SidebarDropAt;
use crate::store::Entry;
use crate::theme::{self, Theme};
use gpui::{prelude::FluentBuilder, *};
use rustc_hash::FxHashMap;
use std::{collections::HashSet, rc::Rc};
use web_time::Instant;

/// A row drawn this frame: where, how far faded in and shown, clipped to which drawer's band.
pub(crate) struct LaidRow {
    pub(crate) row: Row,
    pub(crate) at: [f32; 3],
    pub(crate) fx: RowFx,
    /// Selected, checked or taking a drop: no hover wash.
    pub(crate) quiet: bool,
    pub(crate) band: Option<(f32, f32)>,
    pub(crate) reveal: f32,
}

/// What the tree draws this frame, back to front, once every spring has stepped (`Sidebar::step`).
pub(crate) struct Laid {
    height: f32,
    bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    measured: Rc<std::cell::Cell<Pixels>>,
    scroll: ScrollHandle,
    leaving: Vec<(Rc<Entry>, [f32; 3], f32)>,
    closing: Vec<(Rc<Entry>, [f32; 3], (f32, f32), f32)>,
    zone: Option<([f32; 4], f32)>,
    dwell: Option<([f32; 3], f32)>,
    pill: Option<([f32; 3], f32, Option<(f32, f32)>)>,
    slot: Option<([f32; 3], f32)>,
    /// The rows on screen, landing cards last.
    pub(crate) rows: Vec<LaidRow>,
    /// Something is still on its way: draw another frame.
    pub(crate) moving: bool,
}

impl Sidebar {
    /// The tree's rows as shown (folded folders' insides left out), each with its depth; while a
    /// row is carried, without it and what is inside it.
    pub(crate) fn rows(&self, entries: &crate::entries::Entries, key: (u64, u64), order: crate::page_order::Order, overrides: Rc<crate::page_order::FolderSorts>, folders_only: bool) -> Rc<Vec<Row>> {
        let mut c = self.drag.rows.borrow_mut();
        // 文件夹级排序 travels with the rows: a new map (`set_override`) is a new `Rc`.
        if c.folders_only != folders_only || c.key != key || c.order != Some(order) || !Rc::ptr_eq(&c.overrides, &overrides) || c.expanded != self.expanded {
            // a 卡片墙 is one row: its cards are on the wall
            let walls: HashSet<&str> = entries.iter().filter(|e| e.meta.wall).map(|e| e.id.as_str()).collect();
            c.rows = crate::tree::Tree::with_overrides(entries, Some(order), Some(&overrides)).rows(|id| self.expanded.contains(id) && !walls.contains(id)).into_iter()
                .filter(|(e, _)| !folders_only || e.meta.folder.is_some())
                .map(|(e, depth)| Row { entry: Rc::new(crate::tree::face(e)), depth }).collect::<Vec<_>>().into();
            // A folder's 正文 is its own row, not something inside it.
            let notes: HashSet<&str> = entries.iter().filter_map(|e| e.note.as_deref()).collect();
            let parents = entries.iter().filter(|e| (!folders_only || e.meta.folder.is_some()) && !notes.contains(e.id.as_str())).filter_map(|e| e.meta.parent.clone()).filter(|p| !walls.contains(p.as_str())).collect();
            let mut by_id: Vec<usize> = (0..c.rows.len()).collect();
            by_id.sort_by(|&a, &b| c.rows[a].entry.id.cmp(&c.rows[b].entry.id));
            *c = RowCache { folders_only, by_id: by_id.into(), key, order: Some(order), overrides, expanded: self.expanded.clone(), rows: std::mem::take(&mut c.rows), parents };
        }
        let Some(drag) = self.drag.active.as_ref().filter(|d| d.started) else { return c.rows.clone() };
        Rc::new(c.rows.iter().filter(|r| !drag.excluded.contains(&r.entry.id)).cloned().collect())
    }

    /// Whether row `id` opens (a folder, a page with child pages).
    pub(crate) fn opens(&self, id: &str, entries: &crate::entries::Entries) -> bool {
        self.drag.has_children(id) || entries.iter().any(|e| e.id == id && e.meta.folder.is_some())
    }

    /// Row `i`'s box in the window as last laid out, the list scrolled as it is now.
    pub(crate) fn row_box(&self, i: usize, rows: &[Row]) -> Option<Bounds<Pixels>> {
        let g = group_gaps(rows);
        let b = self.drag.bounds.get()?;
        let top = b.top() + (self.list_scroll.offset().y - self.drag.measured_offset.get()) + px(i as f32 * PITCH + g.get(i + 1).copied().unwrap_or(0.));
        Some(Bounds::new(point(b.left(), top), size(b.size.width, px(crate::sidebar::ROW_H))))
    }

    /// Scrolls the list so row `i` shows whole.
    pub(crate) fn reveal_row(&self, i: usize, rows: &[Row]) {
        let (Some(r), sb) = (self.row_box(i, rows), self.list_scroll.bounds()) else { return };
        let mut o = self.list_scroll.offset();
        if r.top() < sb.top() { o.y += sb.top() - r.top(); } else if r.bottom() > sb.bottom() { o.y -= r.bottom() - sb.bottom(); } else { return }
        self.list_scroll.set_offset(o);
    }

    /// A row lifted and carried.
    pub(crate) fn carrying(&self) -> bool { self.drag.active.as_ref().is_some_and(|d| d.started) }

    /// The row pressed and not yet dragged: the one a release now clicks.
    pub(crate) fn pressed(&self) -> Option<&str> { self.drag.active.as_ref().filter(|d| !d.started).map(|d| d.id.as_str()) }

    /// A press on row `id` at `at`, ready to carry it (`excluded`: it and what is inside it).
    pub(crate) fn arm(&mut self, id: &str, at: Point<Pixels>, rows: &[Row], excluded: HashSet<String>) {
        let Some(index) = rows.iter().position(|r| r.entry.id == id) else { return };
        let Some(bounds) = self.drag.bounds.get() else { return };
        let Some(s) = self.drag.springs.get(id) else { return };
        let origin = bounds.origin + point(px(s.p[0]), px(s.p[1]));
        self.drag.active = Some(Drag {
            id: id.to_string(), start: at, at, offset: at - origin, started: false, excluded,
            index, depth: rows[index].depth, initial_depth: rows[index].depth, parent: rows[index].entry.meta.parent.clone(),
            original_index: index, original_depth: rows[index].depth, hover: None,
            ghost: Spring::new([f32::from(origin.x), f32::from(origin.y), s.p[2]]), lift: Fade::new(0., 520., 24.),
        });
    }

    /// The pressed row lifts: it is carried from here.
    pub(crate) fn lift(&mut self) -> bool {
        let Some(d) = self.drag.active.as_mut() else { return false };
        d.started = true; d.lift.to = 1.;
        self.drag.icon_press = false;
        self.drag.icon_alt = false;
        true
    }

    /// The row carried is let go: it sinks from where it was held into its place (back where it was
    /// when `cancel`), its new folder bouncing; the row's id and that place's index.
    pub(crate) fn land(&mut self, cancel: bool, rows: &[Row]) -> Option<(String, usize)> {
        let d = self.drag.active.take()?;
        let depth = if cancel { d.original_depth } else { d.depth };
        let index = if cancel { d.original_index } else { d.index };
        // Drop the overlay immediately: normal row color and hit testing resume this frame.
        // Seed the real row at the pointer so it settles without a second visual swap.
        let bounds = self.drag.bounds.get();
        // The card keeps its lifted size and shadow and sinks back from there.
        let lift = d.lift.unit();
        let mut spring = d.ghost;
        if let Some(b) = bounds { spring.p[0] -= f32::from(b.left()); spring.p[1] -= f32::from(b.top()); }
        spring.p[0] -= 3. * lift; spring.p[1] -= lift; spring.p[2] += 6. * lift;
        spring.target = [vx(depth), index as f32 * PITCH + group_gaps(rows).get(index).copied().unwrap_or(0.), spring.p[2]];
        self.drag.settled = None;
        self.drag.springs.insert(d.id.clone(), spring);
        let fx = self.drag.fx.entry(d.id.clone()).or_insert_with(RowFx::new);
        fx.show = SHOW;
        fx.lift = fx.lift.from(lift, 0.);
        if !cancel { fx.glow = fx.glow.from(1., 0.); }
        if !cancel && let Some(parent) = &d.parent { self.drag.kick(parent, 4.5); }
        // The card covers the slot as it lands; the slot goes at once instead of stacking under it.
        self.drag.slot = None;
        // A folder carried open comes back open: its rows open out under it.
        if self.expanded.contains(&d.id) { self.drag.reopen = Some(d.id.clone()); }
        Some((d.id, index))
    }

    /// The press that clicks a row: on a checked row in 批量操作, on a folder's icon (⌥ down), with ⌘, or double.
    pub(crate) fn take_press(&mut self) -> (bool, bool, bool, bool, bool) {
        let d = &mut self.drag;
        (std::mem::take(&mut d.batch_press), std::mem::take(&mut d.icon_press), std::mem::take(&mut d.icon_alt), std::mem::take(&mut d.tab_press), std::mem::take(&mut d.double_press))
    }

    /// Where the row carried would land now: into the folder under it (opening once it has waited
    /// there, `DWELL`), or a slot between rows at the depth the pointer's x asks for.
    pub(crate) fn project_drop(&mut self, rows: &[Row]) {
        let Some(bounds) = self.drag.bounds.get() else { return };
        // Each frame calls this: the rows are only built while a row is dragged.
        if !self.drag.active.as_ref().is_some_and(|d| d.started) { return }
        let g = group_gaps(rows);
        let Some(d) = self.drag.active.as_mut().filter(|d| d.started) else { return };
        let y = f32::from(d.at.y - d.offset.y - bounds.top()) + crate::sidebar::ROW_H / 2.;
        if crate::shared_store::top_of_row(&d.id).is_some() {
            // A top-level folder (its rows folded away under it): a slot before another's heading, or after the last.
            d.index = top_slot(rows, &g, y);
            (d.depth, d.parent, d.hover) = (0, None, None);
            return;
        }
        // never out to the top-level folders' own level: what is moved stays inside one
        let desired = (d.initial_depth as i32 + (f32::from(d.at.x - d.start.x) / crate::sidebar::INDENT).round() as i32).max(1) as usize;
        // Hit the visible folder row with the pointer, including collapsed folders.
        // Accept immediately; the dwell timer only controls automatic expansion.
        let pointer_y = f32::from(d.at.y - bounds.top());
        let folder = rows.iter().enumerate().find(|(i, r)| {
            let top = self.drag.springs.get(&r.entry.id).map_or(
                (*i + usize::from(*i >= d.index)) as f32 * PITCH + g[*i + 1], |s| s.p[1]);
            takes_drop(&r.entry) && pointer_y > top + 5. && pointer_y < top + 26.
                && f32::from(d.at.x - bounds.left()) >= vx(r.depth)
        });
        if let Some((i, r)) = folder {
            if d.hover.as_ref().is_none_or(|(id, _)| *id != r.entry.id) {
                d.hover = Some((r.entry.id.clone(), Instant::now()));
                crate::platform::haptic(crate::platform::Haptic::Light);
                d.initial_depth = r.depth + 1; d.start.x = d.at.x;
                // The folder notices the row: a small bounce as its lid opens.
                if let Some(f) = self.drag.fx.get_mut(&r.entry.id) { f.pop.v += 3.2; }
            }
            d.index = i + 1;
            d.depth = r.depth + 1;
            d.parent = Some(r.entry.id.clone());
            if d.hover.as_ref().is_some_and(|(_, t)| t.elapsed().as_secs_f32() >= DWELL) && self.expanded.insert(r.entry.id.clone())
                && let Some(f) = self.drag.fx.get_mut(&r.entry.id) { f.pop.v += 4.; }
            return;
        }
        let slot_y = d.index as f32 * PITCH + g[d.index.min(rows.len())];
        let in_slot = y >= slot_y && y <= slot_y + PITCH;
        d.hover = None;
        let index = if in_slot { d.index } else {
            rows.iter().enumerate().filter(|(i, _)| y > (*i + usize::from(*i >= d.index)) as f32 * PITCH + g[*i + 1] + crate::sidebar::ROW_H / 2.).count()
        };
        let depth = slot_depth(index.checked_sub(1).and_then(|i| rows.get(i)), rows.get(index), desired);
        let parent = if depth == 0 { None } else { rows[..index].iter().rev().find(|r| r.depth + 1 == depth && r.entry.meta.folder.is_some()).map(|r| r.entry.id.clone()) };
        d.index = index; d.depth = depth; d.parent = parent;
    }

    /// folder row under it (`takes_files`), or a slot between rows (as a row being moved gets),
    /// beside the row below it.
    /// tree, not back in its own section.
    pub(crate) fn target(&self, at: Point<Pixels>, rows: &[Row]) -> Option<SidebarDropAt> {
        if !self.list_scroll.bounds().contains(&at) { return None; }
        let Some(b) = self.drag.bounds.get() else { return Some(SidebarDropAt::top()) };
        let y = f32::from(at.y - b.top());
        let g = group_gaps(rows);
        // Below the tree: the end of 我的文档.
        if y > (rows.len() + 1) as f32 * PITCH + g[rows.len()] + 6. { return Some(SidebarDropAt { parent: None, slot: Some((rows.len(), 0)), before: None }); }
        // Rows where they stand with the open slot, as for a row being moved: the hit stays put while they make room.
        let cur = self.drop.as_ref().and_then(|t| t.slot).map(|s| s.0);
        let top_of = |i: usize| (i + usize::from(cur.is_some_and(|c| i >= c))) as f32 * PITCH + g[i + 1];
        if let Some((_, r)) = rows.iter().enumerate().find(|(i, r)| crate::sidebar_drag::takes_files(&r.entry) && y > top_of(*i) + 5. && y < top_of(*i) + 26.) {
            return Some(SidebarDropAt { parent: Some(r.entry.id.clone()), slot: None, before: None });
        }
        let index = rows.iter().enumerate().filter(|(i, _)| y > top_of(*i) + crate::sidebar::ROW_H / 2.).count();
        Some(match rows.get(index) {
            Some(r) => SidebarDropAt { parent: r.entry.meta.parent.clone(), slot: Some((index, r.depth)), before: Some(r.entry.id.clone()) },
            None => SidebarDropAt { parent: None, slot: Some((index, 0)), before: None },
        })
    }

    /// Whether folder `id` takes what is carried or dragged in, the pointer over the list.
    pub(crate) fn drop_target(&self, id: &str) -> bool {
        self.drop.as_ref().is_some_and(|t| t.parent.as_deref() == Some(id)) || self.drag.active.as_ref().is_some_and(|d| {
            let b = self.list_scroll.bounds();
            d.started && d.parent.as_deref() == Some(id)
                && d.at.x >= b.left() && d.at.x <= b.right() && d.at.y >= b.top() && d.at.y <= b.bottom()
        })
    }

    /// The frame's time step, and a row carried near the list's top or bottom on a touch screen
    /// scrolling it, as a carried card does its page: whether it scrolled.
    pub(crate) fn begin_frame(&mut self) -> (f32, bool) {
        let now = crate::design::motion::now();
        let dt = self.drag.last_frame.replace(now).map_or(1. / 120., |last| now.duration_since(last).as_secs_f32().min(0.032));
        if crate::design::touch() && let Some(at) = self.drag.active.as_ref().filter(|d| d.started).map(|d| d.at) {
            let (v, off, max) = (self.list_scroll.bounds(), self.list_scroll.offset(), self.list_scroll.max_offset());
            let dir = crate::folder_card::edge_scroll(f32::from(at.y), f32::from(v.top()), f32::from(v.bottom()));
            let y = (off.y - px(dir * crate::folder_card::EDGE_SPEED * dt)).clamp(-max.y, px(0.));
            if y != off.y { self.list_scroll.set_offset(point(off.x, y)); return (dt, true) }
        }
        (dt, false)
    }

    /// Steps every row's springs, the drawers opening and closing, the selection, the slot and the
    /// receiving folder's wash by `dt`, and lays out what is drawn this frame: `width` the rows'
    /// width, `renaming` the row whose name is being edited, `viewport_h` the window's height, `batch`
    /// the rows checked.
    pub(crate) fn step(&mut self, rows: Rc<Vec<Row>>, width: f32, renaming: Option<String>, viewport_h: f32, dt: f32, batch: Option<&rustc_hash::FxHashSet<String>>) -> Laid {
        let takers: Vec<String> = rows.iter().filter(|r| self.drop_target(&r.entry.id)).map(|r| r.entry.id.clone()).collect();
        let g = group_gaps(&rows);
        let active = self.drag.active.as_ref().filter(|d| d.started);
        // A row being moved, or something dragged in from outside, opens a slot.
        let slot = active.map(|d| (d.index, d.depth)).or_else(|| self.drop.as_ref().and_then(|t| t.slot));
        let dragged = active.map(|d| d.id.clone());
        let dwell = active.and_then(|d| d.hover.as_ref()).filter(|(id, _)| !self.expanded.contains(id))
            .map(|(id, t)| (id.clone(), (t.elapsed().as_secs_f32() / DWELL).min(1.)));
        let receiving = if active.is_some() || self.drop.is_some() { rows.iter().position(|r| self.drop_target(&r.entry.id)) } else { None };
        let receiving_end = receiving.map(|start| rows.iter().enumerate().skip(start + 1)
            .find(|(_, r)| r.depth <= rows[start].depth).map_or(rows.len(), |(i, _)| i));
        let pick = self.here.clone();
        let mut moving = false;

        let high = crate::prefs::motion_high();
        // The visible band in this list's coordinates, from last frame's layout. Both edges are
        // measured against the list itself (sections above it scroll too), and padded so a
        // scroll since that frame doesn't uncover rows that were skipped.
        let visible = self.drag.bounds.get().map(|mut bounds| {
            bounds.origin.y += self.list_scroll.offset().y - self.drag.measured_offset.get();
            bounds
        });
        let sb = self.list_scroll.bounds();
        let pad = f32::from(sb.size.height).max(200.);
        // No frame laid out yet (a new window, or one opened on a folder of 15,000 pages): the list
        // starts at or below the window's top, so nothing past the window's height, plus what is
        // scrolled away, can show. Building every row instead left GPUI's element arena hundreds of MB large.
        let unmeasured = f32::from(px(viewport_h) - self.list_scroll.offset().y) + pad;
        let vis_bottom = visible.map_or(unmeasured, |b| f32::from(sb.bottom() - b.top()) + pad);
        let vis_top = visible.map_or(f32::MIN, |b| f32::from(sb.top() - b.top()) - pad);
        // ---- Step every spring; nothing below this block mutates.
        let fd = &mut self.drag;
        // A dragged subtree is filtered out. The ordinary tree uses the cached row positions.
        let by_id = fd.rows.borrow().by_id.clone();
        let filtered = dragged.as_ref().map(|_| rows.iter().enumerate().map(|(i, r)| (r.entry.id.as_str(), i)).collect::<FxHashMap<_, _>>());
        let position = |id: &str| {
            if let Some(filtered) = &filtered { return filtered.get(id).copied(); }
            let end = by_id.partition_point(|&i| rows[i].entry.id.as_str() <= id);
            end.checked_sub(1).map(|j| by_id[j]).filter(|&i| rows[i].entry.id == id)
        };
        let targets: Vec<[f32; 3]> = rows.iter().enumerate().map(|(i, r)| {
            let y = (i + usize::from(slot.is_some_and(|(index, _)| i >= index))) as f32 * PITCH + g[i + 1];
            let x = vx(r.depth);
            let inset = if receiving.zip(receiving_end).is_some_and(|(start, end)| i >= start && i < end) { 8. } else { 0. };
            [x, y, width - x - inset]
        }).collect();
        // The rows under row `i` that open and close with it.
        let under = |rows: &[Row], i: usize| -> Vec<Row> {
            rows[i + 1..].iter().take_while(|r| r.depth > rows[i].depth).cloned().collect()
        };
        let primed = std::mem::replace(&mut fd.primed, true);
        let open_now: HashSet<String> = self.expanded.clone();
        let mut started = false;
        // Rows that appear at once, without fading in (folding is instant).
        let mut instant: HashSet<String> = HashSet::new();
        if primed {
            // The icon crossfades about as fast as shadcn's fades (150 ms); at once with reduced motion.
            if !crate::reduce_motion::on() {
                for (f, to) in open_now.difference(&fd.was_open).map(|f| (f, 1.)).chain(fd.was_open.difference(&open_now).map(|f| (f, 0.))) {
                    let from = fd.icon_open.get(f).map_or(1. - to, |a| a.p);
                    fd.icon_open.insert(f.clone(), QUICK.from(from, to));
                }
            }
            for f in open_now.difference(&fd.was_open) {
                let Some(i) = position(f.as_str()) else { continue };
                if under(&rows, i).is_empty() { continue; }
                if !animate_folding() {
                    instant.extend(under(&rows, i).into_iter().map(|r| r.entry.id.clone()));
                    started = true;
                    continue;
                }
                // Reopened while closing: carry on from the current height.
                let h = fd.drawers.iter().position(|d| d.folder.as_ref() == Some(f)).map_or(0., |k| fd.drawers.remove(k).h);
                fd.drawers.push(Drawer::new(Some(f.clone()), vec![], true, None, h));
                started = true;
            }
            for f in fd.was_open.difference(&open_now) {
                if position(f.as_str()).is_none() { continue; }
                let Some(i) = fd.shown.iter().position(|r| &r.entry.id == f) else { continue };
                let gone = under(&fd.shown, i);
                if gone.is_empty() { continue; }
                let full = gone.len() as f32 * PITCH;
                let h = fd.drawers.iter().position(|d| d.folder.as_ref() == Some(f)).map_or(full, |k| fd.drawers.remove(k).h);
                // A drawer inside one that is closing goes with it.
                let inside: HashSet<&str> = gone.iter().map(|r| r.entry.id.as_str()).collect();
                fd.drawers.retain(|d| d.folder.as_deref().is_none_or(|x| !inside.contains(x)));
                for r in &gone { fd.springs.remove(&r.entry.id); fd.fx.remove(&r.entry.id); }
                started = true;
                if !animate_folding() { continue; }
                fd.drawers.push(Drawer::new(Some(f.clone()), gone, false, None, h));
            }
        }
        fd.was_open = open_now;
        // (stepped before the rows, so a list still crossfading an icon is not taken as settled)
        fd.icon_open.retain(|_, f| { let m = f.step(dt); moving |= m; m });
        // Lifting an open folder closes its rows into the place it left ...
        if let Some(id) = &dragged && let Some(i) = fd.shown.iter().position(|r| &r.entry.id == id) && position(id.as_str()).is_none() {
            let gone = under(&fd.shown, i);
            if !gone.is_empty() && !gone.iter().any(|r| position(r.entry.id.as_str()).is_some()) {
                for r in &gone { fd.springs.remove(&r.entry.id); fd.fx.remove(&r.entry.id); }
                // Still opening when it was picked up: close from where it got to.
                let full = fd.drawers.iter().position(|d| d.folder.as_ref() == Some(id)).map_or(gone.len() as f32 * PITCH, |k| fd.drawers.remove(k).h);
                fd.drawers.push(Drawer::new(Some(id.clone()), gone, false, Some(i), full));
                started = true;
            }
        }
        // ... and dropping it opens them back out under it.
        if let Some(id) = fd.reopen.take() && let Some(i) = position(id.as_str()) && !under(&rows, i).is_empty() {
            // One drawer per folder: the one it closed into (if still running) gives way.
            fd.drawers.retain(|d| d.folder.as_ref() != Some(&id));
            fd.drawers.push(Drawer::new(Some(id), vec![], true, None, 0.));
            started = true;
        }
        // Rows that vanished without their folder closing fade out where they were.
        if !Rc::ptr_eq(&fd.shown, &rows) {
            for r in fd.shown.iter() {
                if position(r.entry.id.as_str()).is_some() || dragged.as_ref() == Some(&r.entry.id) { continue; }
                let Some(pos) = fd.springs.remove(&r.entry.id) else { continue };
                let a = fd.fx.remove(&r.entry.id).map_or(1., |f| f.show.unit());
                fd.leaving.insert(r.entry.id.clone(), Leaving { row: r.clone(), pos, alpha: VANISH.from(a, 0.) });
            }
        }
        // Opening drawers hold the rows under their folder, refreshed as those change.
        for d in &mut fd.drawers {
            if !d.opening { continue; }
            d.rows = match &d.folder { None => rows.to_vec(), Some(f) => position(f.as_str()).map_or(vec![], |i| under(&rows, i)) };
        }
        let in_drawer: HashSet<String> = fd.drawers.iter().filter(|d| d.opening).flat_map(|d| d.rows.iter().map(|r| r.entry.id.clone())).collect();
        let ordinary = dragged.is_none() && slot.is_none() && receiving.is_none() && fd.drawers.is_empty();
        let at_rest = ordinary && Rc::ptr_eq(&fd.shown, &rows) && fd.settled.as_ref().is_some_and(|(w, h)| *w == width && h == fd.held.as_ref().map_or(&fd.hovered, |_| &fd.held));
        let mut drawn = if at_rest { targets.clone() } else { Vec::with_capacity(rows.len()) };
        // Dragging the sidebar's edge: the rows' widths follow it in the same frame as the edge
        // (a spring chasing it trailed the edge by several frames, most visibly in the web build's
        // panel); only the 8pt inset of a folder receiving a drop still eases.
        let resized = fd.last_width.replace(width).map_or(0., |w| width - w);
        if !at_rest {
            let hovered = fd.held.as_deref().or(fd.hovered.as_deref()).filter(|id| dragged.is_none() && position(id).is_some());
            for (i, r) in rows.iter().enumerate() {
                let target = targets[i];
                let id = &r.entry.id;
                if !fd.springs.contains_key(id) {
                    let mut s = Spring::new(target);
                    let mut fx = RowFx::new();
                    if let Some(l) = fd.leaving.remove(id) {
                        // Came back before it finished leaving: carry on from where it is.
                        s = l.pos; fx.show = SHOW.from(l.alpha.unit(), 1.);
                    } else if primed && !in_drawer.contains(id) && !instant.contains(id) {
                        // A row that simply appears (a new page) settles in from just above.
                        s.p[1] = target[1] - 6.;
                        fx.show = SHOW.from(0., 1.);
                    }
                    fd.springs.insert(id.clone(), s);
                    fd.fx.insert(id.clone(), fx);
                }
                let fx = fd.fx.get_mut(id).expect("created with the row spring");
                // Hover: one row at a time. Sweeping the pointer down the list must not
                // leave a trail, so a row the pointer moved on from clears at once (丰富:
                // in a few frames); only leaving the list lets the last wash linger.
                let hot = hovered == Some(id.as_str());
                let elsewhere = hovered.is_some() && !hot;
                fx.hover.to = if hot { 1. } else { 0. };
                (fx.hover.k, fx.hover.c) = if hot { HOVER_IN } else if elsewhere { HOVER_SWITCH } else { HOVER_OUT };
                if !high && fx.hover.p != fx.hover.to { fx.hover.p = fx.hover.to; fx.hover.v = 0.; }
                let spring = fd.springs.get_mut(id).expect("inserted above");
                spring.target = target;
                if resized != 0. { spring.p[2] += resized; }
                // A drawer starting moves the rows below it itself: their places
                // jump to the new layout and the drawer's edge carries them there.
                if started && fx.lift.p < 0.005 { spring.p[1] = target[1]; spring.v[1] = 0.; }
                moving |= spring.step(dt);
                drawn.push(spring.p);
                moving |= fx.step(dt);
            }
            fd.settled = (ordinary && !moving).then(|| (width, fd.held.clone().or_else(|| fd.hovered.clone())));
        }
        match (&renaming, &mut fd.rename_fx) {
            (Some(id), Some((r, _))) if r == id => {}
            (Some(id), _) => fd.rename_fx = Some((id.clone(), Fade::new(0., 900., 60.).from(0., 1.))),
            (None, _) => fd.rename_fx = None,
        }
        if let Some((_, f)) = &mut fd.rename_fx { moving |= f.step(dt); }
        // Rows on their way out fade where they stood, then go.
        fd.leaving.retain(|_, l| {
            moving |= l.pos.step(dt);
            let fading = l.alpha.step(dt);
            moving |= fading;
            fading && l.alpha.p > 0.01
        });
        // An opening drawer whose folder left the list (lifted, deleted) has nothing to hold.
        fd.drawers.retain(|d| !(d.opening && d.folder.as_ref().is_some_and(|f| position(f.as_str()).is_none())));
        // Where every row is drawn this frame: its spring, moved by the drawers
        // above it, and clipped by the drawers it sits in. A drawer hangs from its
        // folder's place in the layout, not from where the row is drawn: a folder
        // just dropped is still sinking into that place.
        let base_y = |i: usize| targets[i][1];
        let mut shift = vec![0f32; rows.len()];
        let mut clip: Vec<Option<(f32, f32)>> = vec![None; rows.len()];
        let mut reveal = vec![1f32; rows.len()];
        let mut closing: Vec<(Row, [f32; 3], (f32, f32), f32)> = vec![];
        // Outer drawers first, so an inner one's edge rides on the outer's.
        let mut order: Vec<usize> = (0..fd.drawers.len()).collect();
        order.sort_by_key(|&k| if fd.drawers[k].anchor.is_some() { 0 } else { fd.drawers[k].folder.as_ref().and_then(|f| position(f.as_str())).map_or(0, |i| rows[i].depth + 1) });
        for k in order {
            let d = &mut fd.drawers[k];
            let full = d.rows.len() as f32 * PITCH;
            if let Some(at) = d.anchor {
                // Closing at the slot a lifted folder left (one row tall, so the edge starts below it).
                let top = (at as f32 + 1.) * PITCH + g[(at + 1).min(rows.len())] + shift.get(at).copied().unwrap_or(0.);
                d.step(dt, vis_bottom - top, full);
                moving = true;
                let edge = (top, top + d.h.max(0.));
                for (n, r) in d.rows.iter().enumerate() {
                    let x = vx(r.depth);
                    let local = ((d.h - n as f32 * PITCH) / (PITCH * 0.7)).clamp(0., 1.);
                    closing.push((r.clone(), [x, top + n as f32 * PITCH, width - x], edge, local * local * (3. - 2. * local)));
                }
                for s in shift.iter_mut().skip(at) { *s += d.h; }
                continue;
            }
            let fi = match &d.folder { None => None, Some(f) => match position(f.as_str()) { Some(i) => Some(i), None => { d.done = true; continue } } };
            let top = fi.map_or(0., |i| base_y(i) + shift[i] + PITCH);
            d.step(dt, vis_bottom - top, full);
            moving = true;
            let edge = (top, top + d.h.max(0.));
            if d.opening {
                let first = fi.map_or(0, |i| i + 1);
                let end = first + d.rows.len();
                for i in first..end.min(rows.len()) {
                    let (lo, hi) = clip[i].unwrap_or((f32::MIN, f32::MAX));
                    clip[i] = Some((lo.max(edge.0), hi.min(edge.1)));
                    // Each row is fully in by the time the edge is most of the way past it.
                    let local = ((d.h - (i - first) as f32 * PITCH) / (PITCH * 0.7)).clamp(0., 1.);
                    reveal[i] = reveal[i].min(local * local * (3. - 2. * local));
                }
                for s in shift.iter_mut().skip(end) { *s += d.h - full; }
            } else {
                let fi = fi.unwrap_or(0);
                for (n, r) in d.rows.iter().enumerate() {
                    let x = vx(r.depth);
                    let local = ((d.h - n as f32 * PITCH) / (PITCH * 0.7)).clamp(0., 1.);
                    closing.push((r.clone(), [x, top + n as f32 * PITCH, width - x], edge, local * local * (3. - 2. * local)));
                }
                for s in shift.iter_mut().skip(fi + 1) { *s += d.h; }
            }
        }
        let extra: f32 = fd.drawers.iter().map(|d| if d.opening { d.h - d.rows.len() as f32 * PITCH } else { d.h }).sum();
        fd.drawers.retain(|d| !d.done);
        for (p, offset) in drawn.iter_mut().zip(shift) { p[1] += offset; }
        let on_screen = |y: f32| y + crate::sidebar::ROW_H >= vis_top && y <= vis_bottom;
        // The receiving folder's wash springs to its subtree's bounds and fades in and out.
        let zone = receiving.zip(receiving_end).map(|(start, end)| {
            let top = drawn[start][1];
            let mut bottom = (start..end).map(|i| drawn[i][1] + crate::sidebar::ROW_H).fold(top, f32::max);
            if let Some((index, _)) = slot && index > start && index <= end { bottom = bottom.max(index as f32 * PITCH + g[index.min(rows.len())] + crate::sidebar::ROW_H); }
            let x = vx(rows[start].depth);
            [x - 3., top - 3., width - x + 3., bottom - top + 6.]
        });
        match (zone, &mut fd.zone) {
            (Some(r), Some((s, a))) => { if a.p < 0.02 { *s = Spring::new(r); } s.target = r; a.to = 1.; }
            (Some(r), None) => fd.zone = Some((Spring::new(r), QUICK.from(0., 1.))),
            (None, Some((_, a))) => a.to = 0.,
            (None, None) => {}
        }
        if let Some((s, a)) = &mut fd.zone {
            let m = s.step(dt) | a.step(dt);
            moving |= m;
            if !m && a.to == 0. { fd.zone = None; }
        }
        // The slot the row will land in.
        let slot_target = slot.map(|(index, depth)| [vx(depth), index as f32 * PITCH + g[index.min(rows.len())], width - vx(depth) - if receiving.is_some() { 8. } else { 0. }]);
        match (slot_target, &mut fd.slot) {
            (Some(t), Some((s, a))) => { if a.p < 0.02 { *s = Spring::new(t); } s.target = t; a.to = 1.; }
            (Some(t), None) => fd.slot = Some((Spring::new(t), QUICK.from(0., 1.))),
            (None, Some((_, a))) => a.to = 0.,
            (None, None) => {}
        }
        if let Some((s, a)) = &mut fd.slot {
            let m = s.step(dt) | a.step(dt);
            moving |= m;
            if !m && a.to == 0. { fd.slot = None; }
        }
        // The selection sits on its row's drawn place; hidden or lifted rows have none.
        let picked = pick.filter(|id| dragged.as_ref() != Some(id)).and_then(|id| position(id.as_str()).map(|i| (id, drawn[i])));
        match (picked, &mut fd.pill) {
            (Some((id, p)), Some(pill)) => {
                if pill.id != id && high { pill.travel = true; }
                pill.id = id; pill.pos.target = p;
                if !pill.travel { pill.pos.p = p; pill.pos.v = [0.; 3]; }
            }
            (Some((id, p)), None) => fd.pill = Some(Pill { id, pos: Spring::new(p), travel: false }),
            (None, _) => fd.pill = None,
        }
        if let Some(pill) = &mut fd.pill && pill.travel { pill.travel = pill.pos.step(dt); moving |= pill.travel; }
        if let Some(d) = fd.active.as_mut().filter(|d| d.started) {
            moving |= d.lift.step(dt);
            // The lifted row follows the pointer exactly; only layout and landing spring.
            d.ghost.p = [f32::from(d.at.x - d.offset.x), f32::from(d.at.y - d.offset.y), slot_target.map_or(d.ghost.p[2], |t| t[2])];
            moving |= d.hover.is_some() && dwell.is_some();
        }


        let height = ((rows.len() + usize::from(slot.is_some())) as f32 * PITCH + g[rows.len()] + extra).max(0.);
        let leaving = fd.leaving.values().map(|l| (l.row.entry.clone(), l.pos.p, l.alpha.unit())).collect();
        let closing = closing.into_iter().filter(|(_, [_, y, _], band, _)| band.1 - band.0 >= 0.5 && on_screen(*y)).map(|(r, p, band, a)| (r.entry, p, band, a)).collect();
        let zone = fd.zone.as_ref().map(|(s, a)| (s.p, a.unit()));
        // Pressure building on a closed folder: a wash sweeps across it until it opens.
        let dwell = dwell.as_ref().and_then(|(id, t)| position(id.as_str()).map(|i| (drawn[i], 1. - (1. - t) * (1. - t))));
        let pill = fd.pill.as_ref().filter(|p| on_screen(p.pos.p[1])).map(|pill| {
            let i = position(pill.id.as_str());
            let show = fd.fx.get(&pill.id).map_or(1., |f| f.show.unit()) * i.map_or(1., |i| reveal[i]);
            (pill.pos.p, show, i.and_then(|i| clip[i]).filter(|_| !pill.travel))
        });
        let slot_bar = fd.slot.as_ref().map(|(s, a)| (s.p, a.unit()));
        // Landing cards last, so a dropped folder sinks over the rows opening under it.
        let mut order: Vec<usize> = (0..rows.len()).filter(|&i| on_screen(drawn[i][1])).collect();
        order.sort_by_key(|&i| fd.fx[&rows[i].entry.id].lift.p > 0.005);
        let mut laid = vec![];
        for i in order {
            let id = &rows[i].entry.id;
            let [_, y, _] = drawn[i];
            let fx = fd.fx[id];
            let quiet = fd.pill.as_ref().is_some_and(|p| &p.id == id) || batch.is_some_and(|b| b.contains(id)) || takers.contains(id);
            // A landing card is never clipped: it is still above the list.
            let band = clip[i].filter(|_| fx.lift.unit() < 0.005);
            if band.is_some_and(|(lo, hi)| hi - lo < 0.5 || y >= hi || y + PITCH <= lo) { continue; }
            laid.push(LaidRow { row: rows[i].clone(), at: drawn[i], fx, quiet, band, reveal: reveal[i] });
        }
        if let Some(d) = fd.active.as_ref().filter(|d| d.started) {
            let b = self.list_scroll.bounds();
            let delta = if d.at.y < b.top() + px(24.) { 1. } else if d.at.y > b.bottom() - px(24.) { -1. } else { 0. };
            if delta != 0. && d.at.x >= b.left() && d.at.x <= b.right() {
                let mut offset = self.list_scroll.offset(); offset.y += px(delta * dt * 420.); self.list_scroll.set_offset(offset); moving = true;
            }
        }
        fd.shown = rows.clone();
        Laid { height, bounds: fd.bounds.clone(), measured: fd.measured_offset.clone(), scroll: self.list_scroll.clone(), leaving, closing, zone, dwell, pill, slot: slot_bar, rows: laid, moving }
    }
}

/// The tree as `laid` out: rows on their way out, the receiving folder's wash, the selection, the
/// slot, then the rows (`face` each row's own face and controls, the window's).
pub(crate) fn rows_view(laid: Laid, mut face: impl FnMut(&Row) -> AnyElement, sidebar: WeakEntity<Sidebar>) -> AnyElement {
    let row_h = px(crate::sidebar::ROW_H);
    let radius = px(crate::sidebar::ROW_R);
    // Clip `el` (drawn at x, y, w) to a drawer's band, or draw it as is.
    let clipped = |el: Stateful<Div>, x: f32, y: f32, w: f32, band: Option<(f32, f32)>| -> AnyElement {
        match band {
            None => el.absolute().left(px(x)).top(px(y)).w(px(w)).into_any_element(),
            Some((lo, hi)) => div().absolute().left(px(x)).top(px(lo)).w(px(w)).h(px((hi - lo).max(0.))).overflow_hidden()
                .child(el.absolute().left_0().top(px(y - lo)).w(px(w))).into_any_element(),
        }
    };
    let mut container = div().relative().w_full().h(px(laid.height))
        .child({ let (b, offset, list) = (laid.bounds, laid.measured, laid.scroll); canvas(move |bounds, _, _| { b.set(Some(bounds)); offset.set(list.offset().y); }, |_, _, _, _| {}).absolute().inset_0() });
    for (e, [x, y, w], a) in &laid.leaving {
        container = container.child(div().absolute().left(px(*x)).top(px(*y)).w(px(*w)).opacity(*a)
            .text_color(Theme::sidebar_text()).child(row_face(e)));
    }
    for (e, [x, y, w], band, a) in &laid.closing {
        let el = div().id(SharedString::from(format!("fclose-{}", e.id))).h(row_h).opacity(*a).text_color(Theme::sidebar_text())
            .child(row_face(e));
        container = container.child(clipped(el, *x, *y - 4. * (1. - a), *w, Some(*band)));
    }
    if let Some(([x, y, w, h], a)) = laid.zone {
        container = container.child(div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).rounded(px(crate::sidebar::ROW_R + 3.))
            .bg(Theme::sidebar_drop().opacity(a)));
    }
    if let Some(([x, y, w], e)) = laid.dwell {
        container = container.child(div().absolute().left(px(x)).top(px(y)).w(px(w * e)).h(row_h).rounded(radius).bg(Theme::sidebar_drop_slot()));
    }
    if let Some(([x, y, w], show, band)) = laid.pill {
        let el = div().id("sidebar-pill").h(row_h).rounded(radius).bg(Theme::sidebar_selected().opacity(show));
        container = container.child(clipped(el, x, y, w, band));
    }
    if let Some(([x, y, w], a)) = laid.slot {
        container = container.child(div().absolute().left(px(x)).top(px(y)).w(px(w)).h(row_h).rounded(radius).bg(Theme::sidebar_drop_slot().opacity(a)));
    }
    for r in &laid.rows {
        let id = r.row.entry.id.clone();
        let [x, y, w] = r.at;
        let hover = if r.quiet { 0. } else { r.fx.hover.unit() };
        let lift = r.fx.lift.unit();
        let a = r.reveal;
        let (hid, sb) = (id.clone(), sidebar.clone());
        let el = div().id(SharedString::from(format!("frow-{id}"))).h(row_h)
            .opacity(r.fx.show.unit() * a)
            .on_hover(move |on: &bool, _, cx| {
                let _ = sb.update(cx, |s, cx| {
                    if *on { s.drag.hovered = Some(hid.clone()); }
                    else if s.drag.hovered.as_ref() == Some(&hid) { s.drag.hovered = None; }
                    cx.notify();
                });
            })
            .when(lift > 0.005, |d| d.child(div().absolute().inset_0().rounded(radius)
                .bg(theme::raised(Theme::bg_body()).opacity(lift)).shadow(faded(crate::design::shadow::toast(), lift))))
            .when(r.fx.glow.unit() > 0.005, |d| d.child(div().absolute().inset_0().rounded(radius).bg(Theme::sidebar_landed().opacity(r.fx.glow.unit()))))
            .when(hover > 0.005, |d| d.child(div().absolute().inset_0().rounded(radius).bg(Theme::sidebar_hover().opacity(hover))))
            .child(face(&r.row));
        // Revealed rows settle the last few pixels as they fade in.
        container = container.child(clipped(el, x, y - 4. * (1. - a), w, r.band));
    }
    container.into_any_element()
}

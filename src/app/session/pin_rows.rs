//! The window's side of 置顶's rows dragged into an order (`pin_drag`): a press, the row carried,
//! the click it was when it didn't move, and the new order written and remembered for ⌘Z.
use crate::app::Workspace;
use crate::sidebar_drag::{faded, row_face};
use crate::theme::{self, Theme};
use gpui::*;

impl Workspace {
    /// A press on a 置顶 row: a click opens it (`finish_pin_click`), a drag moves it.
    pub(crate) fn arm_pin_drag(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        let order: Vec<String> = fdl_core::pins::sorted(self.entries.iter()).into_iter().map(|e| e.id.clone()).collect();
        if self.sidebar.update(cx, |s, _| s.drag.pins.arm(id, order, at)) { cx.notify(); }
    }

    pub(crate) fn move_pin_drag(&mut self, at: Point<Pixels>, pressed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !pressed { return self.end_pin_drag(true, cx); }
        let Some(lifted) = self.sidebar.update(cx, |s, _| s.drag.pins.move_to(at)) else { return };
        if lifted {
            self.row_menu = None; self.create.update(cx, |m, _| m.open = None);
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// The press let go without moving: the click a 置顶 row always was.
    pub(crate) fn finish_pin_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.sidebar.update(cx, |s, _| s.drag.pins.click()) else { return };
        self.open_in(&id, self.sidebar_open_in(&id), window, cx);
    }

    /// Let go (or Esc): the pin takes its new place, written and remembered for ⌘Z, and the row
    /// settles there from where it was let go.
    pub(crate) fn end_pin_drag(&mut self, cancel: bool, cx: &mut Context<Self>) {
        let Some(moved) = self.sidebar.update(cx, |s, _| s.drag.pins.drop(cancel)) else { return };
        if let Some(order) = moved {
            let keys: Vec<(String, Option<String>)> = order.iter().map(|x| (x.clone(), self.entries.iter().find(|e| &e.id == x).and_then(|e| e.meta.pin_order.clone()))).collect();
            let shown: Vec<(&str, Option<&str>)> = keys.iter().map(|(x, k)| (x.as_str(), k.as_deref())).collect();
            let mut pins = vec![];
            for (x, k) in fdl_core::pins::keys_for(&shown) {
                let was = keys.iter().find(|y| y.0 == x).and_then(|y| y.1.clone());
                if let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == x) { e.meta.pin_order = Some(k.clone()); }
                if let Err(err) = self.store.set_pin(&x, Some(Some(k.clone()))) { self.show_toast_kind(crate::ui::ToastKind::Error, &err.to_string(), cx); }
                pins.push((x, was, Some(k)));
            }
            self.remember_places(crate::file_history::Places { pins, tops: None }, crate::l10n::tr("拖拽移动", "Drag move"));
        }
        cx.notify();
    }

    /// The row held: lifted, following the pointer up and down.
    pub(crate) fn render_pin_drag_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, [x, y, width], l) = self.sidebar.read(cx).drag.pins.held()?;
        let e = self.entries.iter().find(|e| e.id == id)?;
        let layer = div().id("pin-drag-overlay").absolute().inset_0().occlude()
            .on_mouse_move(cx.listener(|w, ev: &MouseMoveEvent, window, cx| w.move_pin_drag(ev.position, ev.pressed_button == Some(MouseButton::Left), window, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|w, _, _, cx| w.end_pin_drag(false, cx)))
            .child(div().absolute().left(px(x - 3. * l)).top(px(y - l)).w(px(width + 6. * l)).h(px(crate::sidebar::ROW_H)).pr(px(6.)).rounded(px(crate::sidebar::ROW_R))
                .bg(theme::raised(Theme::bg_body())).shadow(faded(crate::design::shadow::toast(), l.min(1.))).flex().items_center().text_color(Theme::text())
                .child(row_face(e).flex_1().min_w_0().pl(px(6. + 3. * l))));
        Some(deferred(layer).with_priority(crate::design::layer::PAGE).into_any_element())
    }
}

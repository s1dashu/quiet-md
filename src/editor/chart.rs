//! A diagram is a single object on the page. Only its editor has a source caret.
//! Keep the fenced code representation for Markdown and DocxXML round trips.

use super::{render::R, view::Editor};
use crate::design::{self, Button, Dialog, Textarea, color};
use crate::editor_ui::{TipExt, icon};
use crate::input::{TextField, TextFieldEvent};
use crate::l10n::tr;
use crate::mermaid::{self, Diagram, Look};
use crate::model::{Block, BlockId, BlockKind};
use gpui::{prelude::FluentBuilder, *};

pub(super) fn is_chart(b: &Block) -> bool {
    !b.folded && matches!(&b.kind, BlockKind::Code { lang, show_code: false, .. } if lang == mermaid::LANG)
}

pub(super) struct Session {
    id: BlockId,
    field: Entity<TextField>,
    scroll: ScrollHandle,
    scope: FocusHandle,
    zoom: u8,
    pan: ScrollHandle,
    _change: Subscription,
    _caret: Subscription,
}

// The preview and the page share the same layout request. A half-finished
// statement keeps the last good drawing and shows the parser's diagnostic.
fn preview(b: &Block, width: f32, cx: &mut App) -> (Option<Diagram>, Option<String>) {
    if b.text.text.trim().is_empty() { return (None, None) }
    match mermaid::look(b.id.0, &b.text.text, width.max(40.), cx) {
        Look::Ready(d) => (Some(d), None),
        Look::Pending(last) => (last, None),
        Look::Failed(m, last) => (last, Some(m.lines().take(3).collect::<Vec<_>>().join("\n"))),
    }
}

// Size both axes explicitly. Otherwise a tall SVG's intrinsic aspect ratio can
// stretch the scroll content beyond the preview even at the initial fit.
fn fitted((w, h): (f32, f32), width: f32, height: f32, zoom: u8) -> (f32, f32) {
    let scale = (width / w).min(height / h) * f32::from(zoom);
    (w * scale, h * scale)
}

fn zoom_offset(old: Pixels, previous: Pixels, max: Pixels, ratio: f32) -> Pixels {
    ((old + previous * 0.5) * ratio - max * 0.5).clamp(-max, px(0.))
}

impl R<'_> {
    pub(super) fn chart_block(&self, b: &Block, cx: &mut Context<Editor>) -> AnyElement {
        let id = b.id;
        let avail = self.ed.content_width();
        let (shown, error) = preview(b, avail, cx);
        let g = SharedString::from(format!("chart-{}", id.0));
        let side = 4.;
        let selected = self.selected.contains(&id);
        let button = |name: &'static str, right: f32| {
            div().id((name, id.0)).absolute().top(px(4.)).right(px(right)).size(px(28.))
                .rounded(px(design::R)).bg(color::background()).shadow(design::shadow::frame())
                .flex().items_center().justify_center().cursor_pointer()
                .when(!selected && !design::touch(), |d| d.opacity(0.).group_hover(g.clone(), |s| s.opacity(1.)))
                .hover(|s| s.bg(color::accent()))
        };
        let copy = shown.clone().map(|d| {
            button("diagram-copy", side + 32.)
                .tip_above(crate::l10n::text("复制"), None)
                .child(icon("copy", 16., color::foreground()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    let (diagram, renderer) = (d.clone(), cx.svg_renderer());
                    let png = cx.background_executor().spawn(async move { diagram.png(renderer) });
                    cx.spawn(async move |editor, cx| {
                        let image = png.await;
                        let _ = editor.update(cx, |e, cx| {
                            let Some(image) = image else { return e.toast(crate::l10n::text("无法读取这张图片"), cx) };
                            match crate::clipboard::FAKE_CLIPBOARD.lock().unwrap().as_mut() {
                                Some(f) => *f = crate::clipboard::FakeClipboard { images: vec![image], ..Default::default() },
                                None => cx.write_to_clipboard(ClipboardItem::new_image(&image)),
                            }
                            e.toast_kind(crate::editor_ui::ToastKind::Success, crate::l10n::text("已复制图片"), cx);
                        });
                    }).detach();
                }))
        });
        let expand = shown.clone().map(|d| {
            button("diagram-expand", side)
                .children(crate::devtools::anchor_probe("diagram-expand"))
                .tip_above(crate::l10n::tr("放大查看", "View larger"), None)
                .child(icon("maximize", 16., color::foreground()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    e.open_diagram(id, d.clone(), window, cx);
                }))
        });
        let edit = (!self.ed.read_only).then(|| {
            button("diagram-edit", if shown.is_some() { side + 64. } else { side })
                .children(crate::devtools::anchor_probe("diagram-edit"))
                .tip_above(tr("编辑图表", "Edit diagram"), None)
                .child(icon("pen-line", 16., color::foreground()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    e.edit_chart(id, window, cx);
                }))
        });
        let empty = b.text.text.trim().is_empty();
        div().id(("diagram", id.0)).group(g).relative().w_full().min_h(px(56.)).py(px(10.))
            .flex().flex_col().items_center().justify_center().gap(px(6.)).cursor_pointer()
            .children(crate::devtools::anchor_probe("diagram-block"))
            .when(shown.is_none() && error.is_none(), |d| d.child(div().text_color(color::muted_foreground())
                .child(if empty { tr("Mermaid 图表", "Mermaid diagram") } else { tr("正在绘制图表…", "Drawing the diagram…") })))
            .when_some(shown, |d, pic| {
                let k = (avail / pic.size.0).min(560. / pic.size.1).clamp(0., 1.);
                d.child(div().w(px(pic.size.0 * k)).h(px(pic.size.1 * k)).max_w_full()
                    .child(img(pic.source()).size_full().object_fit(ObjectFit::Contain)))
            })
            .when_some(error, |d, msg| d.child(div().w_full().pr(px(40.)).text_size(px(12.)).text_color(color::destructive()).child(msg)))
            .children(copy).children(expand).children(edit)
            .on_mouse_down(MouseButton::Left, cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if ev.click_count == 2 && !e.read_only { return e.edit_chart(id, window, cx) }
                window.focus(&e.focus, cx);
                e.core.extra.clear();
                e.core.select_block(id);
                e.changed_preserving_viewport(window, cx);
            })).into_any_element()
    }
}

impl Editor {
    pub(super) fn edit_chart(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.core.block(id).filter(|b| is_chart(b)) else { return };
        if self.read_only || self.chart.is_some() { return }
        let field = cx.new(|cx| {
            let mut t = TextField::new("flowchart LR\n  A --> B", cx);
            t.multiline = true;
            t.mono = true;
            t.wrap = true;
            t.line_height = 22.;
            t.set_text(&b.text.text, cx);
            t
        });
        let change = cx.subscribe_in(&field, window, move |e, field, event: &TextFieldEvent, window, cx| {
            if e.chart.as_ref().is_none_or(|s| &s.field != field) { return }
            match event {
                TextFieldEvent::Cancel => e.close_chart(window, cx),
                TextFieldEvent::Changed => {
                    let Some(b) = e.core.block(id).filter(|b| is_chart(b)) else { return e.close_chart(window, cx) };
                    let source = &field.read(cx).text;
                    if e.read_only || b.text.text == *source { return }
                    e.core.replace_in_block(id, 0..b.text.text.len(), source);
                    e.core.select_block(id);
                    e.changed_preserving_viewport(window, cx);
                }
                _ => {}
            }
        });
        let scroll = ScrollHandle::new();
        let track = scroll.clone();
        let caret = cx.observe_in(&field, window, move |_, field, window, cx| {
            let track = track.clone();
            cx.on_next_frame(window, move |_, _, cx| {
                if field.read(cx).reveal_caret_in(&track) { cx.notify() }
            });
        });
        self.menu = None;
        self.core.extra.clear();
        self.core.break_coalescing();
        self.core.select_block(id);
        window.focus(&field.read(cx).focus_handle(cx), cx);
        cx.on_next_frame(window, |e, _, cx| {
            if let Some(s) = &e.chart && s.field.read(cx).reveal_caret_in(&s.scroll) { cx.notify() }
        });
        self.chart = Some(Session { id, field, scroll, scope: cx.focus_handle(), zoom: 1, pan: ScrollHandle::new(), _change: change, _caret: caret });
        cx.notify();
    }

    fn close_chart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chart = None;
        self.core.break_coalescing();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn chart_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.chart.as_ref()?;
        let Some(b) = self.core.block(s.id).filter(|b| is_chart(b) && !self.read_only) else {
            self.close_chart(window, cx);
            return None;
        };
        let (diagram, error) = preview(b, self.content_width(), cx);
        let vp = window.viewport_size();
        let narrow = vp.width < px(700.);
        let h = (f32::from(vp.height) - 236.).clamp(180., 560.);
        let height = px(if narrow { (h - 48.) * 0.5 } else { h });
        let geo = design::geo();
        let focus = s.field.read(cx).focus_handle(cx);
        let input = Textarea::new("diagram-source").focused(focus.is_focused(window)).relative().h(height).p_0()
            .children(crate::devtools::anchor_probe("diagram-source"))
            .child(div().id("chart-scroll").size_full().px(px(geo.area_px)).py(px(geo.area_py))
                .overflow_y_scroll().track_scroll(&s.scroll).cursor_text()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&focus, cx))
                .child(s.field.clone()));
        let inner = (f32::from(vp.width) - 32.).min(1120.) - 2. * geo.dialog_pad;
        let width = ((if narrow { inner } else { (inner - 16.) / 2. }) - 26.).max(1.);
        let room = (f32::from(height) - 26. - if error.is_some() { 80. } else { 0. }).max(1.);
        let picture = diagram.as_ref().map(|pic| pic.size);
        let output = div().id("chart-preview").relative().h(height).rounded(px(geo.area_r)).border_1()
            .border_color(color::border()).bg(color::background()).overflow_hidden().p(px(12.))
            .flex().flex_col().items_center().justify_center()
            .children(crate::devtools::anchor_probe("diagram-preview"))
            .when(diagram.is_none() && error.is_none(), |d| d.text_color(color::muted_foreground())
                .child(if b.text.text.trim().is_empty() { tr("输入 Mermaid 代码以预览图表", "Enter Mermaid code to preview the diagram") }
                       else { tr("正在绘制图表…", "Drawing the diagram…") }))
            .when_some(diagram, |d, pic| {
                let (w, h) = fitted(pic.size, width, room, s.zoom);
                d.child(div().id("diagram-canvas").w_full().flex_1().min_h_0().overflow_scroll().track_scroll(&s.pan)
                    .child(div().relative().w(px(w.max(width))).h(px(h.max(room))).flex().items_center().justify_center()
                        .child(div().relative().flex_none().w(px(w)).h(px(h))
                            .children(crate::devtools::anchor_probe("diagram-picture"))
                            .child(img(pic.source()).size_full().object_fit(ObjectFit::Contain)))))
            })
            .when_some(error, |d, msg| d.child(div().id("chart-error").relative().w_full().max_h(px(80.)).overflow_y_scroll()
                .children(crate::devtools::anchor_probe("diagram-error"))
                .text_size(px(geo.text_xs)).text_color(color::destructive()).child(msg)));
        let zoom_button = |name: &'static str, icon: &'static str, factor: u8| {
            Button::ghost(name).icon(icon).disabled(factor == s.zoom || picture.is_none()).relative()
                .children(crate::devtools::anchor_probe(name))
                .on_click(cx.listener(move |e, _, window, cx| {
                    if let (Some(s), Some(size)) = (&mut e.chart, picture) {
                        let ratio = f32::from(factor) / f32::from(s.zoom);
                        let (old, previous) = (s.pan.offset(), s.pan.max_offset());
                        // A next-frame callback still sees the old scroll bounds.
                        let (w, h) = fitted(size, width, room, factor);
                        let x = zoom_offset(old.x, previous.x, px((w - width).max(0.)), ratio);
                        let y = zoom_offset(old.y, previous.y, px((h - room).max(0.)), ratio);
                        s.pan.set_offset(point(x, y));
                        s.zoom = factor;
                        window.focus(&s.field.read(cx).focus_handle(cx), cx);
                        cx.notify();
                    }
                }))
        };
        let controls = div().flex().items_center().gap(px(4.))
            .child(zoom_button("diagram-zoom-out", "minus", (s.zoom / 2).max(1)))
            .child(div().w(px(48.)).text_center().text_color(color::muted_foreground()).child(format!("{}%", u16::from(s.zoom) * 100)))
            .child(zoom_button("diagram-zoom-in", "plus", (s.zoom * 2).min(8)));
        let panel = |title, tools: Option<Div>, body: AnyElement| div().min_w_0().flex().flex_col().gap(px(6.))
            .when(!narrow, |d| d.flex_1()).child(div().h(px(30.)).flex().items_center().justify_between()
                .text_color(color::muted_foreground()).child(title).children(tools)).child(body);
        let panes = div().flex().gap(px(16.)).when(narrow, |d| d.flex_col())
            .child(panel(tr("源码", "Source"), None, input.into_any_element()))
            .child(panel(tr("实时预览", "Live preview"), Some(controls), output.into_any_element()));
        let done = Button::primary("chart-done").label(tr("完成", "Done")).relative()
            .children(crate::devtools::anchor_probe("diagram-done"))
            .on_click(cx.listener(|e, _, window, cx| e.close_chart(window, cx)));
        let editor = cx.entity().downgrade();
        let dialog = Dialog::new("chart-editor").title(tr("编辑 Mermaid 图表", "Edit Mermaid diagram"))
            .w(px(1120.)).max_h_full().child(panes)
            .footer(div().flex().items_center().justify_end().gap(px(12.))
                .child(div().text_size(px(geo.text_xs)).text_color(color::muted_foreground())
                    .child(tr("更改自动保存", "Changes save automatically"))).child(done))
            .keys_on(&s.scope, move |window, cx| { let _ = editor.update(cx, |e, cx| e.close_chart(window, cx)); }, None::<fn(&mut Window, &mut App)>)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|e, key: &KeyDownEvent, window, cx| {
                if key.keystroke.key == "enter" && key.keystroke.modifiers.secondary(cx) {
                    cx.stop_propagation();
                    e.close_chart(window, cx);
                }
            }));
        let layer = div().id("chart-mask").occlude().w(vp.width).h(vp.height).bg(color::overlay())
            .flex().items_center().justify_center()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, cx.listener(|e, _, window, cx| {
                cx.stop_propagation();
                e.close_chart(window, cx);
            })).child(dialog);
        Some(deferred(anchored().position_mode(AnchoredPositionMode::Window).position(point(px(0.), px(0.))).child(layer))
            .with_priority(design::layer::VIEWER).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use crate::paste::has_mermaid_fence as has_fence;

    #[test]
    fn mermaid_fit_includes_both_ends_and_zoom_keeps_the_center() {
        use gpui::px;
        for size in [(800., 5000.), (5000., 800.), (200., 120.)] {
            let (w, h) = super::fitted(size, 500., 530., 1);
            assert!(w <= 500.01 && h <= 530.01);
            assert!((w / h - size.0 / size.1).abs() < 0.001);
            assert_eq!(super::fitted(size, 500., 530., 2), (w * 2., h * 2.));
        }
        assert_eq!(super::zoom_offset(px(0.), px(0.), px(500.), 2.), px(-250.));
        assert_eq!(super::zoom_offset(px(-250.), px(500.), px(0.), 0.5), px(0.));
    }

    #[test]
    fn mermaid_fences_are_explicit() {
        assert!(has_fence("Notes\n```mermaid\nflowchart LR\n```"));
        assert!(has_fence("  ~~~~ Mermaid\r\nmindmap\r\n~~~~"));
        for s in ["mermaid", "flowchart LR", "``mermaid", "```mermaidx", "```rust\nmermaid"] { assert!(!has_fence(s)); }
    }
}

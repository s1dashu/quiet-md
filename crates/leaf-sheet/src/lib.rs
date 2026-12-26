//! An embeddable spreadsheet plugin for Leaf apps.
//!
//! `leaf-sheet` packages the spreadsheet from Tables — the formula engine, number formats,
//! selection, in-cell editing (including input methods), clipboard, undo, the formatting
//! toolbar, picture cells and the picture viewer — as a gpui-kit style component pair: a
//! [`SheetState`] entity and a [`Sheet`] element with builder options.
//!
//! ```ignore
//! use leaf_sheet::{Sheet, SheetEvent, SheetState};
//! use gpui_kit::*;
//!
//! struct Note {
//!     sheet: Entity<SheetState>,
//! }
//!
//! impl Note {
//!     fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
//!         let sheet = cx.new(|cx| SheetState::new(window, cx));
//!         cx.subscribe(&sheet, |_this, sheet, ev: &SheetEvent, cx| {
//!             if *ev == SheetEvent::Changed {
//!                 save(sheet.read(cx).sheet());
//!             }
//!         })
//!         .detach();
//!         Self { sheet }
//!     }
//! }
//!
//! impl Render for Note {
//!     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
//!         div().size_full().child(
//!             Sheet::new(&self.sheet)
//!                 .toolbar(true)
//!                 .formula_bar(true),
//!         )
//!     }
//! }
//! ```
//!
//! The host registers the plugin's keys once with [`bind_keys`] (and optionally puts [`menus`]
//! in its menu bar), and focuses `state.read(cx).focus()` so the grid takes the keyboard.

mod actions;
mod edit;
pub mod engine;
mod grid;
mod lightbox;
mod preview;
mod media;
mod sheet;
mod theme;
mod ui;

pub use actions::{CONTEXT, Clip, bind_keys, menus};
pub use edit::Place;
pub use engine::{Calc, Cell, Format, HAlign, Pos, Rect, Style, TextMode, Tint, Value};
pub use engine::Sheet as SheetData;
pub use media::{MAX_IMAGE_BYTES, MediaStore};
pub use preview::{SheetPreview, SheetPreviewData};
pub use sheet::{Features, Hold, Popover, Selection, SheetEvent, SheetState};
pub use ui::Sheet;

#[cfg(test)]
mod tests {
    use std::cell::Cell as StdCell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Context, Entity, IntoElement, ParentElement, Render, Styled, Subscription,
        TestAppContext, VisualTestContext, Window, div,
    };

    use crate::engine::{Pos, Sheet};
    use crate::{Features, SheetEvent, SheetState};

    /// A host app that embeds the plugin, as a note or a board would, counting its change events.
    struct Host {
        sheet: Entity<SheetState>,
        changes: Rc<StdCell<usize>>,
        _sub: Subscription,
    }

    impl Host {
        fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
            let sheet = cx.new(|cx| SheetState::new(window, cx));
            let changes = Rc::new(StdCell::new(0));
            let seen = changes.clone();
            let sub = cx.subscribe(&sheet, move |_this, _sheet, ev: &SheetEvent, _cx| {
                if *ev == SheetEvent::Changed {
                    seen.set(seen.get() + 1);
                }
            });
            let focus = sheet.read(cx).focus().clone();
            window.focus(&focus, cx);
            Self {
                sheet,
                changes,
                _sub: sub,
            }
        }
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(crate::Sheet::new(&self.sheet))
        }
    }

    fn open(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = cx.add_window_view(Host::new);
        cx.update(|window, cx| window.render_frame(cx));
        (view, cx)
    }

    #[gpui_kit::test]
    fn long_text_can_overflow_truncate_or_wrap_from_the_toolbar(cx: &mut TestAppContext) {
        use crate::engine::{Pos, TextMode};
        let (host, cx) = open(cx);
        let sheet = host.read_with(cx, |host, _| host.sheet.clone());
        let long = "a long piece of text that will not fit in one column";
        sheet.update(cx, |state, _| {
            state.change(|s| s.enter(Pos::new(0, 0), long));
        });
        cx.update(|window, cx| window.render_frame(cx));
        sheet.read_with(cx, |state, _| {
            assert_eq!(state.sheet().style(Pos::new(0, 0)).mode, TextMode::Overflow);
            assert_eq!(state.row_top[1] - state.row_top[0], crate::grid::ROW_H);
        });
        cx.update(|window, cx| {
            assert!(window.try_find("clip-text").is_some());
            assert!(window.try_find("wrap-text").is_some());
            window.click("clip-text", cx);
            window.render_frame(cx);
        });
        sheet.read_with(cx, |state, _| {
            assert_eq!(state.sheet().style(Pos::new(0, 0)).mode, TextMode::Clip);
            assert_eq!(state.row_top[1] - state.row_top[0], crate::grid::ROW_H);
        });
        // Clicking Wrap switches to wrapping and makes the row tall enough for its lines.
        cx.update(|window, cx| {
            window.click("wrap-text", cx);
            window.render_frame(cx);
        });
        sheet.read_with(cx, |state, _| {
            assert_eq!(state.sheet().style(Pos::new(0, 0)).mode, TextMode::Wrap);
            let tall = state.row_top[1] - state.row_top[0];
            assert!(tall > crate::grid::ROW_H, "row grew to {tall}");
        });
        // Clicking Wrap again returns to overflowing; Clip then switches to cut-off.
        cx.update(|window, cx| {
            window.click("wrap-text", cx);
            window.render_frame(cx);
        });
        sheet.read_with(cx, |state, _| {
            assert_eq!(state.sheet().style(Pos::new(0, 0)).mode, TextMode::Overflow);
            assert_eq!(state.row_top[1] - state.row_top[0], crate::grid::ROW_H);
        });
    }

    #[gpui_kit::test]
    fn a_host_header_sits_in_the_sheets_toolbar_row(cx: &mut TestAppContext) {
        use gpui_kit::base::TestSupportExt as _;
        use gpui_kit::{InteractiveElement as _, Styled as _, div, px};
        struct WithHeader {
            sheet: Entity<SheetState>,
        }
        impl Render for WithHeader {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(
                    crate::Sheet::new(&self.sheet).header(
                        div()
                            .id("host-header")
                            .h(px(28.0))
                            .child("My table")
                            .test_support(),
                    ),
                )
            }
        }
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = cx.add_window_view(|window, cx| {
            let sheet = cx.new(|cx| SheetState::new(window, cx));
            WithHeader { sheet }
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("host-header").is_some(), "the host's header is drawn");
            assert!(window.try_find("format").is_some(), "beside the sheet's toolbar");
        });
        let _ = view;
    }

    #[gpui_kit::test]
    fn typing_writes_a_cell_and_tells_the_host(cx: &mut TestAppContext) {
        let (host, cx) = open(cx);
        let sheet = host.read_with(cx, |host, _| host.sheet.clone());
        let changes = host.read_with(cx, |host, _| host.changes.clone());
        cx.simulate_keystrokes("h");
        cx.update(|window, cx| window.render_frame(cx));
        cx.simulate_keystrokes("i");
        cx.update(|window, cx| window.render_frame(cx));
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| window.render_frame(cx));
        sheet.read_with(cx, |view, _| {
            assert_eq!(view.sheet().input(Pos::new(0, 0)), "hi");
            assert_eq!(view.selection().active, Pos::new(0, 1), "return moves down a row");
        });
        assert!(changes.get() >= 1, "the host was told the sheet changed");
    }

    #[gpui_kit::test]
    fn a_host_can_replace_the_sheet(cx: &mut TestAppContext) {
        let (host, cx) = open(cx);
        let sheet = host.read_with(cx, |host, _| host.sheet.clone());
        let mut next = Sheet::default();
        next.enter(Pos::new(1, 2), "=2+3");
        cx.update(|window, cx| {
            sheet.update(cx, |view, cx| view.set_sheet(next, window, cx));
            window.render_frame(cx);
        });
        sheet.read_with(cx, |view, _| {
            assert_eq!(view.sheet().input(Pos::new(1, 2)), "=2+3");
            assert_eq!(view.calc.display(view.sheet(), Pos::new(1, 2)), "5");
            assert_eq!(view.selection().active, Pos::new(0, 0));
        });
    }

    /// A 1×1 PNG.
    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0,
        0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5, 1,
        1, 39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    #[gpui_kit::test]
    fn a_picture_in_a_cell_previews_on_return_and_clears_with_backspace(
        cx: &mut TestAppContext,
    ) {
        let (host, cx) = open(cx);
        let sheet = host.read_with(cx, |host, _| host.sheet.clone());
        cx.update(|window, cx| {
            sheet.update(cx, |view, cx| {
                view.place_image(PNG, "dot.png", window, cx).unwrap();
            });
            window.render_frame(cx);
        });
        let key = sheet.update(cx, |view, _| {
            let key = view.sheet().image(Pos::new(0, 0)).unwrap().to_string();
            assert!(key.ends_with(".png"));
            assert_eq!(view.sheet().input(Pos::new(0, 0)), "dot.png");
            assert!(view.media.get(&key).is_some(), "the picture is ready to draw");
            key
        });
        // Return on a picture opens the preview instead of editing its file name.
        cx.update(|window, cx| {
            window.press("enter", cx);
            window.render_frame(cx);
        });
        cx.update(|window, cx| {
            sheet.update(cx, |view, _| {
                assert!(view.editing.is_none());
                let lb = view.preview.as_ref().expect("the viewer is open");
                assert_eq!(lb.key, key);
                assert!(lb.fit > 0.0 && lb.scale > 0.0);
            });
            assert!(window.try_find("lightbox").is_some(), "the viewer is drawn");
            assert!(window.try_find("lb-pill").is_some(), "its controls are drawn");
        });
        // Escape starts closing it; once the fade is done the viewer is gone.
        cx.update(|window, cx| {
            window.press("escape", cx);
            window.render_frame(cx);
        });
        sheet.read_with(cx, |view, _| {
            assert!(view.preview.as_ref().is_some_and(|lb| lb.closing.is_some()));
        });
        std::thread::sleep(std::time::Duration::from_millis(230));
        cx.update(|window, cx| window.render_frame(cx));
        sheet.read_with(cx, |view, _| assert!(view.preview.is_none()));
        cx.update(|window, cx| {
            window.press("backspace", cx);
            window.render_frame(cx);
        });
        sheet.read_with(cx, |view, _| {
            assert_eq!(view.sheet().image(Pos::new(0, 0)), None);
            assert_eq!(view.sheet().input(Pos::new(0, 0)), "");
        });
    }

    #[gpui_kit::test]
    fn the_builder_turns_parts_of_the_sheet_off(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);

        struct Bare {
            state: Entity<SheetState>,
        }
        impl Render for Bare {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(
                    crate::Sheet::new(&self.state)
                        .toolbar(false)
                        .formula_bar(false)
                        .scrollbars(false)
                        .context_menu(false)
                        .images(false)
                        .lightbox(false),
                )
            }
        }

        let (host, cx) = cx.add_window_view(|window, cx| Bare {
            state: cx.new(|cx| SheetState::new(window, cx)),
        });
        let state = host.read_with(cx, |host, _| host.state.clone());
        cx.update(|window, cx| window.render_frame(cx));
        state.read_with(cx, |view, _| {
            assert_eq!(
                view.features,
                Features {
                    toolbar: false,
                    formula_bar: false,
                    scrollbars: false,
                    context_menu: false,
                    images: false,
                    lightbox: false,
                }
            );
        });
        // With the viewer off a picture cell doesn't open one.
        cx.update(|window, cx| {
            state.update(cx, |view, cx| {
                view.place_image(PNG, "dot.png", window, cx).unwrap();
                view.select(Pos::new(0, 0), Pos::new(0, 0));
                assert!(!view.open_image_preview(cx));
            });
        });

        // Every part is on by default, as with a plain `Sheet::new(&state)`.
        let (host, cx) = open(cx);
        let state = host.read_with(cx, |host, _| host.sheet.clone());
        cx.update(|window, cx| window.render_frame(cx));
        state.read_with(cx, |view, _| assert_eq!(view.features, Features::default()));
    }
}

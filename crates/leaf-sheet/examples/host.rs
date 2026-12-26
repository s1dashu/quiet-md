//! A minimal host of the `leaf-sheet` plugin, the way any Leaf app embeds it:
//!
//! ```sh
//! cargo run -p leaf-sheet --example host
//! ```
//!
//! It builds a `SheetState` entity, listens for `SheetEvent::Changed`, and renders the `Sheet`
//! element with its parts turned on through the builder.

use gpui_kit::*;
use leaf_sheet::{Sheet, SheetEvent, SheetState};

struct Host {
    state: Entity<SheetState>,
    /// Keeps the change subscription alive for the window's lifetime.
    _changes: Subscription,
}

impl Host {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| SheetState::new(window, cx));
        let focus = state.read(cx).focus().clone();
        window.focus(&focus, cx);
        let _changes = cx.subscribe(&state, |_this, state, ev: &SheetEvent, cx| {
            if *ev == SheetEvent::Changed {
                // Persist the sheet here: `state.read(cx).sheet()`.
                let _sheet = state.read(cx).sheet();
            }
        });
        Self { state, _changes }
    }
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            Sheet::new(&self.state)
                .toolbar(true)
                .formula_bar(true)
                .scrollbars(true)
                .context_menu(true)
                .images(true)
                .lightbox(true),
        )
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            leaf_sheet::bind_keys(cx);
            cx.set_menus(leaf_sheet::menus());
            let bounds = Bounds::centered(None, size(px(1180.0), px(760.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(640.0), px(420.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("leaf-sheet host".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Host::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}

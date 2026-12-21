//! The launch floor's GPUI control (tools/perf/launch/control, docs/performance/launch-floor.md): the
//! least a GPUI app does between exec and its first frame. A window of Quiet's kind (transparent title
//! bar, its background) with one line of text and nothing else: no library, fonts, menus or settings.
//! `cargo build --profile dist --example launch_floor`, then tools/perf/launch/control/mkcontrol.sh.
use gpui::{div, prelude::*, px, rgb, size, App, Bounds, Context, Window, WindowBounds, WindowOptions, TitlebarOptions};

struct Hello;
impl Render for Hello {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(rgb(0xffffff)).p(px(40.)).child("Hello")
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Control".into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        };
        let open = cx.open_window(options, |_, cx| cx.new(|_| Hello));
        cx.spawn(async move |_| { open.await.expect("open the window"); }).detach();
    });
}

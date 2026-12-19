//! The window's side of `tray`: what a pick on the icon's menu does.
#![cfg_attr(target_family = "wasm", allow(dead_code))]

use crate::tray::Cmd;
use gpui::App;

pub fn handle(cmd: Cmd, cx: &mut App) {
    match cmd {
        Cmd::Open => crate::app::local_files::show_app(cx),
        Cmd::NewDoc => {
            crate::app::local_files::show_app(cx);
            // Once the window has listed its folders: a document needs one to go in.
            cx.spawn(async |cx| {
                for _ in 0..200 {
                    let done = cx.update(|cx| {
                        let Some(w) = crate::app::local_files::front_window(cx) else { return true };
                        w.update(cx, |ws, window, cx| { if ws.starting() { return false } ws.new_doc(window, cx); true }).unwrap_or(true)
                    });
                    if done { return }
                    cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                }
            }).detach();
        }
        Cmd::Update => crate::update::install(cx),
        Cmd::Quit => crate::app::quit(cx),
    }
}

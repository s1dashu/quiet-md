//! The window's side of `reminders`: the one look over every window's pages, and the system's
//! notification for what fell due.

use crate::app::Workspace;
use crate::reminders::{Due, once, once_due};
use gpui::{App, AsyncApp, Entity};
use std::time::Duration;

struct Started;
impl gpui::Global for Started {}

/// Once a launch, with the first window.
pub fn start(cx: &mut App) {
    if cx.has_global::<Started>() { return }
    cx.set_global(Started);
    cx.spawn(async |cx: &mut AsyncApp| {
        let mut last = crate::time::now_ms() as i64;
        // What is still to come, as the windows last showed it: with every window closed (Quiet
        // left in the tray, or after ⌘W on a Mac) nothing else says what falls due.
        let mut ahead: Vec<Due> = vec![];
        loop {
            let next = cx.update(|cx| {
                let ws = workspaces(cx);
                if ws.is_empty() { return ahead.iter().map(|d| d.2).filter(|t| *t > last).min() }
                ws.iter().filter_map(|w| w.read(cx).next_reminder(last, cx)).min()
            });
            let wait = next.map_or(60_000, |t| (t - last).clamp(250, 60_000)) as u64;
            cx.background_executor().timer(Duration::from_millis(wait)).await;
            let now = crate::time::now_ms() as i64;
            cx.update(|cx| {
                let _s = crate::devtools::span("reminders");
                let ws = workspaces(cx);
                let due: Vec<Vec<Due>> = if ws.is_empty() {
                    vec![ahead.iter().filter(|d| last < d.2 && d.2 <= now).cloned().collect()]
                } else {
                    ahead = once_due(ws.iter().map(|w| w.read(cx).due_reminders(now, i64::MAX, cx)).collect());
                    ws.iter().map(|w| w.read(cx).due_reminders(last, now, cx)).collect()
                };
                for (title, text) in once(due) { crate::app::notify_system(&title, &text, cx); }
            });
            last = now;
        }
    }).detach();
}

fn workspaces(cx: &App) -> Vec<Entity<Workspace>> {
    cx.windows().into_iter().filter_map(|w| crate::app::Win::of(w, cx)?.entity(cx).ok()).collect()
}

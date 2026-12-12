//! 日期提醒 as system notifications: one look for the whole app over every window's pages (a
//! window's open document read live, unsaved edits too), each reminder posted once however many
//! windows show it. Until the next one falls due, looked at least every minute (#497), and only
//! what fell due since the last look: not what was missed while the app was closed. With every
//! window closed, what the windows last showed still comes due. Posted as the system's
//! notification (`app::notify_system`): Notification Center on macOS, a toast on Windows, the
//! desktop's notifications on Linux.
use crate::app::Workspace;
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

/// A reminder that fell due on a page: its id, title, time and notification.
pub type Due = (String, String, i64, String);

/// What to post of each window's reminders due: each page's reminder once (title, notification),
/// however many windows show the page.
fn once(windows: Vec<Vec<Due>>) -> Vec<(String, String)> {
    let mut seen: Vec<(String, i64, String)> = vec![];
    let mut post = vec![];
    for (id, title, at, text) in windows.into_iter().flatten() {
        let key = (id, at, text);
        if seen.contains(&key) { continue }
        post.push((title, key.2.clone()));
        seen.push(key);
    }
    post
}

/// Each page's reminder once, as `once` posts them.
fn once_due(windows: Vec<Vec<Due>>) -> Vec<Due> {
    let mut out: Vec<Due> = vec![];
    for d in windows.into_iter().flatten() { if !out.iter().any(|o| (&o.0, o.2, &o.3) == (&d.0, d.2, &d.3)) { out.push(d) } }
    out
}

fn workspaces(cx: &App) -> Vec<Entity<Workspace>> {
    cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()?.entity(cx).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_windows_one_notification() {
        let due = |id: &str, at: i64| (id.to_string(), format!("{id} title"), at, format!("Reminder {at}"));
        // Both windows show page a's reminder; window two also has b's and a second one of a's.
        let post = once(vec![vec![due("a", 10)], vec![due("a", 10), due("b", 10), due("a", 20)]]);
        assert_eq!(post, [("a title".into(), "Reminder 10".into()), ("b title".into(), "Reminder 10".into()), ("a title".into(), "Reminder 20".into())]);
        assert!(once(vec![vec![], vec![]]).is_empty());
    }
}

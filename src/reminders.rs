//! 日期提醒 as system notifications: one look for the whole app over every window's pages (a
//! window's open document read live, unsaved edits too), each reminder posted once however many
//! windows show it. Until the next one falls due, looked at least every minute (#497), and only
//! what fell due since the last look: not what was missed while the app was closed. With every
//! window closed, what the windows last showed still comes due. Posted as the system's
//! notification (`app::notify_system`): Notification Center on macOS, a toast on Windows, the
//! desktop's notifications on Linux.

use gpui::App;
use std::rc::Rc;

/// How the shell plans its next look again now (`app::reminders`, set when it starts).
pub struct LookAgain(pub Rc<dyn Fn(&mut App)>);
impl gpui::Global for LookAgain {}

/// Plans the next look again now: a 倒计时 just set can end before the one planned, up to a minute
/// away (#791).
pub fn look_again(cx: &mut App) {
    if let Some(f) = cx.try_global::<LookAgain>().map(|l| l.0.clone()) { f(cx) }
}

/// A reminder that fell due on a page: its id, title, time and notification.
pub type Due = (String, String, i64, String);

/// What to post of each window's reminders due: each page's reminder once (title, notification),
/// however many windows show the page.
pub(crate) fn once(windows: Vec<Vec<Due>>) -> Vec<(String, String)> {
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
pub(crate) fn once_due(windows: Vec<Vec<Due>>) -> Vec<Due> {
    let mut out: Vec<Due> = vec![];
    for d in windows.into_iter().flatten() { if !out.iter().any(|o| (&o.0, o.2, &o.3) == (&d.0, d.2, &d.3)) { out.push(d) } }
    out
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

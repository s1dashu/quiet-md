//! The window's side of `reminders`: the one look over every window's pages, and the system's
//! notification for what fell due.

use crate::app::Workspace;
use crate::reminders::{Due, once, once_due};
use gpui::{App, AsyncApp, Entity};
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};

/// The looks' state, kept when `reminders::look_again` starts them over: when they last looked, and
/// what is still to come as the windows last showed it (with every window closed, Quiet left in the
/// tray or after ⌘W on a Mac, nothing else says what falls due).
struct Looks { last: Rc<Cell<i64>>, ahead: Rc<RefCell<Vec<Due>>>, task: Option<gpui::Task<()>> }
impl gpui::Global for Looks {}

/// Once a launch, with the first window.
pub fn start(cx: &mut App) {
    if cx.has_global::<Looks>() { return }
    cx.set_global(Looks { last: Rc::new(Cell::new(crate::time::now_ms() as i64)), ahead: Rc::default(), task: None });
    cx.set_global(crate::reminders::LookAgain(Rc::new(run)));
    run(cx);
}

fn run(cx: &mut App) {
    if !cx.has_global::<Looks>() { return }
    let (last, ahead) = { let l = cx.global::<Looks>(); (l.last.clone(), l.ahead.clone()) };
    let task = cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            let from = last.get();
            let next = cx.update(|cx| {
                let ws = workspaces(cx);
                if ws.is_empty() { return ahead.borrow().iter().map(|d| d.2).filter(|t| *t > from).min() }
                ws.iter().filter_map(|w| w.read(cx).next_reminder(from, cx)).min()
            });
            let wait = next.map_or(60_000, |t| (t - from).clamp(250, 60_000)) as u64;
            cx.background_executor().timer(Duration::from_millis(wait)).await;
            let now = crate::time::now_ms() as i64;
            cx.update(|cx| {
                let _s = crate::devtools::span("reminders");
                let ws = workspaces(cx);
                let due: Vec<Vec<Due>> = if ws.is_empty() {
                    vec![ahead.borrow().iter().filter(|d| from < d.2 && d.2 <= now).cloned().collect()]
                } else {
                    *ahead.borrow_mut() = once_due(ws.iter().map(|w| w.read(cx).due_reminders(now, i64::MAX, cx)).collect());
                    ws.iter().map(|w| w.read(cx).due_reminders(from, now, cx)).collect()
                };
                for (title, text) in once(due) { crate::app::notify_system(&title, &text, cx); }
            });
            last.set(now);
        }
    });
    // the task it replaces is dropped, and its wait with it
    cx.global_mut::<Looks>().task = Some(task);
}

fn workspaces(cx: &App) -> Vec<Entity<Workspace>> {
    cx.windows().into_iter().filter_map(|w| crate::app::Win::of(w, cx)?.entity(cx).ok()).collect()
}

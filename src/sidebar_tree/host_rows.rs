//! A group of rows an app embedding Quiet adds to the sidebar, after the folders (agent-im's 与我共享,
//! the documents shared with you on its server): a heading that folds them, as 置顶's does, and rows
//! the host names; a click hands the row back to the host (`HostSection::open`). Unset, the sidebar
//! is as ever. The host sets it with `set`; the sidebar draws it (`rows`), each row asking through
//! `HostAct`, and the window does what it asks.
use crate::sidebar::{ROW_GAP, ROW_ICON, ROW_R};
use crate::theme::{self, Theme};
use crate::ui::icon;
use gpui::*;
use std::rc::Rc;

/// One of the host's rows.
#[derive(Clone, Debug, PartialEq)]
pub struct HostRow {
    /// The host's own name for it, handed back when it is clicked.
    pub id: String,
    /// Empty: 未命名文档.
    pub title: String,
    /// An icon of Quiet's (`assets/icons`).
    pub icon: &'static str,
}

/// What a click on a row does: the host opens it (its `id`).
pub type OpenRow = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// The host's rows under their heading.
#[derive(Clone)]
pub struct HostSection {
    pub title: String,
    pub rows: Vec<HostRow>,
    pub open: OpenRow,
}

struct Host(Option<HostSection>);
impl Global for Host {}

/// The host's section, or `None` to take it away; the windows redraw when what they show changed.
/// True when it did (the title or the rows; a new `open` alone draws nothing new).
#[allow(dead_code)] // the host's: Quiet itself sets none (devtools' `hostrows` does, to check it)
pub fn set(section: Option<HostSection>, cx: &mut App) -> bool {
    let changed = !same(cx.try_global::<Host>().and_then(|h| h.0.as_ref()), section.as_ref());
    cx.set_global(Host(section));
    if changed { cx.refresh_windows(); }
    changed
}

/// The host's section, when it has rows to show.
pub(crate) fn get(cx: &App) -> Option<HostSection> { cx.try_global::<Host>().and_then(|h| h.0.clone()).filter(|s| !s.rows.is_empty()) }

fn same(a: Option<&HostSection>, b: Option<&HostSection>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.title == b.title && a.rows == b.rows,
        (None, None) => true,
        _ => false,
    }
}

/// What a row asks.
#[derive(Clone)]
pub(crate) enum HostAct { Open(String) }
pub(crate) type OnHost = Rc<dyn Fn(HostAct, &mut Window, &mut App)>;

/// The rows, under the heading the window draws (`footer::section`, its third fold): each the list's
/// own row, its icon and its title in the label column.
pub(crate) fn rows(section: &HostSection, to: &OnHost) -> Div {
    div().flex().flex_col().children(section.rows.iter().map(|r| {
        let title = if r.title.trim().is_empty() { crate::l10n::label("未命名文档") } else { r.title.clone() };
        let (to, id) = (to.clone(), r.id.clone());
        div()
            .id(SharedString::from(format!("host-row-{}", r.id)))
            .relative().children(crate::devtools::row_probe(title.clone()))
            .h(px(crate::sidebar::DOC_ROW_H))
            .mb(px(ROW_GAP))
            .pl(px(6.))
            .pr(px(4.))
            .flex()
            .items_center()
            .rounded(px(ROW_R))
            .cursor_default()
            .text_size(px(theme::ui_font()))
            .line_height(px(20.))
            .text_color(Theme::sidebar_text())
            .hover(|s| s.bg(Theme::sidebar_hover()))
            .child(div().size(px(20.)).flex_none().flex().items_center().justify_center().mr(px(9.)).child(icon(r.icon, ROW_ICON, Theme::icon())))
            .child(div().flex_1().min_w_0().truncate().child(title))
            .on_click(move |_, window, cx| to(HostAct::Open(id.clone()), window, cx))
    }))
}

#[cfg(test)]
mod tests {
    use super::{HostRow, HostSection, get, same, set};
    use gpui::TestAppContext;
    use std::rc::Rc;

    fn section(title: &str, rows: &[&str]) -> HostSection {
        HostSection { title: title.into(), rows: rows.iter().map(|t| HostRow { id: t.to_lowercase(), title: t.to_string(), icon: "doc" }).collect(), open: Rc::new(|_, _, _| {}) }
    }

    /// A host setting the same rows again redraws nothing; another title, other rows, or none, do.
    #[test]
    fn a_section_set_again_is_the_same() {
        let a = section("Shared with me", &["Plan", "Notes"]);
        assert!(same(Some(&a), Some(&section("Shared with me", &["Plan", "Notes"]))));
        assert!(!same(Some(&a), Some(&section("Shared", &["Plan", "Notes"]))));
        assert!(!same(Some(&a), Some(&section("Shared with me", &["Plan"]))));
        assert!(!same(Some(&a), None) && !same(None, Some(&a)) && same(None, None));
    }

    #[gpui::test]
    fn set_tells_whether_the_sidebar_changed(cx: &mut TestAppContext) {
        cx.update(|cx| {
            assert!(get(cx).is_none(), "no host: no section");
            assert!(set(Some(section("Shared with me", &["Plan"])), cx));
            assert!(!set(Some(section("Shared with me", &["Plan"])), cx), "the same rows again");
            assert_eq!(get(cx).map(|s| s.rows.len()), Some(1));
            assert!(set(Some(section("Shared with me", &[])), cx));
            assert!(get(cx).is_none(), "a section with no rows shows nothing");
            assert!(set(None, cx));
            assert!(!set(None, cx));
        });
    }
}

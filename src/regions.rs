//! The window's parts for the keyboard: the sidebar, the header and the page. F6 and ⇧F6 take the
//! focus to the next or previous part (VS Code's Focus Next Part, the browsers' F6), to its first
//! control, for the sidebar its tree's cursor (`tree_keys`), for a document its caret; Esc in the sidebar or the header goes back to the
//! document. Tab then walks the part's controls. Neither key reaches into the page's own: the editor
//! keeps its Tab, Esc and Vim keys, F6 is the only key taken there. See docs/design/FOCUS.md.
 
use gpui::*;

actions!(workspace, [FocusNextPart, FocusPrevPart]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("f6", FocusNextPart, None), KeyBinding::new("shift-f6", FocusPrevPart, None)]);
}

/// The parts' focus handles, on their containers (`part`).
pub struct Parts { pub sidebar: FocusHandle, pub header: FocusHandle, pub page: FocusHandle }
impl Parts { pub fn new(cx: &mut App) -> Self { Parts { sidebar: cx.focus_handle(), header: cx.focus_handle(), page: cx.focus_handle() } } }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part { Sidebar, Notes, Header, Page }

/// The part after (or before) `at` among those shown, round the end; from none, the first (last).
pub fn next_part(shown: &[Part], at: Option<Part>, forward: bool) -> Option<Part> {
    crate::design::focus::pick(shown, at.as_ref(), forward).map(|i| shown[i])
}

#[cfg(test)]
mod tests {
    use super::{Part::*, next_part};

    #[test]
    fn f6_goes_round_the_parts_shown() {
        let all = [Sidebar, Header, Page];
        assert_eq!(next_part(&all, Some(Page), true), Some(Sidebar));
        assert_eq!(next_part(&all, Some(Sidebar), true), Some(Header));
        assert_eq!(next_part(&all, Some(Sidebar), false), Some(Page));
        assert_eq!(next_part(&all, None, true), Some(Sidebar), "from the window's own keys: the first");
        assert_eq!(next_part(&[Page], Some(Page), true), Some(Page), "focus mode: the page alone");
        assert_eq!(next_part(&[Sidebar, Page], Some(Page), true), Some(Sidebar), "a folder's page has no header part");
    }
}

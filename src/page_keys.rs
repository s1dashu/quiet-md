//! A folder page's cards (or rows) from the keyboard (WAI-ARIA's grid / listbox): the items are one
//! tab stop; a cursor item takes ← → (the grid), ↑ ↓ (a row of cards in the grid), Home End, ↩ or
//! Space to open it (in 批量管理, to check it), F2 to rename, ⇧F10 or the menu key for its menu. The
//! cursor follows the items' list, not the cards drawn (the page draws only what shows), and
//! scrolls the page to show its item. See docs/design/FOCUS.md.
 
use gpui::*;
use std::cell::{Cell, RefCell};

/// The page's items for the keys: their focus, the cursor, and what the last frame laid out.
pub struct PageNav {
    pub handle: FocusHandle,
    pub cursor: Option<String>,
    /// Cards in a row (1 in the list), and the items in order, as drawn last.
    pub cols: Cell<usize>,
    pub ids: RefCell<Vec<String>>,
    /// The item with the ring this frame (shared with the cards that draw it).
    pub lit: std::rc::Rc<RefCell<Option<String>>>,
}
impl PageNav {
    pub fn new(cx: &mut App) -> Self { PageNav { handle: cx.focus_handle().tab_stop(true), cursor: None, cols: Cell::new(1), ids: RefCell::new(vec![]), lit: Default::default() } }
}

/// Where `key` takes the cursor at `at` among `n` items `cols` to a row.
pub fn page_step(n: usize, cols: usize, at: Option<usize>, key: &str) -> Option<usize> {
    if n == 0 { return None }
    let cols = cols.max(1);
    let Some(i) = at.filter(|&i| i < n) else { return matches!(key, "left" | "right" | "up" | "down" | "home" | "end").then_some(if key == "end" { n - 1 } else { 0 }) };
    Some(match key {
        "right" if cols > 1 => (i + 1).min(n - 1),
        "left" if cols > 1 => i.saturating_sub(1),
        "down" => if i + cols < n { i + cols } else { i },
        "up" => i.checked_sub(cols).unwrap_or(i),
        "home" => 0,
        "end" => n - 1,
        "pagedown" => (i + cols * 4).min(n - 1),
        "pageup" => i.saturating_sub(cols * 4),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::page_step;

    #[test]
    fn arrows_walk_the_grid() {
        // 7 cards, 3 to a row
        assert_eq!(page_step(7, 3, Some(1), "down"), Some(4));
        assert_eq!(page_step(7, 3, Some(4), "down"), Some(4), "no card under it: stays");
        assert_eq!(page_step(7, 3, Some(5), "up"), Some(2));
        assert_eq!(page_step(7, 3, Some(0), "up"), Some(0));
        assert_eq!(page_step(7, 3, Some(2), "right"), Some(3), "on to the next row");
        assert_eq!(page_step(7, 3, Some(6), "right"), Some(6));
        assert_eq!(page_step(7, 3, Some(3), "end"), Some(6));
        assert_eq!(page_step(7, 1, Some(3), "right"), None, "the list: ← → aren't its");
        assert_eq!(page_step(7, 1, Some(3), "down"), Some(4));
        assert_eq!(page_step(7, 3, None, "down"), Some(0));
        assert_eq!(page_step(0, 3, None, "down"), None);
    }
}

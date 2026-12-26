//! Typing into a cell: the formula being written, pointing at cells to name them, and
//! completing function names.

use std::ops::Range;

use gpui_kit::*;

use crate::sheet::SheetState;
use crate::engine::functions::{COMMON, FUNCTIONS, Function};
use crate::engine::parse::{self, Tok};
use crate::engine::refs::Reference;
use crate::engine::{Pos, Rect};
use crate::grid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Cell,
    Bar,
}

impl Place {
    /// The element id the editor is drawn with.
    pub fn key(self) -> &'static str {
        match self {
            Self::Cell => "cell-input",
            Self::Bar => "bar-input",
        }
    }
}

pub struct Editing {
    pub pos: Pos,
    pub place: Place,
    /// Started by typing over the cell, so arrow keys finish the entry instead of moving the
    /// caret.
    pub fresh: bool,
    /// The last reference written by pointing: where it starts and its text. The next one
    /// replaces it while the caret is still at its end.
    pointed: Option<(usize, String)>,
    /// The cells `pointed` names, from the first one pressed.
    point: (Pos, Pos),
    /// The highlighted completion.
    pub pick: usize,
}

impl SheetState {
    /// The text in the editor.
    pub fn input_text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    fn caret(&self, cx: &App) -> usize {
        self.input.read(cx).cursor()
    }

    fn set_input(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
    }

    /// Puts the caret where the editor is, the way gpui-base's own inputs take focus (the
    /// focus handle plus the caret's blink).
    pub fn focus_editor(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Edits the active cell. `typed` replaces what it holds; `None` keeps it.
    pub fn begin_edit(
        &mut self,
        place: Place,
        typed: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = self.sel().active;
        let text = typed
            .map(str::to_string)
            .unwrap_or_else(|| self.sheet().input(pos).to_string());
        self.ime_preedit.clear();
        self.ime_selected = 0..0;
        self.set_input(&text, window, cx);
        self.sel = crate::sheet::Selection::cell(pos);
        self.editing = Some(Editing {
            pos,
            place,
            fresh: typed.is_some(),
            pointed: None,
            point: (pos, pos),
            pick: 0,
        });
        grid::reveal(self, pos);
        self.focus_editor(window, cx);
        cx.notify();
    }

    /// Keeps what was typed. Without an edit in progress, does nothing.
    pub fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.editing.take() else { return };
        let text = tidy(&self.input_text(cx));
        if text != self.sheet().input(e.pos) {
            self.change(|s| s.enter(e.pos, &text));
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Whether pressing a cell now names it in the formula rather than selecting it.
    pub fn can_point(&self, cx: &App) -> bool {
        let Some(e) = &self.editing else { return false };
        let caret = self.caret(cx);
        let text = self.input_text(cx);
        if !text.starts_with('=') || caret == 0 {
            return false;
        }
        if let Some((start, s)) = &e.pointed
            && caret == start + s.len()
            && text.get(*start..caret) == Some(s)
        {
            return true;
        }
        let before = text[..caret].trim_end().chars().next_back();
        let after = text[caret..].chars().next();
        before.is_some_and(|c| "=+-*/^&(,;<>:".contains(c))
            && !after.is_some_and(|c| c.is_alphanumeric() || c == '$')
    }

    /// Writes the cells from `a` to `b` at the caret, over the ones last pointed at.
    pub fn point_at(&mut self, a: Pos, b: Pos, window: &mut Window, cx: &mut Context<Self>) {
        let caret = self.caret(cx);
        let text = Rect::new(a, b).to_string();
        let Some(e) = &mut self.editing else { return };
        let start = match &e.pointed {
            Some((start, s)) if caret == start + s.len() => *start,
            _ => caret,
        };
        e.pointed = Some((start, text.clone()));
        e.point = (a, b);
        self.input.update(cx, |input, cx| {
            input.set_selections(vec![(start..caret, false)], cx);
            // `replace` swaps the selected range; `insert` would add after the caret and leave
            // the old reference in place.
            input.replace(text, window, cx);
        });
        self.focus_editor(window, cx);
        cx.notify();
    }

    /// Function names starting with the word at the caret.
    pub fn completions(&self, cx: &App) -> Vec<&'static Function> {
        if self.editing.is_none() {
            return Vec::new();
        }
        let text = self.input_text(cx);
        let caret = self.caret(cx);
        if !text.starts_with('=') {
            return Vec::new();
        }
        let word = word_before(&text[..caret]).to_ascii_uppercase();
        if word.is_empty()
            || !word.starts_with(|c: char| c.is_ascii_alphabetic())
            || text[caret..].starts_with('(')
        {
            return Vec::new();
        }
        let mut found: Vec<_> = FUNCTIONS
            .iter()
            .filter(|f| f.name.starts_with(&word))
            .collect();
        found.sort_by_key(|f| {
            COMMON
                .iter()
                .position(|c| *c == f.name)
                .unwrap_or(COMMON.len())
        });
        found.truncate(7);
        found
    }

    /// The function whose arguments the caret is among.
    pub fn signature(&self, cx: &App) -> Option<&'static Function> {
        self.editing.as_ref()?;
        let text = self.input_text(cx);
        let caret = self.caret(cx);
        let head = text.get(..caret)?.strip_prefix('=')?;
        let mut open: Vec<Option<String>> = Vec::new();
        let mut last = None;
        for t in parse::tokenize(head).0 {
            match t.tok {
                Tok::Open => open.push(last.take()),
                Tok::Close => {
                    open.pop();
                }
                Tok::Name(n) => {
                    last = Some(n);
                    continue;
                }
                _ => {}
            }
            last = None;
        }
        let name = open.into_iter().rev().flatten().next()?;
        FUNCTIONS.iter().find(|f| f.name == name)
    }

    pub fn complete(&mut self, f: &Function, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input_text(cx);
        let caret = self.caret(cx);
        let start = caret - word_before(&text[..caret]).len();
        let insert = format!("{}(", f.name);
        self.input.update(cx, |input, cx| {
            input.set_selections(vec![(start..caret, false)], cx);
            input.replace(insert, window, cx);
        });
        if let Some(e) = &mut self.editing {
            e.pick = 0;
        }
        self.focus_editor(window, cx);
        cx.notify();
    }

    /// Keys while a cell is being edited, before the text field sees them. Returns whether the
    /// key was taken.
    pub fn edit_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // While an input method is composing, keys like Enter, Escape and the arrows belong to it:
        // they pick or confirm candidates, not the cell.
        if self.input.read(cx).is_composing() {
            return false;
        }
        let ks = &ev.keystroke;
        let (shift, cmd, alt) = (ks.modifiers.shift, ks.modifiers.platform, ks.modifiers.alt);
        let options = self.completions(cx);
        let can_point = self.can_point(cx);
        if self.editing.is_none() {
            return false;
        }
        let pick = self
            .editing
            .as_ref()
            .map_or(0, |e| e.pick.min(options.len().saturating_sub(1)));
        let key = ks.key.as_str();
        let arrow = match key {
            "left" => Some((-1, 0)),
            "right" => Some((1, 0)),
            "up" => Some((0, -1)),
            "down" => Some((0, 1)),
            _ => None,
        };
        match key {
            "escape" => self.cancel_edit(window, cx),
            "enter" | "tab" if !options.is_empty() && !shift => {
                self.complete(options[pick], window, cx);
            }
            "enter" => {
                self.commit(window, cx);
                self.next_row(shift);
            }
            "tab" => {
                self.commit(window, cx);
                self.next_col(shift);
            }
            "down" if !options.is_empty() => {
                if let Some(e) = &mut self.editing {
                    e.pick = (pick + 1) % options.len();
                }
                cx.notify();
            }
            "up" if !options.is_empty() => {
                if let Some(e) = &mut self.editing {
                    e.pick = (pick + options.len() - 1) % options.len();
                }
                cx.notify();
            }
            "f2" => {
                if let Some(e) = &mut self.editing {
                    e.fresh = !e.fresh;
                }
            }
            "f4" => self.cycle_absolute(window, cx),
            _ if arrow.is_some() && !cmd && !alt => {
                let fresh = self
                    .editing
                    .as_ref()
                    .is_some_and(|e| e.fresh && e.place == Place::Cell);
                if !fresh {
                    // Arrow keys move the caret in a cell the person is not typing over.
                    if let Some(e) = &mut self.editing {
                        e.pick = 0;
                    }
                    return false;
                }
                let step = arrow.expect("checked by the guard");
                if can_point {
                    let (continuing, point, pos) = self
                        .editing
                        .as_ref()
                        .map_or((false, (Pos::new(0, 0), Pos::new(0, 0)), Pos::new(0, 0)), |e| {
                            (e.pointed.is_some(), e.point, e.pos)
                        });
                    let (a, b) = if continuing { point } else { (pos, pos) };
                    let sheet = self.sheet();
                    let to = grid::step(sheet, b, step);
                    self.point_at(
                        if shift && continuing { a } else { to },
                        to,
                        window,
                        cx,
                    );
                    grid::reveal(self, to);
                } else if self.input_text(cx).starts_with('=') {
                    return false;
                } else {
                    self.commit(window, cx);
                    self.go(step, false);
                }
                cx.notify();
            }
            _ => {
                if let Some(e) = &mut self.editing {
                    e.pick = 0;
                }
                return false;
            }
        }
        cx.notify();
        true
    }

    /// F4 steps the reference at the caret through `A1`, `$A$1`, `A$1`, `$A1`.
    fn cycle_absolute(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input_text(cx);
        let caret = self.caret(cx);
        let found = parse::references(&text)
            .into_iter()
            .find(|(_, s)| s.start <= caret && caret <= s.end);
        let Some((mut r, span)) = found else { return };
        let next = |col: bool, row: bool| match (col, row) {
            (false, false) => (true, true),
            (true, true) => (false, true),
            (false, true) => (true, false),
            (true, false) => (false, false),
        };
        let abs = |r: &Reference| {
            (
                r.start.col.is_some_and(|a| a.abs),
                r.start.row.is_some_and(|a| a.abs),
            )
        };
        let (col, row) = next(abs(&r).0, abs(&r).1);
        for corner in [Some(&mut r.start), r.end.as_mut()].into_iter().flatten() {
            if let Some(a) = &mut corner.col {
                a.abs = col;
            }
            if let Some(a) = &mut corner.row {
                a.abs = row;
            }
        }
        let insert = r.to_string();
        self.input.update(cx, |input, cx| {
            input.set_selections(vec![(span.start..span.end, false)], cx);
            input.replace(insert, window, cx);
        });
        cx.notify();
    }
}

/// The grid owns the input method while it has the keyboard. GPUI has no cursor element
/// like Rune's `ime_cursor`, so the grid registers itself as the focused window's input handler
/// during paint (`window.handle_input` in `grid::view`): while a cell is only selected, the
/// system input method composes here, and the preedit is drawn in the active cell. Committing
/// starts a real edit with the composed text.
impl EntityInputHandler for SheetState {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let utf16: Vec<u16> = self.ime_preedit.encode_utf16().collect();
        let start = range.start.min(utf16.len());
        let end = range.end.min(utf16.len()).max(start);
        if adjusted_range.is_some() {
            *adjusted_range = Some(start..end);
        }
        Some(String::from_utf16_lossy(&utf16[start..end]))
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let len = self.ime_preedit.encode_utf16().count();
        let start = self.ime_selected.start.min(len);
        let end = self.ime_selected.end.min(len).max(start);
        Some(UTF16Selection {
            range: start..end,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        (!self.ime_preedit.is_empty()).then(|| 0..self.ime_preedit.encode_utf16().count())
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.ime_preedit.clear();
        self.ime_selected = 0..0;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The composed word is committed: it starts the cell's edit.
        self.ime_preedit.clear();
        self.ime_selected = 0..0;
        if text.is_empty() {
            cx.notify();
        } else {
            self.begin_edit(Place::Cell, Some(text), window, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_preedit = new_text.to_string();
        let end = self.ime_preedit.encode_utf16().count();
        self.ime_selected = new_selected_range.unwrap_or(end..end);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // The system places its candidate window against this rect, which is the active cell.
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

fn word_before(text: &str) -> &str {
    let start = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_alphanumeric() || *c == '.')
        .last()
        .map_or(text.len(), |(i, _)| i);
    &text[start..]
}

/// Capitalizes a formula's names and references, and closes parentheses left open at its end.
pub fn tidy(input: &str) -> String {
    let Some(body) = input.strip_prefix('=').filter(|b| !b.trim().is_empty()) else {
        return input.into();
    };
    let (tokens, complete) = parse::tokenize(body);
    if !complete {
        return input.into();
    }
    let mut out = String::from("=");
    let mut last = 0;
    let mut open = 0usize;
    for t in tokens {
        out.push_str(&body[last..t.span.start]);
        last = t.span.end;
        match &t.tok {
            Tok::Ref(r) => out.push_str(&r.to_string()),
            Tok::Name(n) => out.push_str(n),
            _ => out.push_str(&body[t.span]),
        }
        match t.tok {
            Tok::Open => open += 1,
            Tok::Close => open = open.saturating_sub(1),
            _ => {}
        }
    }
    out.push_str(&body[last..]);
    out.extend(std::iter::repeat_n(')', open));
    out
}

#[cfg(test)]
mod tests {
    use super::tidy;

    #[test]
    fn finished_formulas_are_tidied() {
        assert_eq!(tidy("=sum(a1:b2"), "=SUM(A1:B2)");
        assert_eq!(
            tidy("=if(a1>1, \"yes (ok\", round(b$2"),
            "=IF(A1>1, \"yes (ok\", ROUND(B$2))"
        );
        assert_eq!(tidy("=\"open"), "=\"open");
        assert_eq!(tidy("sum(a1"), "sum(a1");
    }
}

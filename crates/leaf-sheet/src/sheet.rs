//! The spreadsheet plugin's state: one sheet, its selection, editing, undo and commands.
//!
//! A host embeds [`SheetState`] as an entity, renders it, and listens for [`SheetEvent`] to know
//! when the sheet's contents changed.

use std::cell::Cell as StdCell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use chrono::Local;
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::theme::Theme as ComponentTheme;
use gpui_kit::*;

use crate::actions::Clip;
use crate::edit::{Editing, Place};
use crate::engine::{Calc, Pos, Rect, Sheet, date};
use crate::grid::{self, Band};
use crate::lightbox::Lightbox;
use crate::media::MediaStore;

const UNDO_LIMIT: usize = 200;

/// The active cell, and the opposite corner of the rectangle selected from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub active: Pos,
    pub far: Pos,
}

impl Selection {
    pub const fn cell(p: Pos) -> Self {
        Self { active: p, far: p }
    }

    pub fn rect(&self) -> Rect {
        Rect::new(self.active, self.far)
    }
}

/// Which colour palette floats over the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popover {
    TextColor,
    Fill,
}

/// What a held pointer is doing in the grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    Select,
    Columns,
    Rows,
    /// Writing a reference into the open formula: the cell the press began at.
    Point(Pos),
    Fill(Rect),
    Resize { col: u32, from: f32, start_x: f32 },
}

/// What a [`SheetState`] tells its host about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SheetEvent {
    /// The sheet changed (an edit, undo, paste, formatting or a row or column splice). Read the
    /// new contents with [`SheetState::sheet`].
    Changed,
    /// Escape with nothing left to cancel: back to the host (the editor closes the sheet's
    /// editing view, as `BoardEvent::Close` does for a board).
    Close,
}

/// Which parts of the sheet a host shows, set on the [`Sheet`](crate::Sheet) element. Every
/// feature is on by default; a host turns off what it doesn't want:
///
/// ```ignore
/// let state = cx.new(|cx| SheetState::new(window, cx));
/// Sheet::new(&state).formula_bar(false).scrollbars(false)
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Features {
    /// The formatting toolbar above the formula bar (bold, italic, colours, alignment, number
    /// format, totals, sort, copy as CSV).
    pub toolbar: bool,
    /// The formula bar between the toolbar and the grid.
    pub formula_bar: bool,
    /// The overlay scrollbars on the grid's right and bottom edges.
    pub scrollbars: bool,
    /// The menu a right press opens over the grid.
    pub context_menu: bool,
    /// Picture cells: showing pictures in cells, pasting or inserting them, and the image items
    /// in the context menu.
    pub images: bool,
    /// The full-window viewer a picture opens in (double click, Return, View Image).
    pub lightbox: bool,
}

impl Default for Features {
    fn default() -> Self {
        Self {
            toolbar: true,
            formula_bar: true,
            scrollbars: true,
            context_menu: true,
            images: true,
            lightbox: true,
        }
    }
}

pub struct SheetState {
    pub focus: FocusHandle,
    /// What a held pointer is doing in the grid.
    pub hold: Option<Hold>,
    pub sheet: Sheet,
    pub sel: Selection,
    pub calc: Calc,
    /// The text being edited in a cell or the formula bar.
    pub input: Entity<InputState>,
    pub editing: Option<Editing>,
    /// Return goes back to the column a run of Tabs began in.
    pub tab_from: Option<u32>,
    /// Which colour palette floats over the grid, and where it was asked for.
    pub popover: Option<(Popover, Point<Pixels>)>,
    /// Which toolbar button opened the popup menu on screen, so it can look pressed.
    pub menu_owner: Option<&'static str>,
    /// Cells copied or cut, for pasting whole.
    pub clip: Option<Clip>,
    /// The popup menu on screen, and where its top-left corner sits.
    pub open_menu: Option<(Entity<PopupMenu>, Point<Pixels>)>,
    /// Text an input method is composing over the active cell, not yet in the cell.
    pub ime_preedit: String,
    /// Where the input method's selection sits in `ime_preedit`, in UTF-16 units.
    pub ime_selected: Range<usize>,
    /// Where the pointer was during a held drag, for scrolling at the grid's edge.
    pub drag_pos: Option<[f32; 2]>,
    /// Whether the edge-scrolling task is running.
    pub drag_scroll: bool,
    menu_sub: Option<Subscription>,
    /// The grid's scroll offset in pixels, always at least zero.
    pub scroll: [f32; 2],
    /// The top of each row in sheet coordinates, recomputed when the sheet or a width changes:
    /// rows holding wrapped text are taller.
    pub row_top: Vec<f32>,
    /// The grid area's rect in the window: `[x, y, w, h]`.
    pub viewport: Rc<StdCell<[f32; 4]>>,
    /// The rows and columns currently drawn.
    pub band: Band,
    /// The grid's scroll offset and range, shared with the overlay scrollbars.
    pub scrollbar: Rc<StdCell<[f32; 4]>>,
    /// The pictures kept beside the sheet, and the decoded ones ready to draw.
    pub media: MediaStore,
    /// The picture open over the grid, in the lightbox.
    pub preview: Option<Lightbox>,
    /// Which parts of the sheet the host shows.
    pub(crate) features: Features,
    pub undo: Vec<(Sheet, Selection)>,
    pub redo: Vec<(Sheet, Selection)>,
    /// Whether the host has yet to be told the sheet changed.
    pub(crate) dirty: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SheetEvent> for SheetState {}

/// The local date and time as a spreadsheet serial.
pub fn now_serial() -> f64 {
    let ms = chrono::Utc::now().timestamp_millis();
    let offset = i64::from(Local::now().offset().local_minus_utc()) * 1000;
    (ms + offset) as f64 / 86_400_000.0 + date::UNIX_EPOCH
}

impl SheetState {
    /// An empty sheet.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_sheet(Sheet::default(), window, cx)
    }

    /// A view of `sheet`, which it takes over.
    pub fn with_sheet(sheet: Sheet, window: &mut Window, cx: &mut Context<Self>) -> Self {
        ComponentTheme::sync_system_appearance(Some(window), cx);
        let focus = cx.focus_handle();
        let input = cx.new(|cx| InputState::new(window, cx));
        let input_sub = cx.subscribe_in(
            &input,
            window,
            |this, _input, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) && this.editing.is_some() {
                    cx.notify();
                }
            },
        );
        let appearance_sub = cx.observe_window_appearance(window, |_this, window, cx| {
            ComponentTheme::sync_system_appearance(Some(window), cx);
            cx.notify();
        });
        let mut this = Self {
            focus,
            hold: None,
            sheet,
            sel: Selection::cell(Pos::new(0, 0)),
            calc: Calc::default(),
            input,
            editing: None,
            tab_from: None,
            popover: None,
            menu_owner: None,
            clip: None,
            open_menu: None,
            ime_preedit: String::new(),
            ime_selected: 0..0,
            drag_pos: None,
            drag_scroll: false,
            menu_sub: None,
            scroll: [0.0, 0.0],
            row_top: Vec::new(),
            viewport: Rc::default(),
            band: Band::default(),
            scrollbar: Rc::default(),
            media: MediaStore::new(None),
            preview: None,
            features: Features::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            dirty: false,
            _subscriptions: vec![input_sub, appearance_sub],
        };
        this.clamp_selection();
        this.load_images();
        this.recalc();
        this
    }

    /// Where pictures are kept on disk (`<dir>/images`); without one they only live in memory.
    pub fn media_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.media = MediaStore::new(dir.as_deref());
        self.load_images();
        self
    }

    /// The pictures the host knows this sheet needs, read into the store ahead of drawing.
    pub fn load_images(&mut self) {
        let keys: Vec<String> = self
            .sheet
            .cells()
            .values()
            .filter_map(|c| c.image.as_ref().map(|k| k.to_string()))
            .collect();
        self.media.load_all(keys);
    }

    /// Whether a cell or the formula bar is being typed in.
    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    /// The sheet as it stands.
    pub fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    /// The selected cells.
    pub fn selection(&self) -> Selection {
        self.sel
    }

    /// The selected cells, as the grid and its editor reach them.
    pub fn sel(&self) -> Selection {
        self.sel
    }

    /// The focus handle the keyboard goes to for the grid to take keys.
    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    /// Replaces the sheet with `sheet`, as when the host opens another document. Undo history is
    /// cleared and the selection returns to the top-left cell.
    pub fn set_sheet(&mut self, sheet: Sheet, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(window, cx);
        self.sheet = sheet;
        self.editing = None;
        self.popover = None;
        self.hold = None;
        self.tab_from = None;
        self.ime_preedit.clear();
        self.ime_selected = 0..0;
        self.drag_pos = None;
        self.scroll = [0.0, 0.0];
        self.preview = None;
        self.undo.clear();
        self.redo.clear();
        self.sel = Selection::cell(Pos::new(0, 0));
        self.clamp_selection();
        self.load_images();
        self.recalc();
        self.band = grid::band(self);
        cx.notify();
    }

    /// Takes the text being edited as the cell's value, so the host reads a settled sheet.
    pub fn flush(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(window, cx);
    }

    /// Takes a scroll offset dragged on the scrollbars, and republishes the scroll range they
    /// cover for the current viewport.
    pub fn sync_scrollbar(&mut self) {
        let [_, _, w, h] = self.viewport.get();
        let [max_x, max_y] = grid::scroll_max(self, [w, h]);
        let [x, y, ..] = self.scrollbar.get();
        if [x, y] != self.scroll {
            self.scroll = [x.clamp(0.0, max_x), y.clamp(0.0, max_y)];
        } else {
            self.scroll[0] = self.scroll[0].clamp(0.0, max_x);
            self.scroll[1] = self.scroll[1].clamp(0.0, max_y);
        }
        self.scrollbar
            .set([self.scroll[0], self.scroll[1], w + max_x, h + max_y]);
    }

    /// The decoded picture for `key`, if its file is there.
    pub fn picture(&self, key: &str) -> Option<std::sync::Arc<gpui_kit::Image>> {
        self.media.get(key)
    }

    /// The picture in the active cell: its key, and the file name the cell shows.
    pub fn active_image(&self) -> Option<(String, String)> {
        let p = self.sel.active;
        let cell = self.sheet.cell(p)?;
        let key = cell.image.as_ref()?;
        Some((key.to_string(), cell.input.to_string()))
    }

    /// Keeps a picture in the pictures folder and puts it in the active cell.
    pub fn place_image(
        &mut self,
        bytes: &[u8],
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.commit(window, cx);
        let key = self.media.save(bytes, name)?;
        let p = self.sel.active;
        let name = name.to_string();
        self.change(|s| s.set_image(p, &key, &name));
        self.select(p, p);
        cx.notify();
        Ok(())
    }

    pub fn recalc(&mut self) {
        self.calc.run(&self.sheet, now_serial());
        self.row_top = grid::row_tops(self);
    }

    pub(crate) fn clamp_selection(&mut self) {
        let (cols, rows) = (self.sheet.cols(), self.sheet.rows());
        let clamp = |p: Pos| Pos::new(p.col.min(cols - 1), p.row.min(rows - 1));
        self.sel = Selection {
            active: clamp(self.sel.active),
            far: clamp(self.sel.far),
        };
    }

    /// Opens a popup menu at `at`, closing any other.
    pub fn popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        at: Point<Pixels>,
        build: impl FnOnce(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) {
        let focus = self.focus.clone();
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
            build(menu.action_context(focus), window, cx)
        });
        let this = cx.weak_entity();
        let sub = window.subscribe(&menu, cx, move |_, _: &DismissEvent, _window, cx| {
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| {
                    this.open_menu = None;
                    this.menu_sub = None;
                    this.menu_owner = None;
                    cx.notify();
                });
            }
        });
        menu.focus_handle(cx).focus(window, cx);
        self.open_menu = Some((menu, at));
        self.menu_sub = Some(sub);
        self.menu_owner = None;
        cx.notify();
    }

    /// Runs one undoable change to the sheet.
    pub fn change(&mut self, f: impl FnOnce(&mut Sheet)) {
        let before = (self.sheet.clone(), self.sel);
        f(&mut self.sheet);
        if self.sheet == before.0 {
            return;
        }
        self.clamp_selection();
        self.undo.push(before);
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.touched();
    }

    /// Notes that the sheet changed: recomputes, rebuilds the visible band and tells the host.
    pub fn touched(&mut self) {
        self.recalc();
        self.band = grid::band(self);
        self.dirty = true;
    }

    pub fn select(&mut self, active: Pos, far: Pos) {
        self.sel = Selection { active, far };
        self.clamp_selection();
    }

    /// Moves the active cell, or the selection's far corner when extending.
    pub fn go(&mut self, step: (i32, i32), extend: bool) {
        let sel = self.sel;
        let to = grid::step(&self.sheet, if extend { sel.far } else { sel.active }, step);
        self.select(if extend { sel.active } else { to }, to);
        self.tab_from = None;
        grid::reveal(self, to);
    }

    /// Jumps to the end of the run of filled cells, as Command-arrow does.
    fn jump(&mut self, step: (i32, i32), extend: bool) {
        let sel = self.sel;
        let sheet = &self.sheet;
        let filled = |p: Pos| !sheet.input(p).is_empty();
        let mut p = if extend { sel.far } else { sel.active };
        let first = grid::step(sheet, p, step);
        let within = filled(p) && filled(first);
        p = first;
        loop {
            let next = grid::step(sheet, p, step);
            if next == p || (within && !filled(next)) || (!within && filled(p)) {
                break;
            }
            p = next;
        }
        self.select(if extend { sel.active } else { p }, p);
        grid::reveal(self, p);
    }

    /// After Return: down a row, back to where a run of Tabs began.
    pub fn next_row(&mut self, back: bool) {
        let from = self.tab_from.take();
        if let Some(col) = from.filter(|_| !back) {
            let row = self.sel.active.row;
            self.select(Pos::new(col, row), Pos::new(col, row));
        }
        self.go((0, if back { -1 } else { 1 }), false);
    }

    pub fn next_col(&mut self, back: bool) {
        let from = self.tab_from.unwrap_or(self.sel.active.col);
        self.go((if back { -1 } else { 1 }, 0), false);
        self.tab_from = Some(from);
    }

    /// Keys the grid itself takes: movement, and typing to start an edit.
    pub fn grid_key(&mut self, ks: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        // A picture open over the grid closes on Escape, and takes no other keys.
        if self.preview.is_some() {
            self.preview_key(ks, cx);
            return;
        }
        // Keys during an input method composition belong to it, never to the cell.
        if !self.ime_preedit.is_empty() || self.input.read(cx).is_composing() {
            return;
        }
        let (shift, cmd, alt) = (ks.modifiers.shift, ks.modifiers.platform, ks.modifiers.alt);
        let step = match ks.key.as_str() {
            "left" => Some((-1, 0)),
            "right" => Some((1, 0)),
            "up" => Some((0, -1)),
            "down" => Some((0, 1)),
            _ => None,
        };
        if let Some(step) = step {
            if !alt && self.editing.is_none() {
                if cmd {
                    self.jump(step, shift);
                } else {
                    self.go(step, shift);
                }
                cx.notify();
            }
            return;
        }
        if self.editing.is_some() {
            return;
        }
        let page = ((self.viewport.get()[3] - grid::HEAD_H) / grid::ROW_H).max(2.0) as i32 - 1;
        match ks.key.as_str() {
            "tab" => {
                self.next_col(shift);
                cx.notify();
            }
            "enter" | "f2" => {
                // Return on a picture opens it rather than editing its file name.
                if !(self.features.lightbox && self.open_image_preview(cx)) {
                    self.begin_edit(Place::Cell, None, window, cx);
                }
            }
            "pageup" => {
                self.go((0, -page), shift);
                cx.notify();
            }
            "pagedown" => {
                self.go((0, page), shift);
                cx.notify();
            }
            "home" => {
                self.go((-(crate::engine::refs::MAX_COLS as i32), 0), shift);
                cx.notify();
            }
            "escape" => {
                // Cancel what's open first; with nothing left, leave the editing view.
                if self.clip.is_some() || self.popover.is_some() {
                    self.clip = None;
                    self.popover = None;
                    cx.notify();
                } else if self.sel.active != self.sel.far {
                    let active = self.sel.active;
                    self.select(active, active);
                    cx.notify();
                } else {
                    cx.emit(SheetEvent::Close);
                }
            }
            _ if !cmd && !alt => {
                if let Some(ch) = ks.key_char.as_deref()
                    && !ch.chars().any(char::is_control)
                {
                    self.begin_edit(Place::Cell, Some(ch), window, cx);
                }
            }
            _ => {}
        }
    }
}

//! Commands from keys, menus and the plugin's toolbar.

use gpui_kit::component::menu::PopupMenu;
use gpui_kit::*;

use crate::edit::Place;
use crate::engine::{Calc, Cell, Format, HAlign, Pos, Rect, Sheet, Splice, Style, TextMode, Tint, Value, col_name, delimited};
use crate::grid;
use crate::sheet::SheetState;

gpui_kit::actions!(
    leaf_sheet,
    [
        Undo,
        Redo,
        Cut,
        Copy,
        Paste,
        SelectAll,
        ClearContents,
        ClearFormatting,
        Bold,
        Italic,
        AlignLeft,
        AlignCenter,
        AlignRight,
        FormatAuto,
        FormatNumber,
        FormatCurrency,
        FormatPercent,
        FormatDate,
        FormatText,
        MoreDecimals,
        FewerDecimals,
        InsertRowAbove,
        InsertRowBelow,
        InsertColLeft,
        InsertColRight,
        InsertImage,
        ViewImage,
        RemoveImage,
        TruncateText,
        WrapText,
        DeleteRows,
        DeleteCols,
        SortUp,
        SortDown,
        FillDown,
        FillRight,
        ToggleHeader,
        CopyCsv,
        Sum,
        Average,
        Count,
        Min,
        Max,
    ]
);

/// Cells on the clipboard, kept so a paste inside the plugin carries formulas and styles.
#[derive(Clone)]
pub struct Clip {
    /// The text also given to the system clipboard. Another app's copy replaces it there, and
    /// then this no longer applies.
    pub text: String,
    pub rect: Rect,
    pub cells: Vec<Cell>,
    pub cut: bool,
}

/// The key context the sheet's keys are bound in. The plugin's root carries it.
pub const CONTEXT: &str = "LeafSheet";

/// The keys that run the sheet's commands, for the host to register once.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-z", Undo, Some(CONTEXT)),
        KeyBinding::new("cmd-shift-z", Redo, Some(CONTEXT)),
        KeyBinding::new("cmd-y", Redo, Some(CONTEXT)),
        KeyBinding::new("cmd-x", Cut, Some(CONTEXT)),
        KeyBinding::new("cmd-c", Copy, Some(CONTEXT)),
        KeyBinding::new("cmd-v", Paste, Some(CONTEXT)),
        KeyBinding::new("cmd-a", SelectAll, Some(CONTEXT)),
        KeyBinding::new("cmd-b", Bold, Some(CONTEXT)),
        KeyBinding::new("cmd-i", Italic, Some(CONTEXT)),
        KeyBinding::new("cmd-d", FillDown, Some(CONTEXT)),
        KeyBinding::new("cmd-r", FillRight, Some(CONTEXT)),
        KeyBinding::new("backspace", ClearContents, Some(CONTEXT)),
        KeyBinding::new("delete", ClearContents, Some(CONTEXT)),
    ]);
}

/// The menu bar entries for the sheet, for the host to put among its own menus.
pub fn menus() -> Vec<Menu> {
    vec![
        Menu::new("Edit").items(vec![
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::separator(),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Clear Contents", ClearContents),
            MenuItem::action("Clear Formatting", ClearFormatting),
        ]),
        Menu::new("Format").items(vec![
            MenuItem::action("Bold", Bold),
            MenuItem::action("Italic", Italic),
            MenuItem::separator(),
            MenuItem::action("Align Left", AlignLeft),
            MenuItem::action("Align Center", AlignCenter),
            MenuItem::action("Align Right", AlignRight),
            MenuItem::separator(),
            MenuItem::action("Truncate Text", TruncateText),
            MenuItem::action("Wrap Text", WrapText),
            MenuItem::separator(),
            MenuItem::action("Automatic", FormatAuto),
            MenuItem::action("Number", FormatNumber),
            MenuItem::action("Currency", FormatCurrency),
            MenuItem::action("Percent", FormatPercent),
            MenuItem::action("Date", FormatDate),
            MenuItem::action("Plain Text", FormatText),
            MenuItem::separator(),
            MenuItem::action("More Decimals", MoreDecimals),
            MenuItem::action("Fewer Decimals", FewerDecimals),
        ]),
        Menu::new("Table").items(vec![
            MenuItem::action("Insert Row Above", InsertRowAbove),
            MenuItem::action("Insert Row Below", InsertRowBelow),
            MenuItem::action("Insert Column Before", InsertColLeft),
            MenuItem::action("Insert Column After", InsertColRight),
            MenuItem::separator(),
            MenuItem::action("Insert Image…", InsertImage),
            MenuItem::separator(),
            MenuItem::action("Delete Rows", DeleteRows),
            MenuItem::action("Delete Columns", DeleteCols),
            MenuItem::separator(),
            MenuItem::action("Sort Ascending", SortUp),
            MenuItem::action("Sort Descending", SortDown),
            MenuItem::action("Fill Down", FillDown),
            MenuItem::action("Fill Right", FillRight),
            MenuItem::separator(),
            MenuItem::action("Keep First Row in View", ToggleHeader),
            MenuItem::action("Copy Table as CSV", CopyCsv),
        ]),
    ]
}

impl SheetState {
    /// The active cell's style, which the toolbar shows.
    pub fn style(&self) -> Style {
        self.sheet.style(self.sel.active)
    }

    /// The active cell's format, including one a formula took from its inputs.
    pub fn shown_format(&self) -> Format {
        self.calc
            .values()
            .get(&self.sel.active)
            .map_or(self.style().format, |c| c.format)
    }

    pub fn restyle(&mut self, f: impl Fn(&mut Style)) {
        let r = self.sel.rect();
        self.change(|s| s.restyle(r, f));
    }

    fn align(&mut self, a: HAlign) {
        let next = (self.style().align != Some(a)).then_some(a);
        self.restyle(move |st| st.align = next);
    }

    fn format(&mut self, format: Format) {
        self.restyle(move |st| {
            st.format = format;
            st.decimals = None;
        });
    }

    pub fn tint(&mut self, fill: bool, tint: Option<Tint>, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(window, cx);
        self.restyle(move |st| {
            if fill {
                st.fill = tint
            } else {
                st.color = tint
            }
        });
        self.popover = None;
        cx.notify();
    }

    fn decimals(&mut self, by: i8) {
        // Step from what the active cell shows now.
        let shown = self.calc.display(&self.sheet, self.sel.active);
        let places = shown
            .split_once('.')
            .map_or(0, |(_, f)| f.bytes().take_while(u8::is_ascii_digit).count());
        let next = (places as i8 + by).clamp(0, 10) as u8;
        self.restyle(move |st| st.decimals = Some(next));
    }

    /// Sorts the selected rows by one of their columns, or the rows around a single cell.
    fn sort(&mut self, col: u32, descending: bool) {
        let sel = self.sel;
        let r = self.sheet.trim(sel.rect());
        let region = if r.rows() > 1 && r.cols() > 1 {
            self.sheet.sort_within(r)
        } else {
            self.sheet.sort_region(Pos::new(col, sel.active.row))
        };
        if let Some(region) = region {
            let values = self.calc.values().clone();
            self.change(|s| s.sort(region, col, descending, &values));
        }
    }

    /// Copies the selection's first row or column over the rest of it, or into a single cell from
    /// its neighbour.
    fn fill_edge(&mut self, down: bool) {
        let r = self.sel.rect();
        let (src, dst) = if down {
            let top = if r.rows() == 1 {
                r.min.row.saturating_sub(1)
            } else {
                r.min.row
            };
            let row = |a, b| Rect::new(Pos::new(r.min.col, a), Pos::new(r.max.col, b));
            (row(top, top), row(top, r.max.row))
        } else {
            let left = if r.cols() == 1 {
                r.min.col.saturating_sub(1)
            } else {
                r.min.col
            };
            let col = |a, b| Rect::new(Pos::new(a, r.min.row), Pos::new(b, r.max.row));
            (col(left, left), col(left, r.max.col))
        };
        self.change(|s| s.fill(src, dst));
    }

    /// Totals the selection beneath it, or starts a total of the numbers above the active cell.
    fn total(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = id.to_uppercase();
        let r = self.sheet.trim(self.sel.rect());
        let numbers = self.calc.summary(r).numbers;
        if !r.is_single() && numbers > 0 {
            let row = r.max.row + 1;
            let cols: Vec<u32> = (r.min.col..=r.max.col)
                .filter(|c| {
                    self.calc
                        .summary(Rect::new(Pos::new(*c, r.min.row), Pos::new(*c, r.max.row)))
                        .numbers
                        > 0
                })
                .collect();
            self.change(|s| {
                for col in &cols {
                    let above = Rect::new(Pos::new(*col, r.min.row), Pos::new(*col, r.max.row));
                    s.enter(Pos::new(*col, row), &format!("={name}({above})"));
                }
            });
            let to = Pos::new(cols[0], row);
            self.select(to, to);
            grid::reveal(self, to);
            cx.notify();
            return;
        }
        let at = self.sel.active;
        let number = |row: u32| matches!(self.calc.value(Pos::new(at.col, row)), Value::Num(_));
        let mut top = at.row;
        while top > 0 && number(top - 1) {
            top -= 1;
        }
        if top < at.row {
            let above = Rect::new(Pos::new(at.col, top), Pos::new(at.col, at.row - 1));
            self.begin_edit(Place::Cell, Some(&format!("={name}({above})")), window, cx);
        } else {
            self.begin_edit(Place::Cell, Some(&format!("={name}(")), window, cx);
        }
    }

    fn copy(&mut self, cut: bool, cx: &mut Context<Self>) {
        let rect = self.sheet.trim(self.sel.rect());
        let rows = (rect.min.row..=rect.max.row).map(|r| {
            (rect.min.col..=rect.max.col)
                .map(|c| self.calc.display(&self.sheet, Pos::new(c, r)))
                .collect()
        });
        let text = delimited::write(rows, '\t');
        let cells = rect
            .iter()
            .map(|p| self.sheet.cell(p).cloned().unwrap_or_default())
            .collect();
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        self.clip = Some(Clip {
            text,
            rect,
            cells,
            cut,
        });
        cx.notify();
    }

    pub fn paste(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(window, cx);
        let at = self.sel.rect();
        // Line endings may come back changed from the system clipboard.
        let same = |a: &str, b: &str| {
            a.replace("\r\n", "\n").trim_end_matches('\n') == b.trim_end_matches('\n')
        };
        let clip = self.clip.take().filter(|c| same(text, &c.text));
        // A copy pastes again and again; a cut moves its cells once.
        self.clip = clip.clone().filter(|c| !c.cut);
        let landed = if let Some(c) = clip {
            let (w, h) = (c.rect.cols(), c.rect.rows());
            // A copy repeats to fill a selection that is a multiple of its size.
            let dst = self.sheet.trim(at);
            let tiles = !c.cut && dst.cols().is_multiple_of(w) && dst.rows().is_multiple_of(h);
            let max = if tiles {
                dst.max
            } else {
                Pos::new(at.min.col + w - 1, at.min.row + h - 1)
            };
            let dst = Rect::new(at.min, max);
            let (cells, cut, src) = (c.cells, c.cut, c.rect);
            self.change(|s| {
                if cut {
                    for p in src.iter() {
                        s.put(p, Cell::default());
                    }
                }
                for p in dst.iter() {
                    let (dc, dr) = ((p.col - dst.min.col) % w, (p.row - dst.min.row) % h);
                    let mut cell = cells[(dr * w + dc) as usize].clone();
                    if cell.is_formula() && !cut {
                        let (dcol, drow) = (
                            i64::from(p.col) - i64::from(src.min.col + dc),
                            i64::from(p.row) - i64::from(src.min.row + dr),
                        );
                        cell.input =
                            crate::engine::parse::shift_input(&cell.input, dcol, drow).into();
                    }
                    s.put(p, cell);
                }
            });
            dst
        } else {
            let rows = delimited::read(text, '\t');
            let w = rows.iter().map(Vec::len).max().unwrap_or(1) as u32;
            // One copied value fills the whole selection.
            let single = rows.len() == 1 && w == 1;
            let dst = if single {
                self.sheet.trim(at)
            } else {
                Rect::new(
                    at.min,
                    Pos::new(at.min.col + w - 1, at.min.row + rows.len() as u32 - 1),
                )
            };
            self.change(|s| {
                if single {
                    dst.iter().for_each(|p| s.enter(p, &rows[0][0]));
                    return;
                }
                for (r, row) in rows.iter().enumerate() {
                    for (c, input) in row.iter().enumerate() {
                        s.enter(
                            Pos::new(dst.min.col + c as u32, dst.min.row + r as u32),
                            input,
                        );
                    }
                }
            });
            dst
        };
        self.select(landed.min, landed.max);
        cx.notify();
    }

    fn paste_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        // A picture on the clipboard, or files copied from Finder, lands in the cell.
        if self.features.images {
            for entry in &item.entries {
                match entry {
                    ClipboardEntry::Image(image) => {
                        let name = format!("Pasted Image.{}", image.format.extension());
                        let _ = self.place_image(&image.bytes, &name, window, cx);
                        return;
                    }
                    ClipboardEntry::ExternalPaths(paths) => {
                        for path in paths.paths() {
                            let Ok(meta) = std::fs::metadata(path) else {
                                continue;
                            };
                            if !meta.is_file() || meta.len() > crate::media::MAX_IMAGE_BYTES as u64 {
                                continue;
                            }
                            let Ok(bytes) = std::fs::read(path) else {
                                continue;
                            };
                            if crate::media::sniff(&bytes).is_none() {
                                continue;
                            }
                            let name = path.file_name().map_or_else(
                                || "Image".to_string(),
                                |n| n.to_string_lossy().into_owned(),
                            );
                            let _ = self.place_image(&bytes, &name, window, cx);
                            return;
                        }
                    }
                    ClipboardEntry::String(_) => {}
                }
            }
        }
        if let Some(text) = item.text() {
            self.paste(&text, window, cx);
        }
    }

    /// Asks for a picture file and puts it in the active cell.
    fn insert_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Insert Image".into()),
            // The workspace's patched gpui lets the prompt filter to picture files.
            extensions: Some(vec![
                "png".into(), "jpg".into(), "jpeg".into(), "gif".into(), "webp".into(),
                "bmp".into(), "tif".into(), "tiff".into(), "ico".into(),
            ]),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let Ok(meta) = std::fs::metadata(&path) else {
                return;
            };
            if !meta.is_file() || meta.len() > crate::media::MAX_IMAGE_BYTES as u64 {
                return;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                return;
            };
            let name = path.file_name().map_or_else(
                || "Image".to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let _ = this.update_in(cx, |this, window, cx| {
                if this.features.images {
                    let _ = this.place_image(&bytes, &name, window, cx);
                }
            });
        })
        .detach();
    }

    /// The sheet as shown, for other spreadsheets.
    pub fn csv(&self) -> String {
        let (cols, rows) = self.sheet.used();
        let row = |r| {
            (0..cols)
                .map(|c| self.calc.display(&self.sheet, Pos::new(c, r)))
                .collect()
        };
        delimited::write((0..rows).map(row), ',')
    }

    pub fn undo(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some((sheet, sel)) = from.pop() else {
            return;
        };
        to.push((
            std::mem::replace(&mut self.sheet, sheet),
            std::mem::replace(&mut self.sel, sel),
        ));
        self.clamp_selection();
        self.touched();
        grid::reveal(self, self.sel.active);
        let _ = window;
        cx.notify();
    }

    /// Runs a named command. Menus, keys and the toolbar all come here.
    pub fn command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // These leave a cell being edited as it is.
        match id {
            "sum" | "average" | "count" | "min" | "max" if self.editing.is_none() => {
                self.total(id, window, cx);
                return true;
            }
            _ => self.commit(window, cx),
        }
        let r = self.sel.rect();
        let rows = |at, count| Splice {
            cols: false,
            at,
            count,
        };
        let cols = |at, count| Splice {
            cols: true,
            at,
            count,
        };
        let (w, h) = (i64::from(r.cols()), i64::from(r.rows()));
        match id {
            "undo" | "redo" => self.undo(id == "redo", window, cx),
            "copy" | "cut" => self.copy(id == "cut", cx),
            "paste" => self.paste_command(window, cx),
            "clear" => self.change(|s| s.clear(r)),
            "clear-style" => self.change(|s| s.restyle(r, |st| *st = Style::default())),
            "select-all" => {
                let last = Pos::new(self.sheet.cols() - 1, self.sheet.rows() - 1);
                self.select(Pos::new(0, 0), last);
            }
            "bold" => {
                let on = !self.style().bold;
                self.restyle(move |st| st.bold = on);
            }
            "italic" => {
                let on = !self.style().italic;
                self.restyle(move |st| st.italic = on);
            }
            "left" => self.align(HAlign::Left),
            "center" => self.align(HAlign::Center),
            "right" => self.align(HAlign::Right),
            // The two buttons are toggles: on again puts the cell back to overflowing.
            "clip-text" => {
                let next = if self.style().mode == TextMode::Clip {
                    TextMode::Overflow
                } else {
                    TextMode::Clip
                };
                self.restyle(move |st| st.mode = next);
            }
            "wrap-text" => {
                let next = if self.style().mode == TextMode::Wrap {
                    TextMode::Overflow
                } else {
                    TextMode::Wrap
                };
                self.restyle(move |st| st.mode = next);
            }
            "auto" => self.format(Format::Auto),
            "number" => self.format(Format::Number),
            "currency" => self.format(Format::Currency),
            "percent" => self.format(Format::Percent),
            "date" => self.format(Format::Date),
            "text" => self.format(Format::Text),
            "more-decimals" => self.decimals(1),
            "fewer-decimals" => self.decimals(-1),
            "row-above" => self.change(|s| s.splice(rows(r.min.row, h))),
            "row-below" => self.change(|s| s.splice(rows(r.max.row + 1, h))),
            "col-left" => self.change(|s| s.splice(cols(r.min.col, w))),
            "col-right" => self.change(|s| s.splice(cols(r.max.col + 1, w))),
            "delete-rows" => {
                self.change(|s| s.splice(rows(r.min.row, -h)));
                let active = self.sel.active;
                self.select(
                    Pos::new(active.col, r.min.row),
                    Pos::new(active.col, r.min.row),
                );
            }
            "delete-cols" => {
                self.change(|s| s.splice(cols(r.min.col, -w)));
                let active = self.sel.active;
                self.select(
                    Pos::new(r.min.col, active.row),
                    Pos::new(r.min.col, active.row),
                );
            }
            "sort-up" | "sort-down" => self.sort(self.sel.active.col, id == "sort-down"),
            "header" => self.change(|s| s.header = !s.header),
            "fill-down" => self.fill_edge(true),
            "fill-right" => self.fill_edge(false),
            "copy-csv" => {
                let csv = self.csv();
                cx.write_to_clipboard(ClipboardItem::new_string(csv));
            }
            "insert-image" => {
                if self.features.images {
                    self.insert_image(window, cx);
                }
            }
            "view-image" => {
                self.open_image_preview(cx);
            }
            "remove-image" => {
                if self.features.images {
                    self.commit(window, cx);
                    let p = self.sel.active;
                    if self.sheet.image(p).is_some() {
                        self.change(|s| s.clear(Rect::cell(p)));
                    }
                }
            }
            _ => match id.split_once(':').map(|(way, col)| (way, col.parse())) {
                Some((way @ ("sort-up" | "sort-down"), Ok(col))) => {
                    self.sort(col, way == "sort-down");
                }
                _ => return false,
            },
        }
        cx.notify();
        true
    }
}

/// Sorts by a column other than the active one, from a menu.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = leaf_sheet, no_json)]
pub struct SortColumn {
    pub col: u32,
    pub descending: bool,
}

/// One way of sorting in a menu: a plain item when the selection is one column, or a submenu of
/// columns under a heading.
pub struct SortWay {
    pub label: &'static str,
    pub descending: bool,
    /// For a submenu: each column's name and index.
    pub columns: Option<Vec<(String, u32)>>,
}

/// The sort entries a menu offers for the selection `r`.
pub fn sort_ways(sheet: &Sheet, r: Rect, calc: &Calc) -> Vec<SortWay> {
    let r = sheet.trim(r);
    let ways = [("Sort Ascending", false), ("Sort Descending", true)];
    if r.cols() == 1 {
        return ways
            .into_iter()
            .map(|(label, descending)| SortWay {
                label,
                descending,
                columns: None,
            })
            .collect();
    }
    let columns: Vec<(String, u32)> = (r.min.col..=r.max.col)
        .map(|c| {
            let heading = Pos::new(c, 0);
            let mut name = format!("Column {}", col_name(c));
            if sheet.header && !sheet.input(heading).is_empty() {
                name = format!("{name} ({})", calc.display(sheet, heading));
            }
            (name, c)
        })
        .collect();
    ways.into_iter()
        .map(|(label, descending)| SortWay {
            label,
            descending,
            columns: Some(columns.clone()),
        })
        .collect()
}

fn add_sorts(
    menu: PopupMenu,
    ways: Vec<SortWay>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let mut menu = menu;
    for way in ways {
        match way.columns {
            None => {
                let action: Box<dyn Action> = if way.descending {
                    Box::new(SortDown)
                } else {
                    Box::new(SortUp)
                };
                menu = menu.menu(way.label, action);
            }
            Some(columns) => {
                let label = format!("{} By", way.label);
                let descending = way.descending;
                menu = menu.submenu(label, window, cx, move |m, _, _| {
                    columns.iter().fold(m, |m, (name, col)| {
                        m.menu(
                            name.clone(),
                            Box::new(SortColumn {
                                col: *col,
                                descending,
                            }),
                        )
                    })
                });
            }
        }
    }
    menu
}

/// The number format menu, with the one the active cell shows checked.
pub fn format_menu(
    shown: Format,
) -> impl FnOnce(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu {
    move |menu, _, _| {
        let item = |m: PopupMenu, label: &str, f: Format, act: Box<dyn Action>| {
            m.menu_with_check(label, shown == f, act)
        };
        item(
            item(
                item(
                    item(
                        item(
                            item(menu, "Automatic", Format::Auto, Box::new(FormatAuto)),
                            "Number",
                            Format::Number,
                            Box::new(FormatNumber),
                        ),
                        "Currency",
                        Format::Currency,
                        Box::new(FormatCurrency),
                    ),
                    "Percent",
                    Format::Percent,
                    Box::new(FormatPercent),
                ),
                "Date",
                Format::Date,
                Box::new(FormatDate),
            ),
            "Plain Text",
            Format::Text,
            Box::new(FormatText),
        )
        .separator()
        .menu("More Decimals", Box::new(MoreDecimals))
        .menu("Fewer Decimals", Box::new(FewerDecimals))
    }
}

pub fn total_menu() -> impl FnOnce(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu {
    |menu, _, _| {
        menu.menu("Sum", Box::new(Sum))
            .menu("Average", Box::new(Average))
            .menu("Count", Box::new(Count))
            .menu("Minimum", Box::new(Min))
            .menu("Maximum", Box::new(Max))
    }
}

pub fn more_menu(
    header: bool,
    ways: Vec<SortWay>,
) -> impl FnOnce(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu {
    move |menu, window, cx| {
        let menu = menu
            .menu_with_check("Keep First Row in View", header, Box::new(ToggleHeader))
            .separator();
        let menu = add_sorts(menu, ways, window, cx).separator();
        menu.menu("Copy Table as CSV", Box::new(CopyCsv))
    }
}

/// The menu a right press in the grid opens for the selection.
pub fn cell_menu(
    rows: usize,
    cols: usize,
    ways: Vec<SortWay>,
    image: bool,
) -> impl FnOnce(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu {
    let rows_label = if rows == 1 {
        "Delete Row".to_string()
    } else {
        format!("Delete {rows} Rows")
    };
    let cols_label = if cols == 1 {
        "Delete Column".to_string()
    } else {
        format!("Delete {cols} Columns")
    };
    move |menu, window, cx| {
        let menu = menu
            .menu("Cut", Box::new(Cut))
            .menu("Copy", Box::new(Copy))
            .menu("Paste", Box::new(Paste))
            .separator()
            .menu("Insert Row Above", Box::new(InsertRowAbove))
            .menu("Insert Row Below", Box::new(InsertRowBelow))
            .menu("Insert Column Before", Box::new(InsertColLeft))
            .menu("Insert Column After", Box::new(InsertColRight))
            .separator();
        let menu = add_sorts(menu, ways, window, cx).separator();
        let menu = menu
            .menu("Insert Image…", Box::new(InsertImage))
            .separator();
        let menu = if image {
            menu.menu("View Image", Box::new(ViewImage))
                .menu("Remove Image", Box::new(RemoveImage))
                .separator()
        } else {
            menu
        };
        menu.menu("Clear Contents", Box::new(ClearContents))
            .menu("Clear Formatting", Box::new(ClearFormatting))
            .menu(rows_label.clone(), Box::new(DeleteRows))
            .menu(cols_label.clone(), Box::new(DeleteCols))
    }
}

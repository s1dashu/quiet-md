# leaf-sheet

An embeddable spreadsheet plugin for [gpui-kit](https://gpui-kit.com) apps: the formula engine,
grid, in-cell editing (with input methods), formula bar, formatting toolbar, clipboard, undo,
picture cells, overlay scrollbars and the picture viewer from Tables — as a gpui-kit style
component pair: a `SheetState` entity and a `Sheet` element with builder options.

```toml
[dependencies]
gpui-kit = "1"
leaf-sheet = { path = "../leaf/crates/leaf-sheet" }
```

## Usage

```rust
use gpui_kit::*;
use leaf_sheet::{Sheet, SheetEvent, SheetState};

struct Note {
    sheet: Entity<SheetState>,
    _sub: Subscription,
}

impl Note {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sheet = cx.new(|cx| SheetState::new(window, cx));
        let focus = sheet.read(cx).focus().clone();
        window.focus(&focus, cx);
        let _sub = cx.subscribe(&sheet, |_this, sheet, ev: &SheetEvent, cx| {
            if *ev == SheetEvent::Changed {
                let _sheet = sheet.read(cx).sheet(); // save it, sync it, ...
            }
        });
        Self { sheet, _sub }
    }
}

impl Render for Note {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            Sheet::new(&self.sheet)
                .toolbar(true)
                .formula_bar(true)
                .scrollbars(true)
                .context_menu(true)
                .images(true)
                .lightbox(true),
        )
    }
}
```

Register the plugin's keys and menus once at launch:

```rust
gpui_kit::init(cx);
leaf_sheet::bind_keys(cx);
cx.set_menus(leaf_sheet::menus());
```

A complete runnable host is in `examples/host.rs`:

```sh
cargo run -p leaf-sheet --example host
```

## `SheetState`

| Item | What it does |
| --- | --- |
| `SheetState::new(window, cx)` | An empty sheet. |
| `SheetState::with_sheet(sheet, window, cx)` | A sheet taking over the given `SheetData`. |
| `.media_dir(Some(dir))` | Where pictures are kept (`<dir>/images`); in memory without one. |
| `set_sheet(sheet, window, cx)` | Load another document (clears undo, resets selection, loads pictures). |
| `sheet(&self) -> &SheetData` | The sheet as it stands. |
| `selection(&self) -> Selection` | The selected cells. |
| `focus(&self) -> &FocusHandle` | Focus the grid so it takes the keyboard. |
| `place_image(bytes, name, window, cx)` | Keep a picture and put it in the active cell. |
| `open_image_preview(cx)` | Open the active cell's picture in the viewer. |
| `flush(window, cx)` | Take the text being edited as the cell's value. |
| `command(id, window, cx)` | Run a sheet command (`"bold"`, `"undo"`, `"clear"`, `"insert-image"`, `"view-image"`, `"sort-down:2"`, …). |
| `SheetEvent::Changed` | Emitted after an edit, undo, paste, formatting change, row/column splice or picture change. |

## `Sheet` element

Every part is on by default; the builder methods turn parts off.

| Method | What it shows |
| --- | --- |
| `.toolbar(bool)` | The formatting toolbar: number format, bold, italic, text/fill colours, alignment, totals, more (header row, sort, copy as CSV). |
| `.formula_bar(bool)` | The formula bar between the toolbar and the grid. |
| `.scrollbars(bool)` | The overlay scrollbars on the grid's right and bottom edges. |
| `.context_menu(bool)` | The menu a right press opens over the grid. |
| `.images(bool)` | Picture cells: drawing them, pasting or inserting pictures, the image items in the context menu. |
| `.lightbox(bool)` | The full-window picture viewer (double click, Return, View Image). |

## Feature summary

- **Engine** (`leaf_sheet::engine`): formulas and functions, number formats, references, sorting,
  filling, CSV, picture cells.
- **Grid**: selection and ranges, column and row sizing (rows with wrapped text grow), frozen
  header row, sparklines, picture cells, fill handle, right-click menu, overlay scrollbars.
- **Editing**: typing into a cell or the formula bar, input methods (IME), pointing at cells to
  write ranges into a formula, function-name completion, F4 absolute/relative cycling.
- **Clipboard & undo**: copy/cut/paste (cells, pictures, image files from Finder, plain text),
  undo/redo.
- **Pictures**: inserted from the toolbar menu, the context menu, or pasted; kept in an
  `images/` folder by content hash; opened in the viewer with zoom, pan, rotate, fit/actual size
  and keyboard shortcuts (Escape, ↑/↓, ⌘+/⌘-/⌘0, Space, R).

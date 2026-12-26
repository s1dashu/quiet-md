//! The spreadsheet plugin's view: its toolbar, formula bar, colour palettes and popup menus.

use gpui_kit::base::input::{Input as BaseInput, InputEditorStyle};
use gpui_kit::component::button::{Button as KitButton, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::actions::*;
use crate::edit::Place;
use crate::engine::{Format, HAlign, Pos, TextMode, Tint, Value, col_name};
use crate::grid::{self, GUTTER, HEAD_H};
use crate::sheet::{Features, Popover, SheetEvent, SheetState};
use crate::theme::{Color, FontExt, Icon, Theme, font, icons, theme};

pub const BAR_H: f32 = 52.0;

/// Gives gpui-base's unstyled input the window's colours: text, placeholder, selection and the
/// caret in the accent colour. Call before drawing it.
pub fn style_inputs(this: &SheetState, t: &Theme, cx: &mut App) {
    let style = InputEditorStyle {
        foreground: t.text,
        muted_foreground: t.muted,
        background: t.bg,
        border: t.edge,
        selection: t.accent.opacity(0.25),
        caret: t.accent,
        ..Default::default()
    };
    this.input.update(cx, |state, _| state.set_editor_style(style));
}

macro_rules! on_actions {
    ($root:expr, $cx:expr, [$($act:ty => $id:literal),* $(,)?]) => {{
        let mut root = $root;
        $(root = root.on_action($cx.listener(|this, _: &$act, window, cx| {
            this.command($id, window, cx);
        }));)*
        root
    }};
}

/// The sheet component, gpui-kit style: build a [`SheetState`] entity, then render it as an
/// element with builder options.
///
/// ```ignore
/// let state = cx.new(|cx| SheetState::new(window, cx));
/// // ...
/// div().size_full().child(
///     Sheet::new(&state)
///         .toolbar(true)
///         .formula_bar(true),
/// )
/// ```
///
/// Every part is on by default; the builder methods turn parts off.
#[derive(IntoElement)]
pub struct Sheet {
    state: Entity<SheetState>,
    features: Features,
    header: Option<AnyElement>,
}

impl Sheet {
    /// A sheet element showing `state`.
    pub fn new(state: &Entity<SheetState>) -> Self {
        Self {
            state: state.clone(),
            features: Features::default(),
            header: None,
        }
    }

    /// Puts the host's own content (a document name, a sidebar toggle, …) at the left of the
    /// sheet's toolbar, in the same row, instead of above it.
    pub fn header(mut self, header: impl IntoElement) -> Self {
        self.header = Some(header.into_any_element());
        self
    }

    /// Shows or hides the formatting toolbar (on by default).
    pub fn toolbar(mut self, on: bool) -> Self {
        self.features.toolbar = on;
        self
    }

    /// Shows or hides the formula bar (on by default).
    pub fn formula_bar(mut self, on: bool) -> Self {
        self.features.formula_bar = on;
        self
    }

    /// Shows or hides the overlay scrollbars (on by default).
    pub fn scrollbars(mut self, on: bool) -> Self {
        self.features.scrollbars = on;
        self
    }

    /// Shows or hides the right-click grid menu (shown by default).
    pub fn context_menu(mut self, on: bool) -> Self {
        self.features.context_menu = on;
        self
    }

    /// Turns picture cells on or off: showing pictures in cells, pasting or inserting them, and
    /// the image items in the context menu (on by default).
    pub fn images(mut self, on: bool) -> Self {
        self.features.images = on;
        self
    }

    /// Turns the picture viewer on or off (on by default).
    pub fn lightbox(mut self, on: bool) -> Self {
        self.features.lightbox = on;
        self
    }
}

impl RenderOnce for Sheet {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let features = self.features;
        let header = self.header;
        self.state.update(cx, |this, cx| {
            this.features = features;
            if this.dirty {
                this.dirty = false;
                cx.emit(SheetEvent::Changed);
            }
            this.sync_scrollbar();
            this.tick_preview(window, cx);
            view(&*this, window, cx, header).into_any_element()
        })
    }
}

pub fn view(
    this: &SheetState,
    window: &mut Window,
    cx: &mut Context<SheetState>,
    header: Option<AnyElement>,
) -> impl IntoElement {
    let dark = matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let t = theme(dark);
    style_inputs(this, &t, cx);
    let entity = cx.entity();
    let header_row: Option<AnyElement> = if this.features.toolbar {
        Some(toolbar(this, &t, header, cx).into_any_element())
    } else {
        header.map(|h| {
            div()
                .w_full()
                .h(px(BAR_H))
                .flex()
                .items_center()
                .child(h)
                .into_any_element()
        })
    };
    let root = div()
        .id("leaf-sheet")
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .bg(t.bg)
        .key_context(CONTEXT)
        .track_focus(&this.focus)
        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
            if this.preview.is_some() {
                this.preview_key(&ev.keystroke, cx);
                return;
            }
            if this.focus.is_focused(window) {
                this.grid_key(&ev.keystroke, window, cx);
            }
        }))
        .when_some(header_row, |el, row| el.child(row))
        .when(this.features.formula_bar, |el| el.child(formula_bar(this, &t, cx)))
        .child(grid::view(this, &t, cx, entity))
        .on_action(cx.listener(|this, ev: &SortColumn, window, cx| {
            let id = format!(
                "sort-{}:{}",
                if ev.descending { "down" } else { "up" },
                ev.col
            );
            this.command(&id, window, cx);
        }))
        .when_some(this.open_menu.clone(), |el, (menu, position)| {
            el.child(
                deferred(
                    anchored()
                        .position(position)
                        .snap_to_window_with_margin(px(8.0))
                        .child(menu),
                )
                .with_priority(gpui_kit::base::POPUP_PRIORITY),
            )
        });
    let root = root.when_some(this.popover, |el, (p, at)| {
        // The scrim and the palette float over the whole window, anchored to the window itself,
        // so they sit at the pressed button's window position and dim the whole app even when
        // the sheet is embedded as a plugin beside a host's sidebar and bars.
        let vp = window.viewport_size();
        let scrim = div()
            .id("popover-scrim")
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .w_full()
            .h_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseDownEvent, _window, cx| {
                    this.popover = None;
                    cx.notify();
                }),
            );
        el.child(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(point(px(0.0), px(0.0)))
                    .child(
                        div()
                            .relative()
                            .occlude()
                            .w(vp.width)
                            .h(vp.height)
                            .child(scrim)
                            .child(palette(this, &t, p, at, cx)),
                    ),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY),
        )
    });
    let lightbox = crate::lightbox::view(this, &t, window, cx);
    let root = root.when_some(lightbox, |el, layer| el.child(layer));
    on_actions!(
        root,
        cx,
        [
            Undo => "undo",
            Redo => "redo",
            Cut => "cut",
            Copy => "copy",
            Paste => "paste",
            SelectAll => "select-all",
            ClearContents => "clear",
            ClearFormatting => "clear-style",
            Bold => "bold",
            Italic => "italic",
            AlignLeft => "left",
            AlignCenter => "center",
            AlignRight => "right",
            FormatAuto => "auto",
            FormatNumber => "number",
            FormatCurrency => "currency",
            FormatPercent => "percent",
            FormatDate => "date",
            FormatText => "text",
            MoreDecimals => "more-decimals",
            FewerDecimals => "fewer-decimals",
            InsertRowAbove => "row-above",
            InsertRowBelow => "row-below",
            InsertColLeft => "col-left",
            InsertColRight => "col-right",
            InsertImage => "insert-image",
            TruncateText => "clip-text",
            WrapText => "wrap-text",
            ViewImage => "view-image",
            RemoveImage => "remove-image",
            DeleteRows => "delete-rows",
            DeleteCols => "delete-cols",
            SortUp => "sort-up",
            SortDown => "sort-down",
            FillDown => "fill-down",
            FillRight => "fill-right",
            ToggleHeader => "header",
            CopyCsv => "copy-csv",
            Sum => "sum",
            Average => "average",
            Count => "count",
            Min => "min",
            Max => "max",
        ]
    )
}

fn icon(glyph: &'static Icon, size: f32, color: Color) -> impl IntoElement {
    svg()
        .data(glyph.svg.as_bytes())
        .flex_none()
        .w(px(size))
        .h(px(size))
        .text_color(color)
}

/// The halo a focused text field wears: a band of the accent colour just outside its rounded
/// edge, like the system's focus ring.
fn focus_ring(t: &Theme) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: t.accent.opacity(0.9),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(2.0),
            spread_radius: px(1.5),
            inset: false,
        },
        BoxShadow {
            color: t.accent.opacity(0.35),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(5.0),
            spread_radius: px(1.5),
            inset: false,
        },
    ]
}

#[cfg(any(test, feature = "driver", feature = "test-support"))]
type Button = gpui_kit::base::test_support::Observed<Stateful<Div>>;
#[cfg(not(any(test, feature = "driver", feature = "test-support")))]
type Button = Stateful<Div>;

/// Registers a stateful element so UI tests and the driver can find it by id; a no-op
/// outside tests and driver builds.
#[cfg(any(test, feature = "driver", feature = "test-support"))]
pub(crate) fn observed(e: Stateful<Div>) -> Button {
    use gpui_kit::base::TestSupportExt as _;
    e.test_support()
}

#[cfg(not(any(test, feature = "driver", feature = "test-support")))]
pub(crate) fn observed(e: Stateful<Div>) -> Button {
    e
}

/// What hovering a button says it does.
fn tip(key: &str) -> &'static str {
    match key {
        "format" => "Number Format",
        "bold" => "Bold",
        "italic" => "Italic",
        "text-color" => "Text Color",
        "fill-color" => "Fill Color",
        "left" => "Align Left",
        "center" => "Align Center",
        "right" => "Align Right",
        "clip-text" => "Truncate Text",
        "wrap-text" => "Wrap Text",
        "total" => "Insert Total",
        "more" => "More",
        _ => "",
    }
}

/// A ghost button in the window's own palette: muted ink, the window's hover and press washes.
fn kit_button(key: &'static str, t: &Theme, cx: &App) -> KitButton {
    let custom = ButtonCustomVariant::new(cx)
        .foreground(t.muted)
        .hover(t.hover)
        .active(t.press);
    KitButton::new(key)
        .custom(custom)
        .small()
        .compact()
        .h(px(28.0))
        .min_w(px(28.0))
        .rounded(px(7.0))
        .tooltip(tip(key))
}

fn button(key: &'static str, t: &Theme, cx: &App) -> KitButton {
    kit_button(key, t, cx)
}

fn icon_button(
    t: &Theme,
    key: &'static str,
    glyph: &'static Icon,
    on: bool,
    cx: &App,
) -> KitButton {
    let ink = if on { t.accent } else { t.muted };
    // A kit button pads its content 6pt a side, which would squeeze the 18pt glyph to 16; the
    // icon is the whole button, so it owns all 28.
    let b = kit_button(key, t, cx)
        .w(px(28.0))
        .px(px(0.0))
        .child(icon(glyph, 18.0, ink));
    if on {
        b.selected(true).toggled(true).bg(t.accent.opacity(0.13))
    } else {
        b
    }
}

// The toolbar

fn toolbar(
    this: &SheetState,
    t: &Theme,
    header: Option<AnyElement>,
    cx: &mut Context<SheetState>,
) -> Div {
    let style = this.sheet().style(this.sel.active);
    let format_name = match style_format(this) {
        Format::Auto => "Automatic",
        Format::Number => "Number",
        Format::Currency => "Currency",
        Format::Percent => "Percent",
        Format::Date => "Date",
        Format::Text => "Plain Text",
    };
    let swatch = |glyph: &'static Icon, size: f32, tint: Color| {
        div()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .h(px(13.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(glyph, size, t.muted)),
            )
            .child(
                div()
                    .mt(px(1.0))
                    .w(px(13.0))
                    .h(px(3.0))
                    .rounded(px(1.5))
                    .bg(tint),
            )
    };
    // The swatch under each glyph holds the active cell's own colour, as the selection changes.
    let text_tint = style.color.map_or(t.text, |c| t.ink(c));
    let fill_tint = style
        .fill
        .map_or(t.press, |c| crate::theme::mix(t.fill(c), t.ink(c), 0.35));

    let right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .pl(px(12.0))
        .pr(px(12.0))
        .child(
            button("format", t, cx)
                .pl(px(10.0))
                .pr(px(5.0))
                .gap(px(2.0))
                .child(
                    div()
                        .font_spec(font(13.0, 500.0))
                        .text_color(t.muted)
                        .child(format_name),
                )
                .child(icon(&icons::CHEVRON, 14.0, t.muted))
                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                    let shown = this.shown_format();
                    this.popup(window, cx, ev.position(), format_menu(shown));
                    this.menu_owner = Some("format");
                    cx.notify();
                })),
        )
        .child(div().w(px(10.0)))
        .child(
            icon_button(t, "bold", &icons::BOLD, style.bold, cx).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| {
                    this.command("bold", window, cx);
                },
            )),
        )
        .child(
            icon_button(t, "italic", &icons::ITALIC, style.italic, cx).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| {
                    this.command("italic", window, cx);
                },
            )),
        )
        .child(
            button("text-color", t, cx)
                .child(swatch(&icons::SWATCH_TEXT, 10.0, text_tint))
                .on_click(cx.listener(|this, ev: &ClickEvent, _window, cx| {
                    this.popover = Some((Popover::TextColor, ev.position()));
                    cx.notify();
                })),
        )
        .child(
            button("fill-color", t, cx)
                .child(swatch(&icons::SWATCH_FILL, 12.0, fill_tint))
                .on_click(cx.listener(|this, ev: &ClickEvent, _window, cx| {
                    this.popover = Some((Popover::Fill, ev.position()));
                    cx.notify();
                })),
        )
        .child(div().w(px(10.0)))
        .child(
            icon_button(t, "left", &icons::LEFT, style.align == Some(HAlign::Left), cx).on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.command("left", window, cx);
                }),
            ),
        )
        .child(
            icon_button(t, "center", &icons::CENTER, style.align == Some(HAlign::Center), cx)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.command("center", window, cx);
                })),
        )
        .child(
            icon_button(t, "right", &icons::RIGHT, style.align == Some(HAlign::Right), cx)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.command("right", window, cx);
                })),
        )
        .child(div().w(px(10.0)))
        .child(
            icon_button(t, "clip-text", &icons::CLIP_TEXT, style.mode == TextMode::Clip, cx)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.command("clip-text", window, cx);
                })),
        )
        .child(
            icon_button(t, "wrap-text", &icons::WRAP_TEXT, style.mode == TextMode::Wrap, cx)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.command("wrap-text", window, cx);
                })),
        )
        .child(div().w(px(10.0)))
        .child(
            icon_button(t, "total", &icons::SUM, false, cx).on_click(
                cx.listener(|this, ev: &ClickEvent, window, cx| {
                    this.popup(window, cx, ev.position(), total_menu());
                    this.menu_owner = Some("total");
                    cx.notify();
                }),
            ),
        )
        .child(
            icon_button(t, "more", &icons::MORE, false, cx).on_click(
                cx.listener(|this, ev: &ClickEvent, window, cx| {
                    let header = this.sheet().header;
                    let ways = sort_ways(this.sheet(), this.sel.rect(), &this.calc);
                    this.popup(window, cx, ev.position(), more_menu(header, ways));
                    this.menu_owner = Some("more");
                    cx.notify();
                }),
            ),
        );

    div()
        .w_full()
        .h(px(BAR_H))
        .flex()
        .flex_row()
        .items_center()
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .flex()
                .items_center()
                .when_some(header, |d, h| d.child(h)),
        )
        .child(right)
}

/// The format shown for the active cell.
fn style_format(this: &SheetState) -> Format {
    let p = this.sel.active;
    this.calc
        .values()
        .get(&p)
        .map_or(this.sheet().style(p).format, |c| c.format)
}

fn formula_bar(this: &SheetState, t: &Theme, cx: &mut Context<SheetState>) -> Div {
    let sel = this.sel;
    let r = sel.rect();
    let sheet = this.sheet();
    let name = if r.is_single() {
        sel.active.to_string()
    } else if r.rows() == sheet.rows() && r.cols() == sheet.cols() {
        "All".into()
    } else if r.rows() == sheet.rows() {
        format!("{}:{}", col_name(r.min.col), col_name(r.max.col))
    } else if r.cols() == sheet.cols() {
        format!("{}:{}", r.min.row + 1, r.max.row + 1)
    } else {
        r.to_string()
    };
    let editing_here = this
        .editing
        .as_ref()
        .is_some_and(|e| e.place == Place::Bar);
    let shown = if this.editing.is_some() {
        this.input_text(cx)
    } else {
        sheet.input(sel.active).to_string()
    };
    let error = match this.calc.values().get(&sel.active).map(|c| &c.value) {
        Some(Value::Err(e)) if this.editing.is_none() => Some(e.explain()),
        _ => None,
    };
    let field: AnyElement = if editing_here {
        div()
            .flex_1()
            .min_w(px(0.0))
            .h(px(26.0))
            .flex()
            .items_center()
            .rounded(px(7.0))
            .bg(t.bg)
            .shadow(focus_ring(t))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.edit_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .px(px(10.0))
            .font_spec(font(13.0, 400.0))
            .text_color(t.text)
            .child(BaseInput::new(&this.input))
            .into_any_element()
    } else {
        div()
            .id("formula-bar")
            .test_support()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .flex()
            .items_center()
            .px(px(10.0))
            .font_spec(font(13.0, 400.0))
            .text_color(t.text)
            .truncate()
            .child(shown)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                if let Some(e) = &mut this.editing {
                    e.place = Place::Bar;
                    this.focus_editor(window, cx);
                    cx.notify();
                } else {
                    this.begin_edit(Place::Bar, None, window, cx);
                }
            }))
            .into_any_element()
    };
    let mut bar = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(76.0))
                .font_spec(font(12.0, 500.0))
                .text_color(t.muted)
                .child(name),
        )
        .child(div().w(px(1.0)).h(px(16.0)).bg(t.edge))
        .child(field);
    if let Some(e) = error {
        bar = bar.child(
            div()
                .pr(px(14.0))
                .font_spec(font(12.0, 400.0))
                .text_color(t.danger)
                .child(e),
        );
    }
    div()
        .w_full()
        .flex()
        .flex_col()
        .border_t_1()
        .border_b_1()
        .border_color(t.edge)
        .child(div().w_full().h(px(32.0)).flex().items_center().child(bar))
}

// Floating panels: colour palettes

const SWATCH: f32 = 22.0;

fn panel(t: &Theme) -> Div {
    div()
        .bg(t.panel)
        .rounded(px(10.0))
        .border_1()
        .border_color(t.edge)
        .shadow_lg()
}

/// The active cell's colour of the kind a popover changes.
fn chosen(this: &SheetState, p: Popover) -> Option<Tint> {
    let style = this.sheet().style(this.sel.active);
    if p == Popover::Fill {
        style.fill
    } else {
        style.color
    }
}

fn palette(
    this: &SheetState,
    t: &Theme,
    p: Popover,
    at: Point<Pixels>,
    cx: &mut Context<SheetState>,
) -> Button {
    let left = (f32::from(at.x) - 135.0).max(8.0);
    let top = f32::from(at.y) + 14.0;
    let content = if p == Popover::Fill {
        fills(this, t, cx)
    } else {
        text_palette(this, t, cx)
    };
    observed(
        panel(t)
            .id("palette")
            .occlude()
            .absolute()
            .left(px(left))
            .top(px(top))
            .child(content),
    )
}

/// Text colour: the default first, then each colour as a solid dot.
fn text_palette(this: &SheetState, t: &Theme, cx: &mut Context<SheetState>) -> Div {
    let now = chosen(this, Popover::TextColor);
    let all: Vec<Option<Tint>> = std::iter::once(None).chain(Tint::ALL.into_iter().map(Some)).collect();
    let mut row = div().flex().flex_row().p(px(12.0)).gap(px(6.0));
    for tint in all {
        let (name, ink) = tint.map_or(("Default".to_string(), t.text), |c| (c.name().to_string(), t.ink(c)));
        let on = now == tint;
        let dot = observed(
            div()
                .id(SharedString::from(format!("tint-{name}")))
                .flex()
                .items_center()
                .justify_center()
                .w(px(SWATCH))
                .h(px(SWATCH))
                .rounded(px(SWATCH / 2.0))
                .bg(ink)
                .when(on, |e| e.child(icon(&icons::CHECK, 12.0, t.bg)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.tint(false, tint, window, cx);
                    this.popover = None;
                    cx.notify();
                })),
        );
        row = row.child(wrap_swatch(t, dot, on));
    }
    row
}

/// Every fill: a column for each colour, pale to deep.
fn fills(this: &SheetState, t: &Theme, cx: &mut Context<SheetState>) -> Div {
    let now = this.sheet().style(this.sel.active).fill;
    let all: Vec<Option<Tint>> = Tint::fills().collect();
    let dot = |tint: Option<Tint>| -> AnyElement {
        let on = now == tint;
        let (name, face, edge) = match tint {
            // An empty cell, drawn as one.
            None => ("No Fill".to_string(), t.bg, t.text.opacity(0.18)),
            Some(c) => (c.fill_name(), t.fill(c), t.ink(c).opacity(0.18)),
        };
        let d = observed(
            div()
                .id(SharedString::from(format!("tint-{name}")))
                .flex()
                .items_center()
                .justify_center()
                .w(px(SWATCH))
                .h(px(SWATCH))
                .rounded(px(SWATCH / 2.0))
                .bg(face)
                .border_1()
                .border_color(edge)
                .when(on, |e| e.child(icon(&icons::CHECK, 12.0, t.text)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.tint(true, tint, window, cx);
                    this.popover = None;
                    cx.notify();
                })),
        );
        wrap_swatch(t, d, on)
    };
    let rows: Vec<AnyElement> = all
        .chunks(Tint::ALL.len())
        .map(|r| {
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .children(r.iter().map(|c| dot(*c)))
                .into_any_element()
        })
        .collect();
    div().flex().flex_col().p(px(12.0)).gap(px(6.0)).children(rows)
}

/// Marks the chosen swatch with a ring that stands off it on the panel, so it shows on any colour.
fn wrap_swatch(t: &Theme, dot: Button, on: bool) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .when(on, |e| {
            e.rounded(px((SWATCH + 6.0) / 2.0))
                .p(px(3.0))
                .border_1()
                .border_color(t.accent)
        })
        .child(dot)
        .into_any_element()
}

#[allow(dead_code)]
const _: f32 = GUTTER + HEAD_H + grid::ROW_H;
#[allow(dead_code)]
fn _unused(_: &SheetState, _: &Theme, _: &Pos) {}

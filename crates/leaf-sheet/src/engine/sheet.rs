//! A sheet's contents, and the edits people make to them.
//!
//! `Sheet` is cheap to clone: its cells sit behind an `Rc` that an edit copies on first write, so
//! undo keeps whole sheets instead of inverse operations.

use std::cell::Cell as StdCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use super::date;
use super::eval::{Computed, Env, Values};
use super::parse::{self, Expr};
use super::refs::{MAX_COLS, MAX_ROWS, Pos, Rect, Splice};
use super::tailwind::{HUES, STEPS};
use super::value::{self, ErrorKind, Format, Value};

/// A cell's colour, saved by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Tint {
    // Palette entries rather than fixed colours, so a table reads well in light and dark. As a
    // fill, each is the Light one of its shades, which keeps the names tables saved before shades.
    Gray,
    Red,
    Orange,
    Yellow,
    Green,
    Teal,
    Blue,
    Purple,
    Pink,
    /// A fill of one of [`Tint::ALL`] at another of its [`SHADES`]. Never the Light one, which is
    /// the plain colour.
    Shade {
        color: u8,
        shade: u8,
    },
    // Fixed colours, the same in light and dark. Tables saved before the shades can hold these,
    // but the menus no longer offer them.
    Black,
    White,
    /// A Tailwind colour, by its place in [`HUES`] and [`STEPS`].
    Tailwind {
        hue: u8,
        step: u8,
    },
}

/// The shades a fill comes in, lightest first.
pub const SHADES: [&str; 4] = ["Pale", "Light", "Medium", "Deep"];
const LIGHT: u8 = 1;

impl Tint {
    /// The ones that suit both light and dark.
    pub const ALL: [Self; 9] = [
        Self::Gray,
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Teal,
        Self::Blue,
        Self::Purple,
        Self::Pink,
    ];

    /// One of [`Tint::ALL`], by its place there, at one of [`SHADES`].
    pub fn shaded(color: u8, shade: u8) -> Self {
        if shade == LIGHT {
            Self::ALL[color as usize]
        } else {
            Self::Shade { color, shade }
        }
    }

    /// The fill menu, a shade at a time across the colours. No fill (`None`) heads the gray
    /// column, which moves down a shade for it: its grays are the lightest of all.
    pub fn fills() -> impl Iterator<Item = Option<Self>> {
        (0..SHADES.len() as u8).flat_map(|shade| {
            (0..Self::ALL.len() as u8).map(move |color| match (color, shade) {
                (0, 0) => None,
                (0, _) => Some(Self::shaded(0, shade - 1)),
                _ => Some(Self::shaded(color, shade)),
            })
        })
    }

    /// Where a palette entry sits among [`Tint::ALL`] and [`SHADES`].
    pub fn place(self) -> Option<(u8, u8)> {
        match self {
            Self::Shade { color, shade } => Some((color, shade)),
            t => Self::ALL
                .iter()
                .position(|&c| c == t)
                .map(|i| (i as u8, LIGHT)),
        }
    }

    pub fn name(self) -> String {
        match self {
            Self::Shade { color, shade } => {
                format!("{} {:?}", SHADES[shade as usize], Self::ALL[color as usize])
            }
            Self::Tailwind { hue, step } => {
                format!("{} {}", HUES[hue as usize].0, STEPS[step as usize])
            }
            named => format!("{named:?}"),
        }
    }

    /// The name a fill goes by in the menu, which gives the Light shade too.
    pub fn fill_name(self) -> String {
        match self.place() {
            Some((_, LIGHT)) => format!("Light {self:?}"),
            _ => self.name(),
        }
    }

    /// The sRGB of a colour that is the same in light and dark.
    pub fn fixed(self) -> Option<u32> {
        match self {
            Self::Black => Some(0x00_0000),
            Self::White => Some(0xFF_FFFF),
            Self::Tailwind { hue, step } => Some(HUES[hue as usize].1[step as usize]),
            _ => None,
        }
    }
}

impl From<Tint> for String {
    fn from(t: Tint) -> Self {
        t.name()
    }
}

impl TryFrom<String> for Tint {
    type Error = String;

    /// Reads a name such as `Green` or `Deep Green`, or a Tailwind class's ending such as
    /// `sky-400`.
    fn try_from(s: String) -> Result<Self, String> {
        let place = |i: Option<usize>| i.map(|i| i as u8);
        let color = |s: &str| {
            place(
                Self::ALL
                    .iter()
                    .position(|c| c.name().eq_ignore_ascii_case(s)),
            )
        };
        let found = if let Some((first, second)) = s.split_once([' ', '-']) {
            let shade = place(SHADES.iter().position(|n| n.eq_ignore_ascii_case(first)));
            let tailwind = || {
                let hue = place(HUES.iter().position(|h| h.0.eq_ignore_ascii_case(first)));
                let step = place(STEPS.iter().position(|n| second.parse() == Ok(*n)));
                hue.zip(step)
                    .map(|(hue, step)| Self::Tailwind { hue, step })
            };
            (shade
                .zip(color(second))
                .map(|(shade, color)| Self::shaded(color, shade)))
            .or_else(tailwind)
        } else {
            (Self::ALL.into_iter().chain([Self::Black, Self::White]))
                .find(|t| t.name().eq_ignore_ascii_case(&s))
        };
        found.ok_or_else(|| format!("{s:?} isn’t a color. Use one like Green or Deep Blue."))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

/// What a cell does with text wider than its column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextMode {
    /// Runs on into empty neighbours, as a spreadsheet's text does (cut at a filled one).
    #[default]
    Overflow,
    /// Stays in its own column, cut with an ellipsis.
    Clip,
    /// Wraps inside its column; the row grows to show every line.
    Wrap,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    #[serde(skip_serializing_if = "is_default")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub align: Option<HAlign>,
    #[serde(skip_serializing_if = "is_default")]
    pub color: Option<Tint>,
    #[serde(skip_serializing_if = "is_default")]
    pub fill: Option<Tint>,
    #[serde(skip_serializing_if = "is_default")]
    pub format: Format,
    #[serde(skip_serializing_if = "is_default")]
    pub decimals: Option<u8>,
    #[serde(skip_serializing_if = "is_default")]
    pub mode: TextMode,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// The text entered, a formula, or for an image cell the picture's file name.
    pub input: Rc<str>,
    pub style: Style,
    /// The picture kept beside the tables, by its file name there.
    pub image: Option<Rc<str>>,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            input: "".into(),
            style: Style::default(),
            image: None,
        }
    }
}

impl Cell {
    fn is_blank(&self) -> bool {
        self.input.is_empty() && self.style == Style::default() && self.image.is_none()
    }

    pub fn is_formula(&self) -> bool {
        self.style.format != Format::Text && self.input.len() > 1 && self.input.starts_with('=')
    }
}

pub const DEFAULT_COL_WIDTH: f32 = 104.0;
const START_COLS: u32 = 26;
const START_ROWS: u32 = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    cells: Rc<BTreeMap<Pos, Cell>>,
    widths: Rc<BTreeMap<u32, f32>>,
    /// The first row stays in view while the rest scrolls, and sorting leaves it alone.
    pub header: bool,
    cols: u32,
    rows: u32,
}

impl Default for Sheet {
    fn default() -> Self {
        Self {
            cells: Rc::default(),
            widths: Rc::default(),
            header: false,
            cols: START_COLS,
            rows: START_ROWS,
        }
    }
}

impl Sheet {
    pub fn cols(&self) -> u32 {
        self.cols
    }

    pub fn rows(&self) -> u32 {
        self.rows
    }

    pub fn cells(&self) -> &BTreeMap<Pos, Cell> {
        &self.cells
    }

    pub fn cell(&self, p: Pos) -> Option<&Cell> {
        self.cells.get(&p)
    }

    pub fn input(&self, p: Pos) -> &str {
        self.cells.get(&p).map_or("", |c| &c.input)
    }

    pub fn style(&self, p: Pos) -> Style {
        self.cells.get(&p).map_or_else(Style::default, |c| c.style)
    }

    /// The picture in a cell, by its file name beside the tables.
    pub fn image(&self, p: Pos) -> Option<&str> {
        self.cells.get(&p).and_then(|c| c.image.as_deref())
    }

    /// Puts a picture in a cell, keeping its style. The file name shows in its place in text.
    pub fn set_image(&mut self, p: Pos, key: &str, name: &str) {
        let mut cell = self.cells.get(&p).cloned().unwrap_or_default();
        cell.input = name.into();
        cell.image = Some(key.into());
        self.put(p, cell);
    }

    pub fn width(&self, col: u32) -> f32 {
        self.widths.get(&col).copied().unwrap_or(DEFAULT_COL_WIDTH)
    }

    pub fn widths(&self) -> &BTreeMap<u32, f32> {
        &self.widths
    }

    pub fn set_width(&mut self, col: u32, width: f32) {
        Rc::make_mut(&mut self.widths).insert(col, width.clamp(32.0, 800.0).round());
    }

    /// One past the last column and row that hold anything.
    pub fn used(&self) -> (u32, u32) {
        let cols = self.cells.last_key_value().map_or(0, |(p, _)| p.col + 1);
        let rows = self.cells.keys().map(|p| p.row + 1).max().unwrap_or(0);
        (cols, rows)
    }

    /// Room to keep going past the last thing entered.
    fn grow(&mut self) {
        let (cols, rows) = self.used();
        self.cols = self.cols.max(cols + 4).min(MAX_COLS);
        self.rows = self.rows.max(rows + 50).min(MAX_ROWS);
    }

    pub fn put(&mut self, p: Pos, cell: Cell) {
        if p.col >= MAX_COLS || p.row >= MAX_ROWS {
            return;
        }
        let cells = Rc::make_mut(&mut self.cells);
        if cell.is_blank() {
            cells.remove(&p);
        } else {
            cells.insert(p, cell);
        }
        if p.col + 1 >= self.cols || p.row + 1 >= self.rows {
            self.grow();
        }
    }

    /// Enters text as if typed: `$5` and `10%` also set how the cell shows its number.
    pub fn enter(&mut self, p: Pos, input: &str) {
        let mut cell = self.cells.get(&p).cloned().unwrap_or_default();
        let mut input = input.to_string();
        if cell.style.format != Format::Text && !input.starts_with('=') {
            let (value, format) = value::parse_literal(&input);
            if cell.style.format == Format::Percent
                && format == Format::Auto
                && matches!(value, Value::Num(_))
            {
                input.push('%');
            }
            if cell.style.format == Format::Auto
                || (format == Format::Date && cell.style.format != Format::Date)
            {
                cell.style.format = format;
            }
        }
        cell.input = input.into();
        // Typing over a picture replaces it, as typing over a value does.
        cell.image = None;
        self.put(p, cell);
    }

    pub fn clear(&mut self, r: Rect) {
        for p in self.filled(r) {
            let cell = Cell {
                input: "".into(),
                style: self.style(p),
                image: None,
            };
            self.put(p, cell);
        }
    }

    /// Positions in a rect that hold a cell.
    pub fn filled(&self, r: Rect) -> Vec<Pos> {
        (r.min.col..=r.max.col)
            .flat_map(|c| {
                self.cells
                    .range(Pos::new(c, r.min.row)..=Pos::new(c, r.max.row))
                    .map(|(p, _)| *p)
            })
            .collect()
    }

    /// Changes the style of every cell in a rect. A rect running to the sheet's edge stops at the
    /// part in use, so colouring a column doesn't create a cell in every row.
    pub fn restyle(&mut self, r: Rect, f: impl Fn(&mut Style)) {
        for p in self.trim(r).iter() {
            let mut cell = self.cells.get(&p).cloned().unwrap_or_default();
            f(&mut cell.style);
            self.put(p, cell);
        }
    }

    /// Whole-column and whole-row selections cut to the part in use.
    pub fn trim(&self, r: Rect) -> Rect {
        let (cols, rows) = self.used();
        let mut r = r;
        if r.min.row == 0 && r.max.row + 1 >= self.rows {
            r.max.row = rows.max(1) - 1;
        }
        if r.min.col == 0 && r.max.col + 1 >= self.cols {
            r.max.col = cols.max(1) - 1;
        }
        r
    }

    /// Inserts or deletes whole rows or columns, and every formula follows the cells it named.
    pub fn splice(&mut self, edit: Splice) {
        let old = std::mem::take(Rc::make_mut(&mut self.cells));
        let cells = old
            .into_iter()
            .filter_map(|(p, mut c)| {
                let p = edit.moved_pos(p)?;
                if c.is_formula() {
                    c.input = parse::splice_input(&c.input, edit).into();
                }
                (p.col < MAX_COLS && p.row < MAX_ROWS).then_some((p, c))
            })
            .collect();
        self.cells = Rc::new(cells);
        if edit.cols {
            self.widths = Rc::new(
                self.widths
                    .iter()
                    .filter_map(|(c, w)| Some((edit.moved(*c)?, *w)))
                    .collect(),
            );
        }
        let resize = |n: u32, min: u32, max: u32| {
            (i64::from(n) + edit.count).clamp(i64::from(min), i64::from(max)) as u32
        };
        if edit.cols {
            self.cols = resize(self.cols, START_COLS, MAX_COLS);
        } else {
            self.rows = resize(self.rows, START_ROWS, MAX_ROWS);
        }
        self.grow();
    }

    /// Whether a cell's formula reads down several rows.
    fn is_total(&self, p: Pos) -> bool {
        parse::references(self.input(p))
            .iter()
            .any(|(r, _)| r.rect().rows() > 1)
    }

    /// The part of a selection a sort reorders: its filled rows, without the header or a total
    /// that closes them.
    pub fn sort_within(&self, r: Rect) -> Option<Rect> {
        let mut r = self.trim(r);
        if self.header && r.min.row == 0 {
            r.min.row = 1;
        }
        let filled = self.filled(r);
        r.max.row = (filled.iter().filter(|p| !self.input(**p).is_empty()))
            .map(|p| p.row)
            .max()?;
        // In a column of running totals the row above has one too, and those rows do sort.
        let closes = |col: u32| {
            r.max.row > r.min.row
                && self.is_total(Pos::new(col, r.max.row))
                && !self.is_total(Pos::new(col, r.max.row - 1))
        };
        if (r.min.col..=r.max.col).any(closes) {
            r.max.row -= 1;
        }
        (r.max.row > r.min.row).then_some(r)
    }

    /// The rows a sort by `at`'s column would reorder: the run of filled cells around it, leaving
    /// out the header and any total beneath.
    pub fn sort_region(&self, at: Pos) -> Option<Rect> {
        let first = u32::from(self.header);
        let sortable = |row: u32| {
            let p = Pos::new(at.col, row);
            !self.input(p).is_empty() && !self.is_total(p)
        };
        if at.row < first || !sortable(at.row) {
            return None;
        }
        let mut lo = at.row;
        while lo > first && sortable(lo - 1) {
            lo -= 1;
        }
        let mut hi = at.row;
        while sortable(hi + 1) {
            hi += 1;
        }
        let cols = self.used().0;
        (hi > lo).then(|| Rect::new(Pos::new(0, lo), Pos::new(cols - 1, hi)))
    }

    /// Reorders the rows of `region` by one column. Empty cells always sort last.
    pub fn sort(&mut self, region: Rect, col: u32, descending: bool, values: &Values) {
        let key = |row: u32| {
            values
                .get(&Pos::new(col, row))
                .map_or(Value::Empty, |c| c.value.clone())
        };
        let mut order: Vec<(u32, Value)> = (region.min.row..=region.max.row)
            .map(|r| (r, key(r)))
            .collect();
        order.sort_by(|(_, a), (_, b)| {
            let empty = |v: &Value| *v == Value::Empty;
            empty(a).cmp(&empty(b)).then_with(|| {
                if descending {
                    b.compare(a)
                } else {
                    a.compare(b)
                }
            })
        });
        let old = self.cells.clone();
        for (i, (from, _)) in order.iter().enumerate() {
            let to = region.min.row + i as u32;
            for col in region.min.col..=region.max.col {
                let mut cell = old.get(&Pos::new(col, *from)).cloned().unwrap_or_default();
                if cell.is_formula() {
                    cell.input =
                        parse::shift_input(&cell.input, 0, i64::from(to) - i64::from(*from)).into();
                }
                self.put(Pos::new(col, to), cell);
            }
        }
    }

    /// Extends `src` over `dst` (which contains it) as dragging the fill handle does: formulas
    /// shift, sequences continue, and anything else repeats.
    pub fn fill(&mut self, src: Rect, dst: Rect) {
        let vertical = dst.min.col == src.min.col && dst.max.col == src.max.col;
        let lanes = if vertical {
            src.min.col..=src.max.col
        } else {
            src.min.row..=src.max.row
        };
        for lane in lanes {
            let at = |i: u32| {
                if vertical {
                    Pos::new(lane, i)
                } else {
                    Pos::new(i, lane)
                }
            };
            let span = |r: Rect| {
                if vertical {
                    (r.min.row, r.max.row)
                } else {
                    (r.min.col, r.max.col)
                }
            };
            let ((s0, s1), (d0, d1)) = (span(src), span(dst));
            let cells: Vec<Cell> = (s0..=s1)
                .map(|i| self.cells.get(&at(i)).cloned().unwrap_or_default())
                .collect();
            let series = Series::detect(&cells);
            let n = i64::from(s1 - s0 + 1);
            for i in (d0..=d1).filter(|i| !(s0..=s1).contains(i)) {
                let offset = i64::from(i) - i64::from(s0);
                let from = offset.rem_euclid(n);
                let mut cell = cells[from as usize].clone();
                if cell.is_formula() {
                    let d = offset - from;
                    let (dc, dr) = if vertical { (0, d) } else { (d, 0) };
                    cell.input = parse::shift_input(&cell.input, dc, dr).into();
                } else if let Some(s) = &series {
                    cell.input = s.at(offset, cell.style.format).into();
                }
                self.put(at(i), cell);
            }
        }
    }
}

/// A run the fill handle can continue.
enum Series {
    Numbers {
        start: f64,
        step: f64,
    },
    /// `Week 1`, `Week 2`, …
    Numbered {
        prefix: String,
        start: i64,
        step: i64,
    },
    /// Month and weekday names, in the list and at the length typed.
    Names {
        list: &'static [&'static str],
        short: bool,
        start: i64,
        step: i64,
    },
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

impl Series {
    fn detect(cells: &[Cell]) -> Option<Self> {
        if cells
            .iter()
            .any(|c| c.is_formula() || c.style.format == Format::Text)
        {
            return None;
        }
        let literals: Vec<(Value, Format)> = cells
            .iter()
            .map(|c| value::parse_literal(&c.input))
            .collect();
        let nums: Vec<f64> = literals
            .iter()
            .filter_map(|(v, _)| {
                if let Value::Num(n) = v {
                    Some(*n)
                } else {
                    None
                }
            })
            .collect();
        if nums.len() == cells.len() {
            let start = nums[0];
            return match nums.len() {
                // One number repeats; one date counts on.
                1 => (literals[0].1 == Format::Date).then_some(Self::Numbers { start, step: 1.0 }),
                _ => {
                    let step = nums[1] - nums[0];
                    let even = nums
                        .windows(2)
                        .all(|w| (w[1] - w[0] - step).abs() < 1e-9 * step.abs().max(1.0));
                    even.then_some(Self::Numbers { start, step })
                }
            };
        }
        let step_of = |ns: &[i64]| match ns {
            [_] => Some(1),
            [a, b, ..] if ns.windows(2).all(|w| w[1] - w[0] == b - a) => Some(b - a),
            _ => None,
        };
        for list in [&MONTHS[..], &WEEKDAYS[..]] {
            for short in [false, true] {
                let find = |c: &Cell| {
                    let i = list.iter().position(|n| {
                        c.input
                            .eq_ignore_ascii_case(if short { &n[..3] } else { n })
                    })?;
                    Some(i as i64)
                };
                if let Some(ns) = cells.iter().map(find).collect::<Option<Vec<_>>>()
                    && let Some(step) = step_of(&ns)
                {
                    return Some(Self::Names {
                        list,
                        short,
                        start: ns[0],
                        step,
                    });
                }
            }
        }
        let split = |c: &Cell| {
            let digits = c.input.bytes().rev().take_while(u8::is_ascii_digit).count();
            let (prefix, n) = c.input.split_at(c.input.len() - digits);
            (!prefix.is_empty() && (1..=9).contains(&digits))
                .then(|| Some((prefix.to_string(), n.parse().ok()?)))?
        };
        let parts: Vec<(String, i64)> = cells.iter().map(split).collect::<Option<_>>()?;
        let ns: Vec<i64> = parts.iter().map(|p| p.1).collect();
        let prefix = parts[0].0.clone();
        parts.iter().all(|p| p.0 == prefix).then_some(())?;
        Some(Self::Numbered {
            prefix,
            start: ns[0],
            step: step_of(&ns)?,
        })
    }

    fn at(&self, i: i64, format: Format) -> String {
        match self {
            Self::Numbers { start, step } => {
                let n = start + step * i as f64;
                match format {
                    Format::Date => date::display(n).unwrap_or_else(|| value::general(n, 15)),
                    Format::Percent => format!("{}%", value::general(n * 100.0, 12)),
                    _ => value::general(n, 12),
                }
            }
            Self::Numbered {
                prefix,
                start,
                step,
            } => format!("{prefix}{}", (start + step * i).max(0)),
            Self::Names {
                list,
                short,
                start,
                step,
            } => {
                let name = list[(start + step * i).rem_euclid(list.len() as i64) as usize];
                if *short {
                    name[..3].into()
                } else {
                    name.into()
                }
            }
        }
    }
}

/// Computes a sheet's values, keeping parsed formulas between runs.
#[derive(Default)]
pub struct Calc {
    values: Values,
    parsed: HashMap<Rc<str>, Rc<Formula>>,
    seed: StdCell<u64>,
}

struct Formula {
    expr: Expr,
    reads: Vec<Rect>,
}

impl Formula {
    fn new(input: &str) -> Self {
        let expr = parse::parse(&input[1..]).unwrap_or_else(Expr::Err);
        let mut reads = Vec::new();
        expr.each_ref(&mut |r| reads.push(r.rect()));
        Self { expr, reads }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Open,
    Done,
}

impl Calc {
    pub fn values(&self) -> &Values {
        &self.values
    }

    pub fn value(&self, p: Pos) -> Value {
        self.values
            .get(&p)
            .map_or(Value::Empty, |c| c.value.clone())
    }

    /// Recomputes everything. `now` is the local date and time as a serial.
    ///
    /// Formulas run after the ones they read, off an explicit stack: a column of ten thousand
    /// running totals is ten thousand deep, more than a browser's call stack holds.
    pub fn run(&mut self, sheet: &Sheet, now: f64) {
        self.seed.set(
            self.seed
                .get()
                .wrapping_add(now.to_bits())
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                | 1,
        );
        let mut formulas: BTreeMap<Pos, Rc<Formula>> = BTreeMap::new();
        let mut parsed = HashMap::with_capacity(self.parsed.len());
        self.values.clear();
        for (p, cell) in sheet.cells() {
            if cell.is_formula() {
                let f = parsed.entry(cell.input.clone()).or_insert_with(|| {
                    self.parsed
                        .get(&cell.input)
                        .cloned()
                        .unwrap_or_else(|| Rc::new(Formula::new(&cell.input)))
                });
                formulas.insert(*p, f.clone());
            } else if !cell.input.is_empty() {
                let value = if cell.style.format == Format::Text {
                    Value::text(cell.input.clone())
                } else {
                    value::parse_literal(&cell.input).0
                };
                self.values.insert(
                    *p,
                    Computed {
                        value,
                        format: cell.style.format,
                    },
                );
            }
        }
        self.parsed = parsed;

        let used = sheet.used();
        let mut marks: HashMap<Pos, Mark> = HashMap::with_capacity(formulas.len());
        let mut stack: Vec<Pos> = Vec::new();
        for &root in formulas.keys() {
            stack.push(root);
            while let Some(&p) = stack.last() {
                match marks.get(&p) {
                    Some(Mark::Done) => {
                        stack.pop();
                        continue;
                    }
                    Some(Mark::Open) => {}
                    None => {
                        marks.insert(p, Mark::Open);
                        let depth = stack.len();
                        let mut circular = false;
                        for r in &formulas[&p].reads {
                            for q in reads_in(&formulas, *r, used) {
                                match marks.get(&q) {
                                    Some(Mark::Open) => circular = true,
                                    Some(Mark::Done) => {}
                                    None => stack.push(q),
                                }
                            }
                        }
                        if circular {
                            stack.truncate(depth);
                            self.finish(p, Value::Err(ErrorKind::Circular), Format::Auto, sheet);
                            marks.insert(p, Mark::Done);
                            stack.pop();
                            continue;
                        }
                        if stack.len() > depth {
                            continue;
                        }
                    }
                }
                let env = Env {
                    values: &self.values,
                    used,
                    at: p,
                    now,
                    seed: &self.seed,
                };
                let expr = &formulas[&p].expr;
                let value = match env.eval(expr) {
                    Value::Empty => Value::Num(0.0),
                    v => v,
                };
                let format = env.format_of(expr);
                self.finish(p, value, format, sheet);
                marks.insert(p, Mark::Done);
                stack.pop();
            }
        }
    }

    fn finish(&mut self, p: Pos, value: Value, inferred: Format, sheet: &Sheet) {
        let chosen = sheet.style(p).format;
        let format = if chosen == Format::Auto {
            inferred
        } else {
            chosen
        };
        self.values.insert(p, Computed { value, format });
    }

    /// What a cell shows.
    pub fn display(&self, sheet: &Sheet, p: Pos) -> String {
        self.values.get(&p).map_or_else(String::new, |c| {
            value::display(&c.value, c.format, sheet.style(p).decimals)
        })
    }

    pub fn summary(&self, r: Rect) -> Summary {
        let mut s = Summary::default();
        for c in r.min.col..=r.max.col {
            for (_, v) in self
                .values
                .range(Pos::new(c, r.min.row)..=Pos::new(c, r.max.row))
            {
                match v.value {
                    Value::Num(n) => {
                        s.sum += n;
                        s.numbers += 1;
                        if s.format == Format::Auto {
                            s.format = v.format;
                        }
                    }
                    Value::Empty => continue,
                    _ => {}
                }
                s.filled += 1;
            }
        }
        s
    }
}

/// The formulas inside a rect.
fn reads_in(
    formulas: &BTreeMap<Pos, Rc<Formula>>,
    r: Rect,
    used: (u32, u32),
) -> impl Iterator<Item = Pos> {
    let last = r.max.col.min(used.0.max(1) - 1);
    (r.min.col..=last).flat_map(move |c| {
        formulas
            .range(Pos::new(c, r.min.row)..=Pos::new(c, r.max.row))
            .map(|(p, _)| *p)
    })
}

/// Totals of a selection.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Summary {
    pub sum: f64,
    pub numbers: usize,
    pub filled: usize,
    pub format: Format,
}

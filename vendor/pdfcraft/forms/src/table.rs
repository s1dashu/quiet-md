//! A table of text fields (Prepare a form ▸ Text field table): an area divided into rows and
//! columns, one text field in each cell, every column naming its cells from a pattern.
//!
//! The table is laid out in view space: points from the top-left of the page as displayed, after
//! `/Rotate`, so its rows run across the page as the person sees it whatever the page's rotation.
//! The engine maps each cell into user space and adds them all as one undoable edit.
//!
//! [`FieldTable::cells_for`] refuses a table [`add_field`](crate::add_field) would refuse part of
//! (a cell under [`MIN_FIELD_SIDE`], a name with a period, two cells with one name, a name the
//! form already has), so either all of the table is added or none of it is.

use std::collections::HashSet;
use std::fmt;

use crate::MIN_FIELD_SIDE;

/// The most rows a table can have.
pub const MAX_ROWS: usize = 100;
/// The most columns a table can have.
pub const MAX_COLUMNS: usize = 50;
/// The highest number the first row can count from.
pub const MAX_FIRST_ROW: usize = 99_999;

/// One column of a [`FieldTable`].
#[derive(Clone, Debug, PartialEq)]
pub struct TableColumn {
    /// How the column names its cells: see [`cell_name`].
    pub pattern: String,
    /// The column's share of the table's width, against the other columns' (any positive number).
    pub width: f64,
}

/// An area divided into rows and columns of text fields.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldTable {
    /// The area in view space, `[x0, y0, x1, y1]` with y down, corners in either order.
    pub rect: [f64; 4],
    pub rows: usize,
    pub columns: Vec<TableColumn>,
    /// Points left empty between two rows.
    pub row_gap: f64,
    /// Points left empty between two columns.
    pub column_gap: f64,
    /// The number the first row's names count from.
    pub first_row: usize,
}

/// One cell of a [`FieldTable`]: where its field goes (view space, `[x0, y0, x1, y1]` with y down)
/// and what it is called.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub rect: [f64; 4],
    pub name: String,
}

impl FieldTable {
    /// Four rows in one column filling `rect`, named after `base` (see [`column_pattern`]).
    pub fn new(rect: [f64; 4], base: &str) -> Self {
        FieldTable {
            rect,
            rows: 4,
            columns: vec![TableColumn { pattern: column_pattern(base, 1), width: 1.0 }],
            row_gap: 0.0,
            column_gap: 0.0,
            first_row: 1,
        }
    }

    /// Make the table `n` columns wide, `n` held to 1 to [`MAX_COLUMNS`]. Columns past `n` are
    /// dropped; a new one is named after `base` and is as wide as the others are on average, so
    /// the widths already set keep their proportions.
    pub fn set_columns(&mut self, n: usize, base: &str) {
        let n = n.clamp(1, MAX_COLUMNS);
        self.columns.truncate(n);
        let sum: f64 = self.columns.iter().map(|c| c.width).sum();
        let average = sum / self.columns.len().max(1) as f64;
        let width = if average.is_finite() && average > 0.0 { average } else { 1.0 };
        while self.columns.len() < n {
            let pattern = column_pattern(base, self.columns.len() + 1);
            self.columns.push(TableColumn { pattern, width });
        }
    }

    /// Where each cell goes and what it is called, row by row. Refuses a table out of bounds or
    /// with a cell under [`MIN_FIELD_SIDE`]; the names are not checked (see [`Self::cells_for`]).
    pub fn cells(&self) -> Result<Vec<Cell>, TableError> {
        let (rows, cols) = (self.rows, self.columns.len());
        if !(1..=MAX_ROWS).contains(&rows) {
            return Err(TableError::Rows);
        }
        if !(1..=MAX_COLUMNS).contains(&cols) {
            return Err(TableError::Columns);
        }
        if self.first_row > MAX_FIRST_ROW {
            return Err(TableError::FirstRow);
        }
        let gaps = [self.row_gap, self.column_gap];
        if !self.rect.iter().all(|v| v.is_finite())
            || !gaps.iter().all(|g| g.is_finite() && *g >= 0.0)
            || !self.columns.iter().all(|c| c.width.is_finite() && c.width > 0.0)
        {
            return Err(TableError::Numbers);
        }
        let r = self.rect;
        let (x0, y0, x1, y1) = (r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3]));
        // `rows` and `cols` are at most 100 and 50 from here on, so the counts below can't overflow
        // and are exact as floats.
        let row_height = (y1 - y0 - self.row_gap * (rows - 1) as f64) / rows as f64;
        let room = x1 - x0 - self.column_gap * (cols - 1) as f64;
        let total: f64 = self.columns.iter().map(|c| c.width).sum();
        // Corners far enough apart overflow to infinity.
        if !(row_height.is_finite() && room.is_finite() && total.is_finite()) {
            return Err(TableError::Numbers);
        }
        // Every number from here on is finite: the corners, gaps and widths are, and their sums were
        // checked above.
        if row_height < MIN_FIELD_SIDE {
            return Err(TableError::RowsTooShort);
        }
        let mut spans = Vec::with_capacity(cols);
        // The widths of the columns so far: each edge is worked out from the start, not from the
        // last edge, so rounding doesn't add up across the table.
        let mut before = 0.0;
        for (c, column) in self.columns.iter().enumerate() {
            let left = x0 + room * before / total + c as f64 * self.column_gap;
            before += column.width;
            // The last column ends at the table's edge, not where rounding puts it.
            let right = if c + 1 == cols { x1 } else { x0 + room * before / total + c as f64 * self.column_gap };
            if right - left < MIN_FIELD_SIDE {
                return Err(TableError::ColumnTooNarrow);
            }
            spans.push((left, right));
        }
        let mut cells = Vec::with_capacity(rows * cols);
        for row in 0..rows {
            let top = y0 + row as f64 * (row_height + self.row_gap);
            let bottom = if row + 1 == rows { y1 } else { top + row_height };
            if bottom - top < MIN_FIELD_SIDE {
                return Err(TableError::RowsTooShort);
            }
            for (c, (&(left, right), column)) in spans.iter().zip(&self.columns).enumerate() {
                // At most MAX_FIRST_ROW + MAX_ROWS * MAX_COLUMNS.
                let seq = self.first_row + row * cols + c;
                let name = cell_name(&column.pattern, self.first_row + row, c + 1, seq);
                cells.push(Cell { rect: [left, top, right, bottom], name });
            }
        }
        Ok(cells)
    }

    /// [`Self::cells`] for a form whose fields are called `existing` (full names), refusing a
    /// name with a period, a name two cells share and a name the form already has, as a field
    /// or as the parent of one.
    pub fn cells_for<'a>(&self, existing: impl IntoIterator<Item = &'a str>) -> Result<Vec<Cell>, TableError> {
        let cells = self.cells()?;
        // "a.b" also takes "a": a new field of that name would sit beside the parent of "a.b".
        let mut taken = HashSet::new();
        for name in existing {
            taken.insert(name);
            taken.extend(name.match_indices('.').filter_map(|(at, _)| name.get(..at)));
        }
        let mut seen = HashSet::with_capacity(cells.len());
        for cell in &cells {
            let name = cell.name.as_str();
            if name.contains('.') {
                return Err(TableError::Period(cell.name.clone()));
            }
            if !seen.insert(name) {
                return Err(TableError::Twice(cell.name.clone()));
            }
            if taken.contains(name) {
                return Err(TableError::Taken(cell.name.clone()));
            }
        }
        Ok(cells)
    }
}

/// The pattern a new table's column `column` (counted from 1) starts with: `{base}_N` for the
/// first, `{base}_c2_N`, `{base}_c3_N`, … after it.
pub fn column_pattern(base: &str, column: usize) -> String {
    if column <= 1 { format!("{base}_N") } else { format!("{base}_c{column}_N") }
}

/// The first of "Table1", "Table2", … that no field in `existing` (full names) starts with, so a
/// new table's names are free. One pass over the names, however many the form has.
pub fn free_base<'a>(existing: impl IntoIterator<Item = &'a str>) -> String {
    // The K of every "TableK" a name starts with: "Table1", "Table1_3" and "Table1.x" take 1, and
    // "Table12_1" takes 12, not 1.
    let taken: HashSet<u64> = existing
        .into_iter()
        .filter_map(|name| {
            let rest = name.strip_prefix("Table")?;
            let digits = rest.get(..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len()))?;
            digits.parse().ok()
        })
        .collect();
    // One of the first `taken.len() + 1` is always free.
    let k = (1..=taken.len() as u64 + 1).find(|k| !taken.contains(k)).unwrap_or(1);
    format!("Table{k}")
}

/// What may stand on either side of an `N` that is the row number.
const SEPARATORS: [char; 4] = ['_', '-', '/', ':'];

/// The name `pattern` gives the cell in `row` and `column` (`column` counted from 1); `seq` is the
/// cell's number counting along the rows.
///
/// - `{row}`, `{r}`, `{n}` and `#`: the row number; `[row]`, `[r]` and `[n]`: the row number in
///   brackets (`item[N]` → `item[1]`);
/// - `{col}` and `{c}`, `[col]` and `[c]`: the column number;
/// - `{seq}` and `[seq]`: the cell number, counting along the rows from the table's first row
///   number, so a table starting at row 1 numbers its cells 1, 2, 3, …;
/// - with no row or cell number, an `N` or `n` standing alone after `_`, `-`, `/` or `:`
///   (`price_N`, `line-n-total`) is the row number, so the N in `Name` or `NET_N` stays;
/// - with no row or cell number still, the row number goes at the end.
///
/// Braces and brackets match ignoring case. Anything else is kept as written, a period included,
/// though no field name may contain one: [`FieldTable::cells_for`] refuses those.
pub fn cell_name(pattern: &str, row: usize, column: usize, seq: usize) -> String {
    let row_number = row.to_string();
    let mut out = String::with_capacity(pattern.len() + 8);
    // Whether the name has a row or cell number yet.
    let mut numbered = false;
    let mut rest = pattern.trim();
    while let Some(at) = rest.find(['{', '[', '#']) {
        // `at` is where an ASCII character starts, so both halves are whole characters.
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        if let Some(after) = from.strip_prefix('#') {
            out.push_str(&row_number);
            numbered = true;
            rest = after;
            continue;
        }
        let (open, close) = if from.starts_with('[') { ('[', ']') } else { ('{', '}') };
        let inside = from.get(1..).unwrap_or_default();
        let token = inside.split_once(close).and_then(|(word, after)| {
            let is = |name: &str| word.eq_ignore_ascii_case(name);
            if is("row") || is("r") || is("n") {
                Some((row, true, after))
            } else if is("seq") {
                Some((seq, true, after))
            } else if is("col") || is("c") {
                Some((column, false, after))
            } else {
                None
            }
        });
        match token {
            Some((n, counts, after)) => {
                if open == '[' {
                    out.push('[');
                }
                out.push_str(&n.to_string());
                if open == '[' {
                    out.push(']');
                }
                numbered |= counts;
                rest = after;
            }
            None => {
                out.push(open);
                rest = inside;
            }
        }
    }
    out.push_str(rest);
    if numbered {
        return out;
    }
    substitute_isolated_n(&out, &row_number)
}

fn substitute_isolated_n(out: &str, row_number: &str) -> String {
    if out == "N" || out == "n" {
        return row_number.to_string();
    }
    let chars: Vec<char> = out.chars().collect();
    let mut named = String::with_capacity(out.len() + row_number.len());
    let mut numbered = false;
    for (i, &ch) in chars.iter().enumerate() {
        let after_separator = i.checked_sub(1).and_then(|p| chars.get(p)).is_some_and(|c| SEPARATORS.contains(c));
        let before_separator = chars.get(i + 1).is_none_or(|c| SEPARATORS.contains(c));
        if matches!(ch, 'N' | 'n') && after_separator && before_separator {
            named.push_str(row_number);
            numbered = true;
        } else {
            named.push(ch);
        }
    }
    if !numbered {
        named.push_str(row_number);
    }
    named
}

/// Why a table can't be added. Each is a mistake a person can make, with the numbers and names
/// apart from the words, so an interface can say it in its own language with [`TableError::said`].
#[derive(Clone, Debug, PartialEq)]
pub enum TableError {
    /// Fewer than one row, or more than [`MAX_ROWS`].
    Rows,
    /// Fewer than one column, or more than [`MAX_COLUMNS`].
    Columns,
    /// A first row number past [`MAX_FIRST_ROW`].
    FirstRow,
    /// A corner, gap or width that is not a usable number.
    Numbers,
    /// The rows come out under [`MIN_FIELD_SIDE`] high.
    RowsTooShort,
    /// A column comes out under [`MIN_FIELD_SIDE`] wide.
    ColumnTooNarrow,
    /// A cell's name has a period, which would make it a child of another field.
    Period(String),
    /// Two cells would have this name.
    Twice(String),
    /// The form already has a field of this name.
    Taken(String),
    /// The field a grid would copy is not a text field or a check box with one export value.
    Uncopyable(String),
}

const ROWS: &str = "a table has 1 to {max} rows";
const COLUMNS: &str = "a table has 1 to {max} columns";
const FIRST_ROW: &str = "the first row number can be at most {max}";
const NUMBERS: &str = "the area, the spacing and the column widths must be numbers, the spacing 0 or more and each width more than 0";
const ROWS_TOO_SHORT: &str = "the rows are too short: make the area taller, or use fewer rows or less row spacing";
const COLUMN_TOO_NARROW: &str =
    "a column is too narrow: make the area wider, give the column more of it, or use fewer columns or less column spacing";
const PERIOD: &str = "field names can't contain a period: {name}";
const TWICE: &str = "two cells would both be named {name}";
const TAKEN: &str = "a field named {name} already exists";
const UNCOPYABLE: &str = "{name} can't be copied into a grid: only text fields and check boxes with one export value can";

/// Every sentence a [`TableError`] says, in English with its holes still in it, for an interface
/// to translate; `wordings_are_said` keeps the list in step with the errors.
pub const WORDINGS: &[&str] = &[ROWS, COLUMNS, FIRST_ROW, NUMBERS, ROWS_TOO_SHORT, COLUMN_TOO_NARROW, PERIOD, TWICE, TAKEN, UNCOPYABLE];

/// How an interface says one of our wordings in its own language, holes and all: given the English
/// in [`WORDINGS`], the same wording in that language. [`in_english`] keeps the English.
pub type Words<'a> = &'a dyn Fn(&str) -> String;

/// The [`Words`] that translate nothing: the wording as it is written here.
pub fn in_english(wording: &str) -> String {
    wording.to_owned()
}

impl TableError {
    /// This error as one sentence, said in the language `words` translates into. The wording is
    /// translated and the numbers and names go in afterwards, in a single pass, so a name with
    /// braces in it is never read as a hole. With [`in_english`] this is the error's `Display`.
    pub fn said(&self, words: Words) -> String {
        let limit = |wording: &str, max: usize| say(&words(wording), &[("{max}", max.to_string())]);
        // A name goes in quoted, as `add_field` quotes it.
        let named = |wording: &str, name: &str| say(&words(wording), &[("{name}", format!("{name:?}"))]);
        match self {
            TableError::Rows => limit(ROWS, MAX_ROWS),
            TableError::Columns => limit(COLUMNS, MAX_COLUMNS),
            TableError::FirstRow => limit(FIRST_ROW, MAX_FIRST_ROW),
            TableError::Numbers => words(NUMBERS),
            TableError::RowsTooShort => words(ROWS_TOO_SHORT),
            TableError::ColumnTooNarrow => words(COLUMN_TOO_NARROW),
            TableError::Period(name) => named(PERIOD, name),
            TableError::Twice(name) => named(TWICE, name),
            TableError::Taken(name) => named(TAKEN, name),
            TableError::Uncopyable(name) => named(UNCOPYABLE, name),
        }
    }
}

impl fmt::Display for TableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.said(&in_english))
    }
}

impl std::error::Error for TableError {}

/// A wording with its holes filled. A hole is a name in braces, such as `{max}`; what is not in
/// `values` is left as it is written.
fn say(wording: &str, values: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(wording.len() + 8);
    let mut rest = wording;
    while let Some(open) = rest.find('{') {
        let (before, from_brace) = rest.split_at(open);
        out.push_str(before);
        // `find` counts from the brace and `}` is one byte, so this is a char boundary.
        let Some(close) = from_brace.find('}') else {
            out.push_str(from_brace);
            return out;
        };
        let Some(hole) = from_brace.get(..=close) else { return out + from_brace };
        match values.iter().find(|(name, _)| *name == hole) {
            Some((_, value)) => out.push_str(value),
            None => out.push_str(hole),
        }
        rest = from_brace.get(close + 1..).unwrap_or_default();
    }
    out.push_str(rest);
    out
}


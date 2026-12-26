//! Acrobat form formatting, validation and calculation without a JavaScript engine.
//!
//! Real forms carry these as JavaScript calls to the AF functions that Acrobat's JavaScript API
//! reference documents (`AFNumber_Format`, `AFPercent_Format`, `AFDate_FormatEx`,
//! `AFTime_Format`, `AFSpecial_Format`, `AFSpecial_KeystrokeEx`, `AFRange_Validate`,
//! `AFSimple_Calculate`, and simplified field notation). Acrobat itself writes exactly these
//! calls from the Format, Validate and Calculate tabs. This module recognises them, runs them
//! natively (format for display, keystroke check on commit, validation, calculation), and
//! writes them back when a form is authored. Other scripts are kept untouched and reported as
//! unsupported; they need the JavaScript engine (M6.4).

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::ops::Range;

mod calc;
mod format;
mod script;

#[cfg(test)]
use calc::{Notation, eval_notation, notation_name, notation_tokens, unique};
pub use calc::{calculate, calculation_reads, notation_js, reads_built_names, rename_in_calculation};
use format::parse_date_split;
pub use format::{
    DATE_PRESETS, DateNames, DateTime, ENGLISH_DATE_NAMES, TIME_PRESETS, date_names, format_date, format_date_in, format_value, format_value_in,
    js_number, keystroke, make_number, parse_date, set_date_names, validate,
};
use script::{Arg, call};
pub use script::{NOTATION_NOT_STORABLE, calculate_js, format_js, notation_storable, parse_calculate, parse_format, parse_validate, validate_js};

/// The Format tab.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Format {
    #[default]
    None,
    /// `AFNumber_Format(dec, sepStyle, negStyle, currStyle, strCurrency, bCurrencyPrepend)`.
    Number { decimals: u8, sep: u8, neg: u8, currency: String, prepend: bool },
    /// `AFPercent_Format(dec, sepStyle)`.
    Percent { decimals: u8, sep: u8 },
    /// `AFDate_FormatEx(cFormat)`.
    Date(String),
    /// `AFTime_FormatEx(cFormat)`.
    Time(String),
    /// `AFSpecial_Format(n)`: 0 zip, 1 zip+4, 2 phone, 3 SSN.
    Special(u8),
    /// `AFSpecial_KeystrokeEx(cMask)`: 9 digit, A letter, O letter or digit, X any.
    Mask(String),
}

/// The Validate tab.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Validate {
    #[default]
    None,
    /// `AFRange_Validate(bGreater, nGreater, bLess, nLess)`.
    Range { min: Option<f64>, max: Option<f64> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalcOp {
    Sum,
    Product,
    Average,
    Minimum,
    Maximum,
}

impl CalcOp {
    pub fn code(self) -> &'static str {
        match self {
            CalcOp::Sum => "SUM",
            CalcOp::Product => "PRD",
            CalcOp::Average => "AVG",
            CalcOp::Minimum => "MIN",
            CalcOp::Maximum => "MAX",
        }
    }

    /// How the operation is named in a list of them (`sum (+)`, `average`).
    pub fn label(self) -> &'static str {
        match self {
            CalcOp::Sum => "sum (+)",
            CalcOp::Product => "product (x)",
            CalcOp::Average => "average",
            CalcOp::Minimum => "minimum",
            CalcOp::Maximum => "maximum",
        }
    }

    pub const ALL: [CalcOp; 5] = [CalcOp::Sum, CalcOp::Product, CalcOp::Average, CalcOp::Minimum, CalcOp::Maximum];
}

/// The Calculate tab.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Calculate {
    #[default]
    None,
    /// `AFSimple_Calculate("SUM", new Array("a", "b"))`.
    Simple { op: CalcOp, fields: Vec<String> },
    /// Simplified field notation, e.g. `Price * Quantity`.
    Notation(String),
    /// A custom calculation script, written as given (Field Properties ▸ Calculate ▸ Custom
    /// calculation script). Reading a field never gives this: a script that isn't one of the
    /// forms above stays in [`Actions::unsupported`] and [`Scripts::calculate`], where the
    /// JavaScript engine runs it. Authoring writes it back byte for byte; a blank one writes no
    /// script.
    Custom(String),
}

/// A field's recognised scripts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Actions {
    pub format: Format,
    pub validate: Validate,
    pub calculate: Calculate,
    /// Events whose script isn't one of the AF calls (they need the JavaScript engine).
    pub unsupported: Vec<&'static str>,
    /// Those scripts' JavaScript, run through [`crate::Scripts`].
    pub scripts: Scripts,
    /// A date field PdfCraft laid out for an XFA form (`/PCXfaDate true`): text its format doesn't
    /// read is kept and shown as typed rather than refused, as an XFA form keeps it.
    pub xfa_date: bool,
    /// Such a field's edit pattern (its `AFDate_KeystrokeEx`) when it differs from the display
    /// pattern [`Actions::format`] names: the value is typed and kept in this one, and shown in
    /// that one.
    pub edit_date: Option<String>,
    /// XFA time edit picture when it differs from the display picture.
    pub edit_time: Option<String>,
}

/// Field scripts that aren't AF calls, by event.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scripts {
    pub format: Option<String>,
    pub keystroke: Option<String>,
    pub validate: Option<String>,
    pub calculate: Option<String>,
}

/// The century split of a two-digit year in an XFA picture clause (XFA 3.3, Picture Clause
/// Reference): `00` to `29` are 2000 to 2029 and `30` to `99` are 1930 to 1999.
const XFA_CENTURY_SPLIT: i32 = 30;

impl Actions {
    /// Whether the field has no format, validation or calculation PdfCraft recognises.
    pub fn is_empty(&self) -> bool {
        self.format == Format::None && self.validate == Validate::None && self.calculate == Calculate::None
    }

    /// The Keystroke event on commit ([`keystroke`]); an XFA date field checks the text against its
    /// edit pattern and keeps what that doesn't read, as typed.
    pub fn keystroke(&self, field: &str, value: &str) -> Result<String, String> {
        if let Format::Time(fmt) = &self.format
            && self.xfa_date
            && generated_time_format(fmt)
            && !value.trim().is_empty()
        {
            // Save and display must agree on what is a time. The generic parser can trim text
            // that the XFA data parser leaves as entered.
            return Ok(if self.parse_xfa_time(value, fmt).is_some() { value.trim().to_string() } else { value.to_string() });
        }
        let edit = self.edit_pattern().map(|p| Format::Date(p.to_string()));
        match keystroke(edit.as_ref().unwrap_or(&self.format), field, value) {
            Err(_) if self.xfa_date => Ok(value.to_string()),
            checked => checked,
        }
    }

    /// What the Format event shows for `value` ([`format_value`]). An XFA date field shows a date
    /// only for a value that is one, in its edit pattern (written in the display pattern, a
    /// two-digit year read as XFA reads it, [`XFA_CENTURY_SPLIT`]) or as an ISO date (`2026-10-18`
    /// or `20261018`); anything else, which its format would read loosely, shows as typed.
    pub fn format_value(&self, value: &str) -> String {
        self.format_value_in(value, &date_names())
    }

    /// [`Self::format_value`] with month and weekday names from `names`.
    pub fn format_value_in(&self, value: &str, names: &DateNames) -> String {
        match (&self.format, self.edit_pattern()) {
            (Format::Date(fmt), Some(edit)) => {
                let t = value.trim();
                match parse_date_split(t, edit, XFA_CENTURY_SPLIT).filter(|dt| format_date(*dt, edit).eq_ignore_ascii_case(t)) {
                    // Typed as it shows: kept as it is, its case too.
                    Some(_) if edit == fmt => value.to_string(),
                    Some(dt) => format_date_in(dt, fmt, names),
                    None => iso_date(t).map_or_else(|| value.to_string(), |dt| format_date_in(dt, fmt, names)),
                }
            }
            // An XFA time field shows its meridiem as its picture's `A` does, in upper case (#8411 review).
            (Format::Time(fmt), _) if self.xfa_date => {
                // Normal XFA widgets use formats produced by the XFA picture converter. Use
                // the same bounded parser as XFA data saving, so the appearance never invents
                // a time that the saved data will keep as unrecognized text.
                let parsed = if generated_time_format(fmt) {
                    self.parse_xfa_time(value, fmt).and_then(|canonical| parse_date(&canonical, "HH:MM:ss"))
                } else {
                    // Externally marked widgets can carry custom alphabetic formats; preserve
                    // their pre-existing behavior instead of reinterpreting their literals.
                    parse_date(value, fmt)
                };
                parsed.map_or_else(|| value.to_string(), |dt| format::format_date_meridiem(dt, fmt, names, ["AM", "PM"]))
            }
            (f, _) => format_value_in(f, value, names),
        }
    }

    fn parse_xfa_time(&self, value: &str, fmt: &str) -> Option<String> {
        let typed = self.edit_time.as_deref().unwrap_or(fmt);
        pdfcraft_model::time_picture::pattern_to_canonical(value, typed).or_else(|| pdfcraft_model::time_picture::pattern_to_canonical(value, fmt))
    }

    /// An XFA date field's edit pattern: [`Actions::edit_date`], else its display pattern.
    fn edit_pattern(&self) -> Option<&str> {
        match &self.format {
            Format::Date(fmt) if self.xfa_date => Some(self.edit_date.as_deref().unwrap_or(fmt)),
            _ => None,
        }
    }
}

// XFA's picture converter emits this subset; externally marked custom formats retain their
// existing generic parsing behavior, including alphabetic literals.
fn generated_time_format(fmt: &str) -> bool {
    fmt.chars().any(|c| matches!(c, 'H' | 'h')) && fmt.chars().all(|c| matches!(c, 'H' | 'h' | 'M' | 's' | 't' | ':' | '.' | ' ' | '-' | ','))
}

/// The pattern an `AFDate_KeystrokeEx("…")` keystroke script checks dates against.
pub fn parse_date_keystroke(js: &str) -> Option<String> {
    call(js, "AFDate_KeystrokeEx")?.first().and_then(Arg::string)
}

/// The pattern an `AFTime_KeystrokeEx("…")` script checks times against.
pub fn parse_time_keystroke(js: &str) -> Option<String> {
    call(js, "AFTime_KeystrokeEx")?.first().and_then(Arg::string)
}

/// `text` as an ISO 8601 calendar date, `yyyy-mm-dd` or `yyyymmdd` (digits only, a real day).
fn iso_date(text: &str) -> Option<DateTime> {
    let b = text.as_bytes();
    let fmt = match b.len() {
        10 if b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() }) => "yyyy-mm-dd",
        8 if b.iter().all(u8::is_ascii_digit) => "yyyymmdd",
        _ => return None,
    };
    parse_date(text, fmt).filter(|dt| format_date(*dt, fmt) == text)
}


// ── push buttons ────────────────────────────────────────────────────────────────────────────

/// What clicking a push button does (its mouse-up action), as far as PdfCraft can run it
/// without a JavaScript engine.
#[derive(Clone, Debug, PartialEq)]
pub enum ButtonAction {
    /// Reset fields: the listed ones, or all but them (`exclude`), or all when empty.
    Reset {
        fields: Vec<String>,
        exclude: bool,
    },
    /// A named action: Print, NextPage, PrevPage, FirstPage, LastPage, …
    Named(String),
    Uri(String),
    /// Go to a page (0-based) in this document.
    GoTo(usize),
    /// A hide action (§12.6.4.11): hide the listed fields (and their kids), or show them when
    /// `hide` is false.
    ShowHide {
        fields: Vec<String>,
        hide: bool,
    },
    /// A set-layer-visibility action (`SetOCGState`, §12.6.4.13): each change in order, naming
    /// the layer by its optional content group (object number, generation). With `preserve_rb`,
    /// a layer turned on turns off the other layers of its radio-button groups.
    SetLayers {
        changes: Vec<(LayerOp, (u32, u16))>,
        preserve_rb: bool,
    },
    /// `app.alert("…")`.
    Alert(String),
    /// Submit the form to a URL (not sent: PdfCraft never posts form data on its own).
    Submit(String),
    /// `event.target.buttonImportIcon()`: choose an image for the button (an image field).
    ImportIcon,
    /// A script PdfCraft can't run yet.
    Script(String),
}

/// What a set-layer-visibility action does to a layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerOp {
    On,
    Off,
    Toggle,
}

/// Recognise the common one-line button scripts.
pub fn button_script(js: &str) -> ButtonAction {
    let t = js.trim();
    // Print takes an options object whose contents don't change what PdfCraft does.
    if t.starts_with("this.print(") || t.starts_with("print(") || t.contains(";this.print(") || t.contains("; this.print(") {
        return ButtonAction::Named("Print".into());
    }
    if let Some(args) = call(t, "this.resetForm").or_else(|| call(t, "resetForm")) {
        let fields = match args.first() {
            Some(Arg::List(l)) => l.iter().filter_map(Arg::string).collect(),
            Some(Arg::Str(s)) => vec![s.clone()],
            _ => Vec::new(),
        };
        return ButtonAction::Reset { fields, exclude: false };
    }
    if let Some(m) = call(t, "app.alert").and_then(|args| args.first().and_then(Arg::string)) {
        return ButtonAction::Alert(m);
    }
    if let Some(u) = call(t, "app.launchURL").and_then(|args| args.first().and_then(Arg::string)) {
        return ButtonAction::Uri(u);
    }
    let compact: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.trim_end_matches(';') == "event.target.buttonImportIcon()" {
        return ButtonAction::ImportIcon;
    }
    match compact.trim_end_matches(';') {
        "this.pageNum++" | "pageNum++" => ButtonAction::Named("NextPage".into()),
        "this.pageNum--" | "pageNum--" => ButtonAction::Named("PrevPage".into()),
        "this.pageNum=0" => ButtonAction::Named("FirstPage".into()),
        _ => ButtonAction::Script(t.to_string()),
    }
}





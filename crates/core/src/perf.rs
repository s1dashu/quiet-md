//! Launch marks for tools/perf (docs/performance/gate.md): with `QUIET_PERF_MARKS=<file>` every
//! [`mark`] and [`Span`] appends a line `mark <what> epoch=<ms since 1970> thread=<name>` (a span:
//! `span <what> epoch=<start> ms=<length> thread=<name>`) to that file, so a shipped build says
//! where its start-up went. tools/perf/launch/run.py lines them up with qperf's frames (its log
//! gives the process's exec time on the same clock). Unset, a mark is one load of a OnceLock.
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use web_time::{Instant, SystemTime, UNIX_EPOCH};

fn file() -> Option<&'static Mutex<std::fs::File>> {
    static FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var_os("QUIET_PERF_MARKS")?;
        std::fs::OpenOptions::new().create(true).append(true).open(path).ok().map(Mutex::new)
    }).as_ref()
}

/// Whether marks are being written: work done only to describe a mark can be skipped.
pub fn on() -> bool { file().is_some() }

fn epoch_ms() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0., |d| d.as_secs_f64() * 1e3) }

fn write(line: std::fmt::Arguments) {
    let Some(f) = file() else { return };
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("-").replace(' ', "_");
    if let Ok(mut f) = f.lock() { let _ = writeln!(f, "{line} thread={name}"); }
}

/// Something happened now: `what` is one word (dots for parts, `opening.guides`).
pub fn mark(what: &str) { if on() { write(format_args!("mark {what} epoch={:.3}", epoch_ms())) } }

/// A mark with a count after it (`listed n=15000`).
pub fn mark_n(what: &str, n: usize) { if on() { write(format_args!("mark {what} epoch={:.3} n={n}", epoch_ms())) } }

/// How long something took, written when it ends (dropped): `let _s = perf::span("prefs");`.
pub struct Span { what: &'static str, epoch: f64, start: Option<Instant> }

pub fn span(what: &'static str) -> Span {
    if on() { Span { what, epoch: epoch_ms(), start: Some(Instant::now()) } } else { Span { what, epoch: 0., start: None } }
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some(start) = self.start { write(format_args!("span {} epoch={:.3} ms={:.3}", self.what, self.epoch, start.elapsed().as_secs_f64() * 1e3)) }
    }
}

/// `f` timed as a [`span`].
pub fn timed<T>(what: &'static str, f: impl FnOnce() -> T) -> T { let _s = span(what); f() }

/// A [`mark`] only the first time `what` comes by (the first frame, the first document drawn).
pub fn first(what: &'static str) {
    static SEEN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    if !on() { return }
    if let Ok(mut seen) = SEEN.lock() { if seen.contains(&what) { return } seen.push(what); }
    mark(what)
}

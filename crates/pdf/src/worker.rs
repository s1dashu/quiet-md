//! The same calls as `Document`, run in a child process (`quiet-pdf-worker`, src/bin/worker.rs) so a
//! hostile file can cost neither the app's memory nor its life. The child caps its own heap (an
//! allocator that refuses past `memory`; the refusal aborts it) and the parent gives every call a
//! deadline and kills the child past it. A dead child is started again, and the file reopened, on
//! the next call, so one bad page doesn't take the document with it. Cancelling a call sends the
//! child a message its reader thread passes to the running call (`Cancel`), so cancelling is cheap.
//!
//! Wire format, both ways: a frame is a little-endian u32 length and that many bytes of JSON, then
//! a u32 length and that many raw bytes (the file going in, the pixels coming out, else empty).

use crate::edit::{About, Contents, Edit, Field, Mark, Session};
use crate::{Annotation, Bitmap, Bytes, Cancel, Document, Edited, Error, Fonts, Limits, Link, Options, OutlineItem, PageInfo, Reader, Rect, RenderRequest, TextPage};
use serde::{Deserialize, Serialize};
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The argument the worker binary is started with.
pub const ARG: &str = "--quiet-pdf-worker";

/// Any binary can be the worker: install `Capped` as its global allocator and, first thing in
/// `main`, hand over when started with `ARG`:
///
/// ```ignore
/// #[global_allocator]
/// static ALLOC: quiet_pdf::worker::Capped<big_alloc::Alloc> = quiet_pdf::worker::Capped(big_alloc::Alloc);
/// fn main() {
///     if std::env::args().nth(1).as_deref() == Some(quiet_pdf::worker::ARG) { return quiet_pdf::worker::main(fonts) }
///     …
/// }
/// ```
///
/// Without the argument nothing is capped: the allocator only counts.
pub fn main(fonts: Fonts) {
    let cap = std::env::var("QUIET_PDF_WORKER_MEMORY").ok().and_then(|v| v.parse().ok()).unwrap_or(1usize << 30);
    CAP.store(cap, Ordering::Relaxed);
    quiet();
    serve(fonts);
}

/// A crash in the worker shows no dialog and leaves no report: the parent tells the caller.
fn quiet() {
    // The cap ends in abort(): leave at once instead, without a crash report (after PR 890).
    #[cfg(unix)]
    {
        unsafe extern "C" { fn signal(sig: i32, handler: usize) -> usize; fn _exit(code: i32) -> !; }
        extern "C" fn leave(_: i32) { unsafe { _exit(3) } }
        const SIGABRT: i32 = 6;
        unsafe { signal(SIGABRT, leave as extern "C" fn(i32) as usize); }
    }
    #[cfg(windows)]
    {
        // SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX (after PR 890 by vinhnt21).
        unsafe extern "system" { fn SetErrorMode(mode: u32) -> u32; }
        unsafe { SetErrorMode(0x0001 | 0x0002 | 0x8000); }
    }
}

static USED: AtomicUsize = AtomicUsize::new(0);
static CAP: AtomicUsize = AtomicUsize::new(usize::MAX);

/// The worker's allocator: counts every allocation and, in a worker (`main`), refuses past the cap
/// (QUIET_PDF_WORKER_MEMORY bytes, 1 GiB when unset), which aborts the process; the parent reports
/// `Error::OutOfMemory` and starts another. Everything allocated is counted, not just big blocks,
/// so a file can't get past it in small pieces.
///
/// The memory itself comes from `A`, which should give big blocks back to the system when they are
/// freed (the app's `big_alloc`): macOS's own allocator keeps them, and the process grew to 1.4 GB
/// with under 1 GiB in use.
pub struct Capped<A = System>(pub A);

/// From here up a block that grows is counted twice while it does: the old and the new are both
/// there until the copy is done.
const MOVES: usize = 1 << 20;

fn take(n: usize) -> bool {
    let before = USED.fetch_add(n, Ordering::Relaxed);
    if before.saturating_add(n) <= CAP.load(Ordering::Relaxed) { return true }
    USED.fetch_sub(n, Ordering::Relaxed);
    // Unbuffered and allocation-free, so it can't recurse; the parent looks for this line.
    let _ = std::io::stderr().write_all(b"quiet-pdf-worker: memory cap\n");
    false
}
fn give(n: usize) { USED.fetch_sub(n, Ordering::Relaxed); }

// SAFETY: forwards to `A`; only counts, and refuses past the cap.
unsafe impl<A: GlobalAlloc> GlobalAlloc for Capped<A> {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if !take(l.size()) { return std::ptr::null_mut() }
        let p = unsafe { self.0.alloc(l) };
        if p.is_null() { give(l.size()) }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if !take(l.size()) { return std::ptr::null_mut() }
        let p = unsafe { self.0.alloc_zeroed(l) };
        if p.is_null() { give(l.size()) }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { self.0.dealloc(p, l) }
        give(l.size());
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let (more, after) = if new >= MOVES { (new, l.size()) } else { (new.saturating_sub(l.size()), l.size().saturating_sub(new)) };
        if more > 0 && !take(more) { return std::ptr::null_mut() }
        let q = unsafe { self.0.realloc(p, l, new) };
        give(if q.is_null() { more } else { after });
        q
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    /// The file comes as the frame's bytes.
    Open { password: Option<String>, limits: Limits },
    Render(RenderRequest),
    Text(usize),
    Outline,
    Links(usize),
    Annotations(usize),
    /// A picture or a file it speaks of comes as the frame's bytes.
    Edit(Edit),
    /// The page as the change would leave it, which isn't made.
    Trial(Edit, RenderRequest),
    /// The first bitmap's pixels, then the second's (`Reader::lift`).
    Lift(Edit, RenderRequest),
    /// Undo (true) or redo.
    Step(bool),
    Marks,
    Fields,
    About,
    Contents(usize),
    Extract(Vec<usize>),
    Copy(usize, Vec<crate::clip::Thing>),
    Attached((usize, usize)),
    /// Cancels call `id` if it is still running; no reply.
    Cancel(u64),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    /// The pages, and whether the file was rebuilt (`Reader::repaired`).
    Opened(Vec<PageInfo>, bool),
    /// The pixels come as the frame's bytes.
    Rendered(Bitmap),
    /// As `Rendered`, and where the words are (`Reader::trial`).
    Tried(Bitmap, Option<Rect>),
    Text(TextPage),
    Outline(Vec<OutlineItem>),
    Links(Vec<Link>),
    Annotations(Vec<Annotation>),
    /// After an edit: the file's first `keep` bytes are the opened file's, the rest comes as the
    /// frame's bytes; and the password it opens with from now on.
    Edited { done: Edited, keep: usize, password: Option<String> },
    /// Nothing to undo or redo.
    Nothing,
    Marks(Vec<Mark>),
    Fields(Vec<Field>),
    About(Box<About>),
    Contents(Contents),
    /// The new file comes as the frame's bytes.
    Extracted,
    /// As `Extracted`, a file by this name.
    Attached(String),
    Failed(Error),
}

pub fn write_frame(w: &mut impl Write, id: u64, json: &impl Serialize, bytes: &[u8]) -> std::io::Result<()> { write_parts(w, id, json, &[bytes]) }

fn write_parts(w: &mut impl Write, id: u64, json: &impl Serialize, parts: &[&[u8]]) -> std::io::Result<()> {
    let j = serde_json::to_vec(&(id, json)).map_err(std::io::Error::other)?;
    w.write_all(&(j.len() as u32).to_le_bytes())?;
    w.write_all(&j)?;
    let len = u32::try_from(parts.iter().map(|p| p.len()).sum::<usize>()).map_err(std::io::Error::other)?;
    w.write_all(&len.to_le_bytes())?;
    for p in parts { w.write_all(p)? }
    w.flush()
}

pub fn read_frame<T: for<'de> Deserialize<'de>>(r: &mut impl Read) -> std::io::Result<(u64, T, Vec<u8>)> {
    let mut len = [0u8; 4];
    let mut chunk = |r: &mut dyn Read| -> std::io::Result<Vec<u8>> {
        r.read_exact(&mut len)?;
        let mut v = vec![0; u32::from_le_bytes(len) as usize];
        r.read_exact(&mut v)?;
        Ok(v)
    };
    let j = chunk(r)?;
    let b = chunk(r)?;
    let (id, t) = serde_json::from_slice(&j).map_err(std::io::Error::other)?;
    Ok((id, t, b))
}

/// The child's side: reads requests from stdin, answers on stdout, until stdin closes. Requests run
/// one at a time on a thread with a large stack (deeply nested forms recurse); a reader thread keeps
/// listening for `Cancel` meanwhile.
pub fn serve(fonts: Fonts) {
    let (tx, rx) = channel::<(u64, Request, Vec<u8>)>();
    let current: Arc<Mutex<(u64, Cancel)>> = Arc::new(Mutex::new((0, Cancel::new())));
    let cur = current.clone();
    std::thread::spawn(move || {
        let mut input = BufReader::new(std::io::stdin().lock());
        while let Ok((id, req, bytes)) = read_frame::<Request>(&mut input) {
            if let Request::Cancel(which) = req {
                let c = cur.lock().unwrap_or_else(|e| e.into_inner());
                if c.0 == which { c.1.cancel() }
                continue;
            }
            if tx.send((id, req, bytes)).is_err() { break }
        }
    });
    let work = std::thread::Builder::new().stack_size(256 << 20).spawn(move || {
        let mut out = BufWriter::new(std::io::stdout().lock());
        let mut doc: Option<Document> = None;
        let mut session: Option<Session> = None;
        let mut options = Options::default();
        let mut pass: Option<String> = None;
        for (id, req, bytes) in rx {
            let cancel = Cancel::new();
            *current.lock().unwrap_or_else(|e| e.into_inner()) = (id, cancel.clone());
            let need = |d: &Option<Document>| d.as_ref().ok_or_else(|| Error::Worker("no file open".into())).map(|_| ());
            let (reply, pixels) = match req {
                Request::Open { password, limits } => { options = Options { limits, fonts: fonts.clone() }; match Document::open_in(bytes, password.as_deref(), &options, true) {
                    Ok(d) => { (session, pass) = (None, password); let p = d.pages().to_vec(); let r = d.repaired(); doc = Some(d); (Reply::Opened(p, r), Vec::new()) }
                    Err(e) => (Reply::Failed(e), Vec::new()),
                } }
                req @ (Request::Edit(_) | Request::Trial(..) | Request::Lift(..) | Request::Step(_) | Request::Marks | Request::Fields | Request::About | Request::Contents(_) | Request::Extract(_) | Request::Copy(..) | Request::Attached(_)) => match changed(&mut doc, &mut session, pass.as_deref(), &options, req, bytes) {
                    Ok(r) => r,
                    Err(e) => (Reply::Failed(e), Vec::new()),
                },
                req => match need(&doc).map(|_| doc.as_ref().unwrap_or_else(|| unreachable!())) {
                    Err(e) => (Reply::Failed(e), Vec::new()),
                    Ok(d) => match req {
                        Request::Render(r) => match d.render(&r, Some(&cancel)) {
                            Ok(mut b) => { let px = std::mem::take(&mut b.rgba); (Reply::Rendered(b), px) }
                            Err(e) => (Reply::Failed(e), Vec::new()),
                        },
                        Request::Text(p) => (d.text(p).map_or_else(Reply::Failed, Reply::Text), Vec::new()),
                        Request::Outline => (d.outline().map_or_else(Reply::Failed, Reply::Outline), Vec::new()),
                        Request::Links(p) => (d.links(p).map_or_else(Reply::Failed, Reply::Links), Vec::new()),
                        Request::Annotations(p) => (d.annotations(p).map_or_else(Reply::Failed, Reply::Annotations), Vec::new()),
                        _ => (Reply::Failed(Error::Worker("unexpected request".into())), Vec::new()),
                    },
                },
            };
            if write_frame(&mut out, id, &reply, &pixels).is_err() { break }
        }
    });
    if let Ok(w) = work { let _ = w.join(); }
}

/// The calls that need the file as it can be written (`edit::Session`), opened on the first of them.
fn changed(doc: &mut Option<Document>, session: &mut Option<Session>, password: Option<&str>, options: &Options, req: Request, with: Vec<u8>) -> Result<(Reply, Vec<u8>), Error> {
    let d = doc.as_mut().ok_or_else(|| Error::Worker("no file open".into()))?;
    if session.is_none() {
        let mut new = Session::open(d.data.clone(), password)?;
        new.rebuilt = d.repaired();
        *session = Some(new);
    }
    let s = session.as_mut().unwrap_or_else(|| unreachable!());
    let back = match req {
        Request::Marks => return Ok((Reply::Marks(s.marks(&d.geometry)), Vec::new())),
        Request::Fields => return Ok((Reply::Fields(s.fields(&d.geometry)), Vec::new())),
        Request::About => return Ok((Reply::About(Box::new(s.about())), Vec::new())),
        Request::Contents(page) => return Ok((Reply::Contents(s.contents(page, &d.geometry)?), Vec::new())),
        Request::Copy(page, things) => return Ok((Reply::Extracted, s.copy(page, &things, &d.geometry)?)),
        Request::Extract(pages) => return Ok((Reply::Extracted, s.extract(&pages)?)),
        Request::Attached(at) => { let (name, b) = s.attached(at)?; return Ok((Reply::Attached(name), b)) }
        Request::Trial(e, r) => {
            let (file, at) = s.tried(&e, with, &d.geometry)?;
            let mut b = Document::open_in(file, s.password(), options, true)?.render(&r, None)?;
            let px = std::mem::take(&mut b.rgba);
            return Ok((Reply::Tried(b, at), px))
        }
        Request::Lift(e, r) => {
            let other = Document::open_in(s.tried(&e, with, &d.geometry)?.0, s.password(), options, true)?;
            // something to be put on the page: that is it with, this is it without
            let (mut own, under) = if matches!(e, Edit::Add { .. }) { other.lifted_off(d, &r)? } else { d.lifted_off(&other, &r)? };
            let px = [std::mem::take(&mut own.rgba), under.rgba].concat();
            return Ok((Reply::Rendered(own), px))
        }
        Request::Step(back) => Some(back),
        _ => None,
    };
    // looked for by the words around them, which the reader has
    let with = match &req {
        Request::Edit(Edit::FindFields(pages)) => serde_json::to_vec(&pages.iter().map(|p| Ok(crate::edit::words(&d.text(*p)?))).collect::<Result<Vec<_>, Error>>()?).map_err(|e| Error::Engine(e.to_string()))?,
        _ => with,
    };
    let touched = match (&req, back) {
        (_, Some(back)) => match s.step(back) { Some(t) => t, None => return Ok((Reply::Nothing, Vec::new())) },
        (Request::Edit(e), _) => s.apply(e, with, &d.geometry)?,
        _ => return Err(Error::Worker("unexpected request".into())),
    };
    let opened = s.write().and_then(|(file, keep)| {
        let tail = file[keep..].to_vec();
        Document::open_in(file, s.password(), options, true).map(|n| (n, keep, tail))
    });
    let (new, keep, tail) = match opened {
        Ok(n) => n,
        // What was written can't be drawn: as if it had never been asked for.
        Err(e) => { if back.is_none() { s.forget() } return Err(Error::Refused(format!("the changed file doesn't open: {e}"))) }
    };
    let (undo, redo) = s.depth();
    let done = Edited { touched, pages: new.pages.to_vec(), undo, redo, pictured: std::mem::take(&mut s.pictured) };
    let password = s.password().map(str::to_string);
    *d = new;
    Ok((Reply::Edited { done, keep, password }, tail))
}

/// Two bitmaps of a size that came as one.
fn two(r: (Reply, Vec<u8>)) -> Result<(Bitmap, Bitmap), Error> {
    let (Reply::Rendered(b), mut px) = r else { return Err(Error::Worker("unexpected reply".into())) };
    let half = b.width as usize * b.height as usize * 4;
    if px.len() != half * 2 { return Err(Error::Worker("short pixels".into())) }
    let under = px.split_off(half);
    Ok((Bitmap { rgba: px, ..b.clone() }, Bitmap { rgba: under, ..b }))
}

/// The file read and changed in this process: where no other can be started, and in tests. Slower to
/// give up on a hostile file than a worker is, and no safer than `Document`.
pub struct Local { state: Mutex<(Option<Document>, Option<Session>)>, file: Mutex<(Bytes, Option<String>)>, options: Options, repaired: bool }

impl Local {
    pub fn open(file: Vec<u8>, password: Option<&str>, options: Options) -> Result<Local, Error> {
        let doc = Document::open(file.clone(), password, &options)?;
        let repaired = doc.repaired();
        let file = Bytes { keep: file.len(), base: Arc::new(file), tail: Default::default() };
        Ok(Local { state: Mutex::new((Some(doc), None)), file: Mutex::new((file, password.map(str::to_string))), options, repaired })
    }
    fn on<T>(&self, f: impl FnOnce(&Document) -> Result<T, Error>) -> Result<T, Error> {
        f(self.state.lock().unwrap_or_else(|e| e.into_inner()).0.as_ref().ok_or_else(|| Error::Worker("no file open".into()))?)
    }
    fn ask(&self, req: Request, with: &[u8]) -> Result<(Reply, Vec<u8>), Error> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut f = self.file.lock().unwrap_or_else(|e| e.into_inner());
        let (doc, session) = &mut *s;
        let (reply, tail) = changed(doc, session, f.1.as_deref(), &self.options, req, with.to_vec())?;
        if let Reply::Edited { keep, password, .. } = &reply {
            f.0 = Bytes { base: f.0.base.clone(), keep: *keep, tail: Arc::new(tail) };
            f.1 = password.clone();
            return Ok((reply, Vec::new()))
        }
        Ok((reply, tail))
    }
    fn edited(&self, req: Request, with: &[u8]) -> Result<Option<Edited>, Error> {
        match self.ask(req, with)?.0 { Reply::Edited { done, .. } => Ok(Some(done)), _ => Ok(None) }
    }
}

impl Reader for Local {
    fn pages(&self) -> Arc<[PageInfo]> { self.on(|d| Ok(d.pages())).unwrap_or_else(|_| [].into()) }
    fn render(&self, req: &RenderRequest, cancel: Option<&Cancel>) -> Result<Bitmap, Error> { self.on(|d| d.render(req, cancel)) }
    fn text(&self, page: usize) -> Result<TextPage, Error> { self.on(|d| d.text(page)) }
    fn outline(&self) -> Result<Vec<OutlineItem>, Error> { self.on(|d| d.outline()) }
    fn links(&self, page: usize) -> Result<Vec<Link>, Error> { self.on(|d| d.links(page)) }
    fn annotations(&self, page: usize) -> Result<Vec<Annotation>, Error> { self.on(|d| d.annotations(page)) }
    fn isolated(&self) -> bool { false }
    fn repaired(&self) -> bool { self.repaired }
    fn edit(&self, edit: &Edit, with: &[u8]) -> Result<Edited, Error> { self.edited(Request::Edit(edit.clone()), with)?.ok_or_else(|| Error::Worker("unexpected reply".into())) }
    fn trial(&self, edit: &Edit, with: &[u8], req: &RenderRequest) -> Result<(Bitmap, Option<Rect>), Error> {
        match self.ask(Request::Trial(edit.clone(), req.clone()), with)? { (Reply::Tried(b, at), px) => Ok((Bitmap { rgba: px, ..b }, at)), _ => Err(Error::Worker("unexpected reply".into())) }
    }
    fn lift(&self, remove: &Edit, req: &RenderRequest) -> Result<(Bitmap, Bitmap), Error> { two(self.ask(Request::Lift(remove.clone(), req.clone()), &[])?) }
    fn step(&self, back: bool) -> Result<Option<Edited>, Error> { self.edited(Request::Step(back), &[]) }
    fn marks(&self) -> Result<Vec<Mark>, Error> { match self.ask(Request::Marks, &[])?.0 { Reply::Marks(m) => Ok(m), _ => Ok(Vec::new()) } }
    fn fields(&self) -> Result<Vec<Field>, Error> { match self.ask(Request::Fields, &[])?.0 { Reply::Fields(f) => Ok(f), _ => Ok(Vec::new()) } }
    fn about(&self) -> Result<About, Error> { match self.ask(Request::About, &[])?.0 { Reply::About(a) => Ok(*a), _ => Ok(About::default()) } }
    fn contents(&self, page: usize) -> Result<Contents, Error> { match self.ask(Request::Contents(page), &[])?.0 { Reply::Contents(c) => Ok(c), _ => Ok(Contents::default()) } }
    fn attached(&self, at: (usize, usize)) -> Result<(String, Vec<u8>), Error> { match self.ask(Request::Attached(at), &[])? { (Reply::Attached(n), b) => Ok((n, b)), _ => Err(Error::Worker("unexpected reply".into())) } }
    fn copy(&self, page: usize, things: &[crate::clip::Thing]) -> Result<Vec<u8>, Error> { Ok(self.ask(Request::Copy(page, things.to_vec()), &[])?.1) }
    fn extract(&self, pages: &[usize]) -> Result<Vec<u8>, Error> { Ok(self.ask(Request::Extract(pages.to_vec()), &[])?.1) }
    fn bytes(&self) -> Option<Bytes> { Some(self.file.lock().unwrap_or_else(|e| e.into_inner()).0.clone()) }
}

/// The worker process's limits.
#[derive(Clone, Debug)]
pub struct WorkerLimits {
    /// The child's heap cap.
    pub memory: u64,
    /// How long a call may take before the child is killed (rendering stops itself sooner, at
    /// `Limits::time`; this is for what it can't see).
    pub deadline: Duration,
}

impl Default for WorkerLimits {
    fn default() -> Self { WorkerLimits { memory: 1 << 30, deadline: Duration::from_secs(20) } }
}

struct Live {
    child: Child,
    input: ChildStdin,
    replies: Receiver<std::io::Result<(u64, Reply, Vec<u8>)>>,
    /// Set by the stderr reader when the child says it ran out of memory.
    oom: Arc<Mutex<bool>>,
}

/// A PDF open in a worker process. Calls are answered one at a time.
pub struct Client {
    exe: PathBuf,
    /// The file as it is now, and what it opens with: a worker that died is given them again.
    file: Mutex<(Bytes, Option<String>)>,
    limits: Limits,
    worker: WorkerLimits,
    pages: Mutex<Arc<[PageInfo]>>,
    repaired: bool,
    live: Mutex<(Option<Live>, u64)>,
}

impl Client {
    /// Opens `file` in a worker started from `exe` (the `quiet-pdf-worker` binary, or any binary
    /// that calls `serve` when started with `ARG`).
    pub fn open(exe: impl Into<PathBuf>, file: Vec<u8>, password: Option<&str>, limits: Limits, worker: WorkerLimits) -> Result<Client, Error> {
        let mut c = Client { exe: exe.into(), file: Mutex::new((Bytes { keep: file.len(), base: Arc::new(file), tail: Default::default() }, password.map(str::to_string))), limits, worker, pages: Mutex::new([].into()), repaired: false, live: Mutex::new((None, 0)) };
        let (p, r) = match c.call(|_| Request::Outline, &[], None, true)? {
            (Reply::Opened(p, r), _) => (p, r),
            _ => return Err(Error::Worker("unexpected reply".into())),
        };
        (c.pages, c.repaired) = (Mutex::new(p.into()), r);
        Ok(c)
    }

    /// Ends the worker, as a file too much for it would.
    #[doc(hidden)]
    pub fn kill(&self) { if let Some(w) = &mut self.live.lock().unwrap_or_else(|e| e.into_inner()).0 { let _ = w.child.kill(); let _ = w.child.wait(); } }

    fn spawn(&self) -> Result<Live, Error> {
        let mut child = Command::new(&self.exe).arg(ARG).env("QUIET_PDF_WORKER_MEMORY", self.worker.memory.to_string())
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
            .map_err(|e| Error::Worker(format!("can't start {}: {e}", self.exe.display())))?;
        let (input, mut output, mut err) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (tx, replies): (Sender<_>, _) = channel();
        std::thread::spawn(move || {
            let Some(out) = output.as_mut() else { return };
            let mut out = BufReader::new(out);
            loop {
                let r = read_frame::<Reply>(&mut out);
                let stop = r.is_err();
                if tx.send(r).is_err() || stop { break }
            }
        });
        let oom = Arc::new(Mutex::new(false));
        let flag = oom.clone();
        std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(e) = err.as_mut() { let _ = e.read_to_string(&mut s); }
            if s.contains("memory allocation of") || s.contains("quiet-pdf-worker: memory cap") { *flag.lock().unwrap_or_else(|e| e.into_inner()) = true }
        });
        Ok(Live { child, input: input.ok_or_else(|| Error::Worker("no stdin".into()))?, replies, oom })
    }

    /// Sends one request and waits for its reply. `open` is the first call: the file goes with it.
    /// Otherwise a missing child is started and the file reopened first.
    fn call(&self, req: impl Fn(u64) -> Request, with: &[u8], cancel: Option<&Cancel>, open: bool) -> Result<(Reply, Vec<u8>), Error> {
        let mut guard = self.live.lock().unwrap_or_else(|e| e.into_inner());
        let (live, next) = &mut *guard;
        let mut started = false;
        // One that has gone since the last call (killed by the system, say) is no fault of this one.
        if live.as_mut().is_some_and(|w| !matches!(w.child.try_wait(), Ok(None))) { *live = None }
        if live.is_none() { *live = Some(self.spawn()?); started = true }
        if started && !open {
            *next += 1;
            let id = *next;
            let w = live.as_mut().unwrap_or_else(|| unreachable!());
            self.send_file(w, id).inspect_err(|_| *live = None)?;
            if let (Reply::Failed(e), _) = self.wait(live, id, None)? { return Err(e) }
        }
        *next += 1;
        let id = *next;
        let w = live.as_mut().unwrap_or_else(|| unreachable!());
        if open {
            self.send_file(w, id).inspect_err(|_| *live = None)?;
        } else {
            self.send(w, id, &req(id), with).inspect_err(|_| *live = None)?;
        }
        match self.wait(live, id, cancel)? {
            (Reply::Failed(e), _) => Err(e),
            r => Ok(r),
        }
    }

    fn send_file(&self, w: &mut Live, id: u64) -> Result<(), Error> {
        let (file, password) = {
            let mut f = self.file.lock().unwrap_or_else(|e| e.into_inner());
            // A new worker is given the changed file as the one it opens: that is its base now, and
            // the changes before it can't be undone any more.
            if !f.0.tail.is_empty() || f.0.keep < f.0.base.len() {
                let all = f.0.parts().concat();
                f.0 = Bytes { keep: all.len(), base: Arc::new(all), tail: Default::default() };
            }
            f.clone()
        };
        write_parts(&mut w.input, id, &Request::Open { password, limits: self.limits.clone() }, &file.parts()).map_err(|e| Error::Worker(format!("the worker stopped: {e}")))
    }

    /// After an edit or a step: the file as it is now.
    fn took(&self, reply: (Reply, Vec<u8>)) -> Result<Option<Edited>, Error> {
        match reply {
            (Reply::Edited { done, keep, password }, tail) => {
                let mut f = self.file.lock().unwrap_or_else(|e| e.into_inner());
                if keep > f.0.base.len() { return Err(Error::Worker("a file longer than it was".into())) }
                (f.0.keep, f.0.tail, f.1) = (keep, Arc::new(tail), password);
                *self.pages.lock().unwrap_or_else(|e| e.into_inner()) = done.pages.clone().into();
                Ok(Some(done))
            }
            (Reply::Nothing, _) => Ok(None),
            _ => Err(Error::Worker("unexpected reply".into())),
        }
    }

    fn send(&self, w: &mut Live, id: u64, req: &Request, bytes: &[u8]) -> Result<(), Error> {
        write_frame(&mut w.input, id, req, bytes).map_err(|e| Error::Worker(format!("the worker stopped: {e}")))
    }

    fn wait(&self, live: &mut Option<Live>, id: u64, cancel: Option<&Cancel>) -> Result<(Reply, Vec<u8>), Error> {
        let start = web_time::Instant::now();
        let mut cancelled = false;
        loop {
            let w = live.as_mut().ok_or_else(|| Error::Worker("no worker".into()))?;
            if !cancelled && cancel.is_some_and(Cancel::is_cancelled) {
                cancelled = true;
                let _ = write_frame(&mut w.input, 0, &Request::Cancel(id), &[]);
            }
            match w.replies.recv_timeout(Duration::from_millis(20)) {
                Ok(Ok((rid, reply, bytes))) if rid == id => return Ok((reply, bytes)),
                Ok(Ok(_)) => continue, // a reply to a call given up on earlier
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => {
                    let mut w = live.take().unwrap_or_else(|| unreachable!());
                    let _ = w.child.wait();
                    // The stderr reader may still be finishing.
                    std::thread::sleep(Duration::from_millis(30));
                    let oom = *w.oom.lock().unwrap_or_else(|e| e.into_inner());
                    return Err(if oom { Error::OutOfMemory } else { Error::Worker("the worker died".into()) });
                }
                Err(RecvTimeoutError::Timeout) => {
                    if start.elapsed() > self.worker.deadline {
                        let mut w = live.take().unwrap_or_else(|| unreachable!());
                        let _ = w.child.kill();
                        let _ = w.child.wait();
                        return Err(Error::TimedOut);
                    }
                }
            }
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(mut w) = self.live.lock().unwrap_or_else(|e| e.into_inner()).0.take() {
            drop(w.input); // closing stdin ends the child's loop
            let _ = w.child.kill();
            let _ = w.child.wait();
        }
    }
}

impl Reader for Client {
    fn pages(&self) -> Arc<[PageInfo]> { self.pages.lock().unwrap_or_else(|e| e.into_inner()).clone() }

    fn render(&self, req: &RenderRequest, cancel: Option<&Cancel>) -> Result<Bitmap, Error> {
        match self.call(|_| Request::Render(req.clone()), &[], cancel, false)? {
            (Reply::Rendered(mut b), px) => {
                if px.len() as u64 != b.width as u64 * b.height as u64 * 4 { return Err(Error::Worker("short pixels".into())) }
                b.rgba = px;
                Ok(b)
            }
            _ => Err(Error::Worker("unexpected reply".into())),
        }
    }

    fn text(&self, page: usize) -> Result<TextPage, Error> {
        match self.call(|_| Request::Text(page), &[], None, false)?.0 { Reply::Text(t) => Ok(t), _ => Err(Error::Worker("unexpected reply".into())) }
    }

    fn outline(&self) -> Result<Vec<OutlineItem>, Error> {
        match self.call(|_| Request::Outline, &[], None, false)?.0 { Reply::Outline(o) => Ok(o), _ => Err(Error::Worker("unexpected reply".into())) }
    }

    fn links(&self, page: usize) -> Result<Vec<Link>, Error> {
        match self.call(|_| Request::Links(page), &[], None, false)?.0 { Reply::Links(l) => Ok(l), _ => Err(Error::Worker("unexpected reply".into())) }
    }

    fn annotations(&self, page: usize) -> Result<Vec<Annotation>, Error> {
        match self.call(|_| Request::Annotations(page), &[], None, false)?.0 { Reply::Annotations(a) => Ok(a), _ => Err(Error::Worker("unexpected reply".into())) }
    }

    fn isolated(&self) -> bool { true }
    fn repaired(&self) -> bool { self.repaired }

    fn edit(&self, edit: &Edit, with: &[u8]) -> Result<Edited, Error> {
        self.took(self.call(|_| Request::Edit(edit.clone()), with, None, false)?)?.ok_or_else(|| Error::Worker("unexpected reply".into()))
    }
    fn trial(&self, edit: &Edit, with: &[u8], req: &RenderRequest) -> Result<(Bitmap, Option<Rect>), Error> {
        match self.call(|_| Request::Trial(edit.clone(), req.clone()), with, None, false)? {
            (Reply::Tried(b, at), px) if px.len() as u64 == b.width as u64 * b.height as u64 * 4 => Ok((Bitmap { rgba: px, ..b }, at)),
            _ => Err(Error::Worker("unexpected reply".into())),
        }
    }
    fn lift(&self, remove: &Edit, req: &RenderRequest) -> Result<(Bitmap, Bitmap), Error> { two(self.call(|_| Request::Lift(remove.clone(), req.clone()), &[], None, false)?) }
    fn step(&self, back: bool) -> Result<Option<Edited>, Error> { self.took(self.call(|_| Request::Step(back), &[], None, false)?) }
    fn marks(&self) -> Result<Vec<Mark>, Error> {
        match self.call(|_| Request::Marks, &[], None, false)?.0 { Reply::Marks(m) => Ok(m), _ => Err(Error::Worker("unexpected reply".into())) }
    }
    fn fields(&self) -> Result<Vec<Field>, Error> {
        match self.call(|_| Request::Fields, &[], None, false)?.0 { Reply::Fields(f) => Ok(f), _ => Err(Error::Worker("unexpected reply".into())) }
    }
    fn about(&self) -> Result<About, Error> {
        match self.call(|_| Request::About, &[], None, false)?.0 { Reply::About(a) => Ok(*a), _ => Err(Error::Worker("unexpected reply".into())) }
    }
    fn contents(&self, page: usize) -> Result<Contents, Error> {
        match self.call(|_| Request::Contents(page), &[], None, false)?.0 { Reply::Contents(c) => Ok(c), _ => Err(Error::Worker("unexpected reply".into())) }
    }
    fn attached(&self, at: (usize, usize)) -> Result<(String, Vec<u8>), Error> {
        match self.call(|_| Request::Attached(at), &[], None, false)? { (Reply::Attached(n), b) => Ok((n, b)), _ => Err(Error::Worker("unexpected reply".into())) }
    }
    fn copy(&self, page: usize, things: &[crate::clip::Thing]) -> Result<Vec<u8>, Error> {
        match self.call(|_| Request::Copy(page, things.to_vec()), &[], None, false)? { (Reply::Extracted, b) => Ok(b), _ => Err(Error::Worker("unexpected reply".into())) }
    }
    fn extract(&self, pages: &[usize]) -> Result<Vec<u8>, Error> {
        match self.call(|_| Request::Extract(pages.to_vec()), &[], None, false)? { (Reply::Extracted, b) => Ok(b), _ => Err(Error::Worker("unexpected reply".into())) }
    }
    fn bytes(&self) -> Option<Bytes> { Some(self.file.lock().unwrap_or_else(|e| e.into_inner()).0.clone()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A big block that grows holds the old and the new at once: both count. Only the difference
    /// did, and a worker capped at 1 GiB reached 1.4.
    #[test]
    fn a_growing_block_counts_twice() {
        const MB: usize = 1 << 20;
        let a = Capped(System);
        CAP.store(USED.load(Ordering::Relaxed) + 10 * MB, Ordering::Relaxed);
        unsafe {
            let l = |n| Layout::from_size_align_unchecked(n, 8);
            let p = a.alloc(l(6 * MB));
            assert!(!p.is_null());
            assert!(a.realloc(p, l(6 * MB), 7 * MB).is_null(), "13 MB at once");
            let p = a.realloc(p, l(6 * MB), 4 * MB);
            assert!(!p.is_null() && USED.load(Ordering::Relaxed) == 4 * MB);
            a.dealloc(p, l(4 * MB));
        }
        assert_eq!(USED.load(Ordering::Relaxed), 0);
        CAP.store(usize::MAX, Ordering::Relaxed);
    }
}

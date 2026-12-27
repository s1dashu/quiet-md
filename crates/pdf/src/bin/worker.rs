//! The PDF worker process (`quiet_pdf::worker`): a binary of its own for callers that would rather
//! not start themselves as the worker (`worker::main` says how). Its heap is capped
//! (`worker::Capped`).

// The app's: big blocks go back to the system when freed. Windows' own heap does that.
#[cfg(unix)]
#[path = "../../../../src/big_alloc.rs"]
mod big_alloc;

#[cfg(unix)]
#[global_allocator]
static ALLOC: quiet_pdf::worker::Capped<big_alloc::Alloc> = quiet_pdf::worker::Capped(big_alloc::Alloc);
#[cfg(windows)]
#[global_allocator]
static ALLOC: quiet_pdf::worker::Capped = quiet_pdf::worker::Capped(std::alloc::System);

#[cfg(target_family = "wasm")]
fn main() {}

#[cfg(not(target_family = "wasm"))]
fn main() {
    if std::env::args().nth(1).as_deref() != Some(quiet_pdf::worker::ARG) {
        eprintln!("quiet-pdf-worker: started by Quiet to read PDF files; not meant to be run by hand");
        std::process::exit(2);
    }
    quiet_pdf::worker::main(quiet_pdf::Fonts::default());
}

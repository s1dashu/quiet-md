//! Blocks of 1 MiB and up come straight from the kernel and go back to it
//! when freed, as on Windows (whose heap does this itself). The system
//! allocators here keep freed large blocks dirty for reuse: a decoded photo,
//! or a decode's scratch rows, stayed in the footprint long after its image
//! was gone (docs/MEMORY.md).

use std::alloc::{GlobalAlloc, Layout, System};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};

pub struct Alloc;

const BIG: usize = 1 << 20;
const PROT_READ_WRITE: i32 = 0x1 | 0x2;
const MAP_PRIVATE: i32 = 0x2;
#[cfg(target_vendor = "apple")]
const MAP_ANON: i32 = 0x1000;
#[cfg(not(target_vendor = "apple"))]
const MAP_ANON: i32 = 0x20;

unsafe extern "C" {
    fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> i32;
    fn _exit(code: i32) -> !;
}

/// Whether this process may hold only so much, and what is left of it (`limit`).
static LIMITED: AtomicBool = AtomicBool::new(false);
static LEFT: AtomicIsize = AtomicIsize::new(0);

/// From here on, a process whose big blocks pass `bytes` in all ends there and then: a helper reading a
/// file from anywhere (`pdf.rs`), which may ask for more memory than there is. Never the app itself.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub fn limit(bytes: usize) {
    LEFT.store(bytes as isize, Relaxed);
    LIMITED.store(true, Relaxed);
}

/// Mapped memory is page aligned, which covers any smaller alignment.
fn big(l: &Layout) -> bool { l.size() >= BIG && l.align() <= 4096 }

unsafe fn map(size: usize) -> *mut u8 {
    if LIMITED.load(Relaxed) && LEFT.fetch_sub(size as isize, Relaxed) < size as isize { unsafe { _exit(5) } }
    let p = unsafe { mmap(std::ptr::null_mut(), size, PROT_READ_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0) };
    if p as isize == -1 { std::ptr::null_mut() } else { p as *mut u8 }
}

unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if big(&l) { unsafe { map(l.size()) } } else { unsafe { System.alloc(l) } }
    }
    // Fresh mappings are zeroed already.
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if big(&l) { unsafe { map(l.size()) } } else { unsafe { System.alloc_zeroed(l) } }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if big(&l) {
            if LIMITED.load(Relaxed) { LEFT.fetch_add(l.size() as isize, Relaxed); }
            unsafe { munmap(p as *mut c_void, l.size()); }
        } else { unsafe { System.dealloc(p, l) } }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let to = unsafe { Layout::from_size_align_unchecked(size, l.align()) };
        if !big(&l) && !big(&to) { return unsafe { System.realloc(p, l, size) } }
        let q = unsafe { self.alloc(to) };
        if !q.is_null() {
            unsafe { std::ptr::copy_nonoverlapping(p, q, l.size().min(size)); self.dealloc(p, l); }
        }
        q
    }
}

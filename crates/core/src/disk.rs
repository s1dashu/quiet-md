//! Writing the library's files so that a crash leaves the old contents or the new, never torn ones
//! (`write_atomic`), and iCloud's files still only in the cloud, which are never written over (`HELD`).

use crate::vfs::PathExt;
use anyhow::{Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Rename `tmp` over `path`. On Windows a file another program has just
/// opened (the virus scanner or the search indexer looking at what was
/// written a moment ago) refuses to be replaced for a few milliseconds:
/// `ERROR_ACCESS_DENIED` (5) or `ERROR_SHARING_VIOLATION` (32). Try again
/// for up to about a second before giving up.
fn replace(tmp: &Path, path: &Path) -> std::io::Result<()> {
    replace_if_current(tmp, path, None).map(|_| ())
}

fn replace_if_current(tmp: &Path, path: &Path, expected: Option<&str>) -> std::io::Result<bool> {
    // Check after flushing the temporary file, including every Windows retry.
    let rename = || {
        if let Some(base) = expected {
            if crate::vfs::is_dataless(path) { return Ok(false) }
            match crate::vfs::read(path) {
                Ok(now) if now == base.as_bytes() => {}
                Ok(_) => return Ok(false),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
                Err(e) => return Err(e),
            }
        }
        crate::vfs::rename(tmp, path).map(|_| true)
    };
    #[cfg(windows)]
    for wait in [5, 10, 20, 40, 80, 160, 320, 400] {
        match rename() {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32)) => std::thread::sleep(std::time::Duration::from_millis(wait)),
            r => return r,
        }
    }
    rename()
}

/// Write `bytes` to `path` through a temporary file, so a crash leaves
/// either the old or the new contents.
pub(crate) fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Result<()> { write_atomic_then(path, bytes, true) }

/// How far a file is pushed to the disk before it replaces the old one.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Flush {
    /// Into the drive's own storage (F_FULLFSYNC on Apple systems): once written it survives a
    /// power cut. Documents, the 回收站, history, the FORMAT marker and migration plans.
    Full,
    /// Ordered before the rename that follows (F_BARRIERFSYNC on Apple systems): a power cut leaves
    /// the old file or the new one, never a torn one, without waiting for the drive's cache. The
    /// metadata shards (`meta::put_shard`); a write of many ends with one `Full` sync of their
    /// folder, which flushes the drive's cache for all of them. Elsewhere the same as `Full`.
    Ordered,
}

/// `file.sync_all()`, or with `Flush::Ordered` the barrier where the system has one.
pub(crate) fn sync_file(file: &crate::vfs::File, flush: Flush) -> std::io::Result<()> {
    #[cfg(all(target_vendor = "apple", not(test)))]
    if flush == Flush::Ordered {
        use std::os::fd::AsRawFd;
        unsafe extern "C" { fn fcntl(fd: i32, cmd: i32, ...) -> i32; }
        const F_BARRIERFSYNC: i32 = 85;
        // SAFETY: the descriptor is `file`'s own and open; F_BARRIERFSYNC takes no argument.
        if unsafe { fcntl(file.as_raw_fd(), F_BARRIERFSYNC) } == 0 { return Ok(()) }
        // A file system without barriers: the full sync below.
    }
    #[cfg(any(not(target_vendor = "apple"), test))]
    let _ = flush;
    crate::vfs::sync_all(file)
}

/// `write_atomic`; without `sync_dir` the folder's entry is left for the
/// caller to sync (a batch syncs each folder once, before its index).
pub(crate) fn write_atomic_then(path: &std::path::Path, bytes: &[u8], sync_dir: bool) -> Result<()> { write_atomic_with(path, bytes, sync_dir, Flush::Full) }

/// `write_atomic_then` with the file synced as far as `flush` says before its rename.
pub(crate) fn write_atomic_with(path: &std::path::Path, bytes: &[u8], sync_dir: bool, flush: Flush) -> Result<()> {
    write_atomic_fill(path, sync_dir, flush, None, &mut |f| f.write_all(bytes)).map(|_| ())
}

/// False if another writer changed or removed the document while this save was being prepared.
pub(crate) fn write_if_current(path: &Path, bytes: &[u8], sync_dir: bool, flush: Flush, expected: &str) -> Result<bool> {
    write_atomic_fill(path, sync_dir, flush, Some(expected), &mut |f| f.write_all(bytes))
}

/// [`write_atomic`] of contents that come in pieces (a large download, chunk by
/// chunk): `fill` writes them into the temporary file, so they are never all in memory.
pub(crate) fn write_atomic_stream(path: &std::path::Path, fill: &mut dyn FnMut(&mut dyn Write) -> std::io::Result<()>) -> Result<()> {
    write_atomic_fill(path, true, Flush::Full, None, fill).map(|_| ())
}

fn write_atomic_fill(path: &std::path::Path, sync_dir: bool, flush: Flush, expected: Option<&str>, fill: &mut dyn FnMut(&mut dyn Write) -> std::io::Result<()>) -> Result<bool> {
    if held(path) { return Err(not_written(path)) }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let tmp = PathBuf::from(tmp);
    #[cfg(test)]
    SYNCED_WRITES.with(|n| n.set(n.get() + 1));
    let result = (|| -> Result<bool> {
        let mut file = crate::vfs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        fill(&mut file)?;
        sync_file(&file, flush)?;
        drop(file);
        #[cfg(test)]
        if crash_point() { anyhow::bail!("simulated crash before replacing {}", path.display()) }
        if !replace_if_current(&tmp, path, expected).with_context(|| format!("replacing {}", path.display()))? { return Ok(false) }
        #[cfg(unix)]
        if sync_dir && let Some(parent) = path.parent() { sync_file(&crate::vfs::File::open(parent)?, flush)?; }
        // Windows has no directory fsync; the rename is as far as it goes.
        #[cfg(not(unix))]
        let _ = sync_dir;
        Ok(true)
    })();
    if !matches!(result, Ok(true)) { let _ = crate::vfs::remove_file(&tmp); }
    result
}

pub(crate) fn not_written(path: &Path) -> anyhow::Error {
    anyhow::anyhow!("{}被 iCloud 移到了云端（优化 Mac 储存空间），这次没能下载回来；为免覆盖其他设备的内容，没有保存。请确认已联网、iCloud 云盘正常，稍后再试", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default())
}

/// `path`, whose first `keep` bytes stay as they are, given `tail` after them in place of the rest,
/// through a temporary file: a file of a hundred megabytes with a few kilobytes written after it is
/// cloned where the disk can (APFS), not written out again. `base`: those first bytes, looked for in
/// the file before it is trusted to have them (it may have been written whole since, otherwise), and
/// written when it hasn't. Its times aside, what is said of the file (tags, permissions) stays.
pub fn replace_tail(path: &Path, base: &[u8], tail: &[u8]) -> Result<()> {
    if held(path) { return Err(not_written(path)) }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let tmp = PathBuf::from(tmp);
    let write = || -> Result<()> {
        use std::io::{Seek, SeekFrom};
        let cloned = std::fs::copy(path, &tmp).ok().filter(|n| *n >= base.len() as u64 && starts_with(&tmp, base).unwrap_or(false));
        {
            let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&tmp)?;
            if cloned.is_some() { f.set_len(base.len() as u64)?; f.seek(SeekFrom::End(0))?; } else { f.set_len(0)?; f.write_all(base)?; }
            f.write_all(tail)?;
            f.sync_all()?;
        }
        replace(&tmp, path)?;
        Ok(())
    };
    let r = write();
    if r.is_err() { let _ = std::fs::remove_file(&tmp); }
    r
}

fn starts_with(path: &Path, base: &[u8]) -> std::io::Result<bool> {
    use std::io::Read;
    let (mut f, mut buf) = (std::fs::File::open(path)?, vec![0; 1 << 20]);
    for part in base.chunks(1 << 20) {
        let b = &mut buf[..part.len()];
        f.read_exact(b)?;
        if b != part { return Ok(false) }
    }
    Ok(true)
}

#[test]
fn a_file_written_whole_since_is_not_taken_for_the_old_one() {
    let p = std::env::temp_dir().join(format!("quiet-tail-{}", uuid::Uuid::new_v4()));
    std::fs::write(&p, b"old start, old end").unwrap();
    replace_tail(&p, b"old start", b", new end").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"old start, new end");
    std::fs::write(&p, b"another file altogether").unwrap();
    replace_tail(&p, b"old start", b", new end").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"old start, new end");
    std::fs::remove_file(&p).unwrap();
}

/// Replace a cache file through a temporary file, without syncing it to
/// the disk (a sync costs up to a good part of a second on a busy disk): a
/// crash can leave an old, empty or torn copy, which its reader discards.
pub(crate) fn write_cache(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let tmp = PathBuf::from(tmp);
    let r = crate::vfs::write(&tmp, bytes).and_then(|_| replace(&tmp, path));
    if r.is_err() { let _ = crate::vfs::remove_file(&tmp); }
    Ok(r?)
}

/// The library's own files passed over this run because they were still only
/// in iCloud (#406): read as missing, and never written, so this device's
/// empty stand-in can't replace what another device wrote.
pub(crate) static HELD: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Whether `path` is a cloud-only placeholder; if so it is held (see `HELD`).
pub(crate) fn hold_dataless(path: &Path) -> bool {
    if !crate::vfs::is_dataless(path) { return false }
    let mut h = HELD.lock().unwrap();
    if !h.iter().any(|p| p == path) { h.push(path.to_path_buf()); }
    true
}

pub(crate) fn held(path: &Path) -> bool { HELD.lock().unwrap().iter().any(|p| p == path) }

/// `path` read after all: no longer held (see `HELD`). Only for a file whose
/// reader goes on from what it read, as this device's metadata does.
pub(crate) fn unhold(path: &Path) { HELD.lock().unwrap().retain(|p| p != path); }

/// Whether only iCloud's placeholder (`.<name>.icloud`, macOS before 14)
/// stands where `path` will be.
pub(crate) fn placeholder_only(path: &Path) -> bool { !path.fs_exists() && placeholder(path).is_some_and(|p| p.fs_exists()) }

/// Whether `path` is still only in iCloud: a dataless file, or a placeholder.
pub(crate) fn in_cloud(path: &Path) -> bool { crate::vfs::is_dataless(path) || placeholder_only(path) }

/// iCloud's placeholder for `path` (`.<name>.icloud`, macOS before 14).
pub(crate) fn placeholder(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    Some(path.with_file_name(format!(".{name}.icloud")))
}

pub(crate) fn reread<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Option<T> {
    if hold_dataless(path) { return None }
    serde_json::from_slice(&crate::vfs::read(path).ok()?).ok()
}

#[cfg(test)]
thread_local! {
    /// Atomic writes synced to the disk (each one or two full syncs).
    pub(crate) static SYNCED_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CRASH_AFTER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}
// Tests: the writes from now on fail before replacing their file once `n` have been
// made (`set_crash_after`), as a crash there would leave them.
#[cfg(test)]
pub(crate) fn set_crash_after(n: Option<usize>) { CRASH_AFTER.with(|c| c.set(n)); }
#[cfg(test)]
pub(crate) fn crash_point() -> bool {
    CRASH_AFTER.with(|c| match c.get() { Some(0) => true, Some(n) => { c.set(Some(n - 1)); false } None => false })
}

#[cfg(test)]
mod tail_tests {
    #[test]
    fn checked_replace_rechecks_after_the_temporary_write() {
        let dir = crate::vfs::TestDir::new("late-save");
        let p = dir.join("Draft.md");
        for replacement in [Some("other"), None, Some("first")] {
            crate::vfs::write(&p, b"first").unwrap();
            let result = super::write_atomic_fill(&p, true, super::Flush::Full, Some("first"), &mut |f| {
                f.write_all(b"local")?;
                if let Some(text) = replacement { super::write_atomic(&p, text.as_bytes()).unwrap(); }
                else { crate::vfs::remove_file(&p)?; }
                Ok(())
            }).unwrap();
            assert_eq!(result, replacement == Some("first"));
            let expected = if result { Some("local") } else { replacement };
            assert_eq!(crate::vfs::read_to_string(&p).ok().as_deref(), expected);
            assert_eq!(crate::vfs::read_dir(&dir).unwrap().count(), usize::from(expected.is_some()));
        }
    }

    #[cfg(windows)]
    #[test]
    fn retry_does_not_replace_a_concurrent_windows_edit() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = crate::vfs::TestDir::new("retry-save");
        let path = dir.join("Draft.xml");
        std::fs::write(&path, b"first").unwrap();
        // Share reads and writes, but deny the rename until the new version is on disk.
        let lock = std::fs::OpenOptions::new().read(true).share_mode(3).open(&path).unwrap();
        std::thread::scope(|scope| {
            let other = &path;
            scope.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(45));
                std::fs::write(other, b"other").unwrap();
                // Held past the write: a try that read "first" just before it is still refused on a slow machine.
                std::thread::sleep(std::time::Duration::from_millis(250));
                drop(lock);
            });
            assert!(!super::write_if_current(&path, b"local", true, super::Flush::Full, "first").unwrap());
        });
        assert_eq!(std::fs::read(&path).unwrap(), b"other");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[test]
    fn the_tail_is_replaced_and_the_front_stays() {
        let d = std::env::temp_dir().join(format!("quiet-tail-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.pdf");
        std::fs::write(&p, b"front").unwrap();
        for (base, tail) in [(&b"front"[..], &b" and more"[..]), (b"front", b"!"), (b"", b"all new"), (b"longer than it was", b".")] {
            super::replace_tail(&p, base, tail).unwrap();
            assert_eq!(std::fs::read(&p).unwrap(), [base, tail].concat());
        }
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }
}

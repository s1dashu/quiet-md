//! The picture files of a 图库 put in, taken out and moved, each move kept so the folders' 撤销 can
//! put it back (`file_history::Record::pics`). Nothing is overwritten: a name taken gets a number.
use std::path::{Path, PathBuf};

/// Pictures put elsewhere: from where, to where.
pub(crate) type Moves = Vec<(PathBuf, PathBuf)>;

/// `dir`/`name`, numbered when there is one already (`海边 2.jpg`).
fn free(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = name.rsplit_once('.').map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    let mut at = dir.join(name);
    let mut n = 1;
    while std::fs::symlink_metadata(&at).is_ok() { n += 1; at = dir.join(format!("{stem} {n}{ext}")); }
    at
}

fn name_of(p: &Path) -> Option<String> { p.file_name().and_then(|n| n.to_str()).map(str::to_string) }

/// The pictures among `paths`.
pub(crate) fn only_pictures(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths.iter().filter(|p| name_of(p).is_some_and(|n| super::scan::is_picture(&n)) && p.is_file()).cloned().collect()
}

/// Copies `paths` into `dir`: what came in, each from where undoing takes it (`bin`), and how many
/// did not. A copy shows under its name only once whole.
pub(crate) fn copy_in(paths: &[PathBuf], dir: &Path, bin: &Path) -> (Moves, usize) {
    put_in(paths.iter().filter_map(|p| Some((name_of(p)?, p))), dir, bin, |p, part| std::fs::copy(p, part).map(|_| ()))
}

/// Pictures by name and bytes (pasted) written into `dir`, as `copy_in` does.
pub(crate) fn write_in(pics: &[(String, Vec<u8>)], dir: &Path, bin: &Path) -> (Moves, usize) {
    put_in(pics.iter().map(|(n, b)| (n.clone(), b)), dir, bin, |b, part| std::fs::write(part, b))
}

fn put_in<T>(items: impl Iterator<Item = (String, T)>, dir: &Path, bin: &Path, write: impl Fn(T, &Path) -> std::io::Result<()>) -> (Moves, usize) {
    let (mut moves, mut failed) = (vec![], 0);
    for (name, item) in items {
        let part = dir.join(format!(".{}.part", uuid::Uuid::new_v4()));
        let to = free(dir, &name);
        match write(item, &part).and_then(|_| std::fs::rename(&part, &to)) {
            Ok(()) => moves.push((bin.join(&name), to)),
            Err(e) => { eprintln!("无法放入图片 {name}：{e}"); let _ = std::fs::remove_file(&part); failed += 1; }
        }
    }
    (moves, failed)
}

/// Pictures on their way into a 图库: files, or pasted ones by name and bytes.
pub(crate) enum Pics { Files(Vec<std::path::PathBuf>), Pasted(Vec<(String, Vec<u8>)>) }

/// Moves `paths` into `dir` (made when it isn't there): the moves, and how many did not.
pub(crate) fn move_into(paths: &[PathBuf], dir: &Path) -> (Moves, usize) {
    let (mut moves, mut failed) = (vec![], 0);
    for p in paths {
        let to = name_of(p).map(|n| free(dir, &n));
        match to { Some(to) if std::fs::create_dir_all(dir).is_ok() && std::fs::rename(p, &to).is_ok() => moves.push((p.clone(), to)), _ => failed += 1 }
    }
    (moves, failed)
}

/// `moves` undone, or done again: the moves as they now stand (a name taken meanwhile gets a number)
/// and how many could not be.
pub(crate) fn shift(moves: &Moves, redo: bool) -> (Moves, usize) {
    let (mut out, mut failed) = (vec![], 0);
    for (a, b) in moves {
        let (src, dst) = if redo { (a, b) } else { (b, a) };
        let done = dst.parent().and_then(|dir| Some((dir, name_of(dst)?))).and_then(|(dir, name)| {
            std::fs::create_dir_all(dir).ok()?;
            let to = free(dir, &name);
            std::fs::rename(src, &to).ok().map(|_| to)
        });
        match done {
            Some(to) => out.push(if redo { (src.clone(), to) } else { (to, src.clone()) }),
            None => { failed += 1; out.push((a.clone(), b.clone())); }
        }
    }
    (out, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf { let d = std::env::temp_dir().join(format!("quiet-pics-{}", uuid::Uuid::new_v4())); std::fs::create_dir_all(d.join("in")).unwrap(); d }

    #[test]
    fn pictures_put_in_go_out_and_come_back_and_nothing_is_overwritten() {
        let d = dir();
        std::fs::write(d.join("a.png"), b"new").unwrap();
        std::fs::write(d.join("in/a.png"), b"old").unwrap();
        let (moves, failed) = copy_in(&[d.join("a.png"), d.join("gone.png")], &d.join("in"), &d.join("bin"));
        assert_eq!((moves.len(), failed), (1, 1));
        assert_eq!(std::fs::read(d.join("in/a 2.png")).unwrap(), b"new");
        assert_eq!(std::fs::read(d.join("in/a.png")).unwrap(), b"old");
        assert!(d.join("a.png").exists(), "copied, not moved");
        assert_eq!(std::fs::read_dir(d.join("in")).unwrap().count(), 2, "no half copy left");
        let (moves, _) = shift(&moves, false);
        assert!(!d.join("in/a 2.png").exists() && d.join("bin/a.png").exists());
        let (_, failed) = shift(&moves, true);
        assert!(failed == 0 && d.join("in/a 2.png").exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_name_taken_meanwhile_gets_a_number_on_the_way_back() {
        let d = dir();
        std::fs::write(d.join("a.png"), b"1").unwrap();
        let (moves, _) = move_into(&[d.join("a.png")], &d.join("图片"));
        std::fs::write(d.join("a.png"), b"2").unwrap();
        let (moves, failed) = shift(&moves, false);
        assert_eq!((failed, &moves[0].0), (0, &d.join("a 2.png")));
        assert_eq!(std::fs::read(d.join("a.png")).unwrap(), b"2");
        std::fs::remove_dir_all(d).unwrap();
    }
}

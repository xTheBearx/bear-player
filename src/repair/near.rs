// Healthy files beside the damaged one, the likeliest first.
use crate::demux::Input;
use std::path::{Path, PathBuf};
fn brand(input: &mut Input) -> Option<Vec<u8>> {
    let b = input.peek(0, 32);
    (b.get(4..8)? == b"ftyp").then(|| b.get(8..12).unwrap_or_default().to_vec())
}
/// Characters that two names share in the same places, from both ends.
/// Cameras count in the middle or at the end.
fn alike(a: &str, b: &str) -> usize {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let front = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
    let digits = |s: &str| -> String {
        let one = |c: char| if c.is_ascii_digit() { '0' } else { c };
        s.chars().map(one).collect()
    };
    front + 4 * (digits(&a) == digits(&b)) as usize
}
/// Names of files with an index in boxes.
pub const MOVIES: &[&str] = &["mp4", "mov", "m4v", "m4a", "3gp", "m4b", "insv", "lrv"];
fn name(p: &Path) -> String {
    let name = p.file_stem().unwrap_or_default();
    name.to_string_lossy().into_owned()
}
fn end(p: &Path) -> String {
    let end = p.extension().unwrap_or_default();
    end.to_string_lossy().to_lowercase()
}
fn date(p: &Path) -> Option<std::time::Duration> {
    let date = std::fs::metadata(p).ok()?.modified().ok()?;
    date.duration_since(std::time::UNIX_EPOCH).ok()
}
/// Files of some kinds that may have been made in the same way as `path`.
pub fn list(path: &Path, kinds: &[&str]) -> Vec<PathBuf> {
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
    let Ok(all) = std::fs::read_dir(folder.unwrap_or(Path::new("."))) else {
        return vec![];
    };
    let (own, day) = (name(path), date(path).unwrap_or_default());
    let mut list: Vec<_> = all
        .flatten()
        .take(20_000)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.file_name() != path.file_name())
        .filter(|p| kinds.contains(&&end(p)[..]))
        .map(|p| {
            let far = date(&p).unwrap_or_default().abs_diff(day).as_secs() / 86400;
            let rank = alike(&own, &name(&p)) + 2 * (end(&p) == end(path)) as usize;
            (std::cmp::Reverse(rank), far, p)
        })
        .collect();
    list.sort();
    list.truncate(80);
    same_brand_first(path, list)
}

// Files of the same program come first, but order the rest as well.
fn same_brand_first(
    path: &Path,
    list: Vec<(std::cmp::Reverse<usize>, u64, PathBuf)>,
) -> Vec<PathBuf> {
    let own = super::open(path).ok().and_then(|mut i| brand(&mut i));
    let mut files: Vec<_> = list
        .into_iter()
        .map(|(rank, far, p)| {
            let other = super::open(&p).ok().and_then(|mut i| brand(&mut i));
            (own.is_some() && other != own, rank, far, p)
        })
        .collect();
    files.sort();
    files.truncate(40);
    files.into_iter().map(|f| f.3).collect()
}
#[test]
fn likely_files_come_first() {
    let folder = tempfile::tempdir().unwrap();
    let make = |name: &str| {
        let path = folder.path().join(name);
        std::fs::write(&path, b"\0\0\0\x10ftypmp42\0\0\0\0").unwrap();
        path
    };
    let (own, best, other) = (make("GX0102.MP4"), make("GX0099.MP4"), make("A.mov"));
    make("notes.txt");
    assert_eq!(list(&own, MOVIES), [best, other]);
}

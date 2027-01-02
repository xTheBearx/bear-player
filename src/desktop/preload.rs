//! Warm the two neighbouring local photographs after navigation settles.

use super::*;
use std::path::Path;

const SETTLE: Duration = Duration::from_millis(120);

#[derive(Default)]
pub(crate) struct Preload {
    ahead: engine::Ahead,
    targets: [Option<PathBuf>; 2],
    since: Option<Instant>,
}

impl Preload {
    pub(super) fn deadline(&self) -> Option<Duration> {
        self.since.map(|t| SETTLE.saturating_sub(t.elapsed()))
    }

    pub(super) fn cancel(&mut self) {
        self.since = None;
        self.targets = Default::default();
        self.ahead.cancel();
    }

    fn update(&mut self, neighbours: [Option<&Path>; 2], now: Instant) {
        let current = self.targets.each_ref().map(Option::as_deref);
        if neighbours != current {
            self.cancel();
            self.targets = neighbours.map(|p| p.map(Path::to_owned));
            self.since = Some(now);
            return;
        }
        let Some(since) = self.since else { return };
        if now.duration_since(since) >= SETTLE {
            self.since = None;
            let photo = |p: &&PathBuf| local_photo(p);
            let eligible = self
                .targets
                .each_ref()
                .map(|target| target.as_ref().filter(photo).cloned());
            if eligible.iter().any(Option::is_some) {
                self.ahead.warm(eligible);
            }
        }
    }
}

fn local_photo(path: &Path) -> bool {
    let text = path.to_string_lossy();
    !text.contains("://")
        && !text.starts_with("//")
        && !text.starts_with(r"\\")
        && associations::image_extension(&extension(path))
}

fn neighbours(list: &[PathBuf], i: usize, wrap: bool) -> [Option<&Path>; 2] {
    if list.len() < 2 || i >= list.len() {
        return [None, None];
    }
    let next = list.get(i + 1).or_else(|| list.first().filter(|_| wrap));
    let previous = i
        .checked_sub(1)
        .and_then(|n| list.get(n))
        .or_else(|| list.last().filter(|_| wrap));
    let other = |p: &&PathBuf| **p != list[i];
    [
        next.filter(other).map(PathBuf::as_path),
        previous
            .filter(other)
            .filter(|p| Some(*p) != next)
            .map(PathBuf::as_path),
    ]
}

impl Player {
    fn allow_prefetch(&self) -> bool {
        self.ui.history.file.is_some() && !crate::antivirus::enabled()
    }

    pub(crate) fn warm_images(&mut self) {
        let ready = self
            .media
            .as_ref()
            .is_some_and(|m| m.source.still && m.output.shown.is_some());
        let busy = self.stopped || self.loader.busy();
        if !ready || busy || !self.allow_prefetch() {
            self.ui.preload.cancel();
            return;
        }
        let pair = neighbours(&self.list, self.idx, self.ui.repeat_all);
        self.ui.preload.update(pair, Instant::now());
    }

    pub(crate) fn open_preloaded(&mut self, restore: bool) {
        let path = self.list[self.idx].clone();
        if self.hardware_requested() {
            self.ui.preload.cancel();
            self.loader.trusted(path, 0, restore);
            return;
        }
        if !self.allow_prefetch() {
            self.ui.preload.cancel();
        }
        self.ui.preload.ahead.open(&mut self.loader, path, restore);
        self.ui.preload.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_local_photos_only() {
        assert!(local_photo(Path::new("photos/1.HEIC")));
        for path in [
            "https://example.com/p.jpg",
            "radio+http://example.com/p.tif",
            r"\\share\path.png",
            "//share/path.png",
            "movie.mkv",
            "sound.mp3",
        ] {
            assert!(!local_photo(Path::new(path)));
        }
    }

    #[test]
    fn wrap_and_duplicates_do_not_decode_the_same_file_twice() {
        let paths = ["a.png", "b.jpg", "c.tif"].map(PathBuf::from);
        let [a, b, c] = paths.each_ref().map(|p| Some(p.as_path()));
        assert_eq!(neighbours(&paths, 0, false), [b, None]);
        assert_eq!(neighbours(&paths, 0, true), [b, c]);
        assert_eq!(neighbours(&paths, 1, true), [c, a]);
        assert_eq!(neighbours(&paths, 2, true), [a, b]);
        assert_eq!(neighbours(&paths[..2], 0, true), [b, None]);
        assert_eq!(neighbours(&paths[..1], 0, true), [None, None]);
        assert_eq!(neighbours(&paths, 3, false), [None, None]);
        let same = ["a", "a"].map(PathBuf::from);
        assert_eq!(neighbours(&same, 0, true), [None, None]);
    }

    #[test]
    fn repeated_navigation_resets_the_idle_timer() {
        let mut preload = Preload::default();
        let now = Instant::now();
        let paths = ["a.mp4", "b.mp4"].map(PathBuf::from);
        let first = neighbours(&paths, 0, false);
        let second = neighbours(&paths, 1, false);
        assert_eq!(preload.deadline(), None);
        preload.update(first, now);
        assert!(preload.deadline().is_some());
        let end = now + Duration::from_millis(119);
        preload.update(first, end);
        assert_eq!(preload.since, Some(now));
        preload.update(second, end);
        assert_eq!(preload.since, Some(end));
        preload.update(second, end + Duration::from_millis(120));
        assert_eq!(preload.since, None);
        assert_eq!(preload.deadline(), None);
        preload.cancel();
        assert_eq!(preload.targets, [None, None]);
    }
}

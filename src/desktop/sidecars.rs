// A slow directory should not stop the event loop, or a manually opened track.
// Each worker has at most one outstanding batch and one buffered result.
use super::*;
use bear_player::bitmap::Bitmap;
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
};

const LIMIT: usize = 32;
struct Track {
    name: String,
    cues: Vec<Cue>,
    frames: Vec<Bitmap>,
    pixels: usize,
}

fn load(path: &Path) -> Result<Track, String> {
    let mut frames = Vec::new();
    let cues = if matches!(extension(path).as_str(), "idx" | "sup" | "sub") {
        frames = bear_player::bitmap::load(path).ok_or("Invalid or unsupported bitmap subtitle")?;
        frames
            .iter()
            .map(|v| (v.start, v.end, "Bitmap".to_string()))
            .collect()
    } else {
        subtitles(&read_text(path, 32 << 20)?)
    };
    Ok(Track {
        name: filename(path),
        cues,
        pixels: frames.iter().map(|v| v.w * v.h).sum(),
        frames,
    })
}

fn discover(path: &Path, cancel: &AtomicBool) -> Vec<PathBuf> {
    let (Some(folder), Some(stem)) = (path.parent(), path.file_stem()) else {
        return vec![];
    };
    let prefix = format!("{}.", stem.to_string_lossy());
    let mut found = BTreeSet::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if cancel.load(Ordering::Relaxed) {
            return vec![];
        }
        if !entry.file_name().to_string_lossy().starts_with(&prefix) {
            continue;
        }
        let p = entry.path();
        if matches!(
            extension(&p).as_str(),
            "srt" | "ass" | "ssa" | "vtt" | "idx" | "sup"
        ) {
            // Exact matches first, then language variants, even in large folders.
            found.insert((p.file_stem() != Some(stem), p));
            if found.len() > LIMIT {
                found.pop_last();
            }
        }
    }
    found.into_iter().map(|(_, p)| p).collect()
}

#[derive(Default)]
struct Worker {
    pending: Vec<PathBuf>,
    running: Option<Receiver<Result<Track, String>>>,
    cancel: Arc<AtomicBool>,
    select: bool,
    select_pending: bool,
}

impl Worker {
    fn cancel(&mut self) {
        self.pending.clear();
        self.cancel.store(true, Ordering::Relaxed);
        // Keep the receiver until the old worker exits. Repeated track changes
        // cannot spawn more workers behind a single stalled filesystem call.
    }

    fn poll(&mut self, scan: bool) -> Option<Result<Track, String>> {
        if let Some(rx) = &self.running {
            match rx.try_recv() {
                Ok(track) => {
                    // The final track and disconnect can share one wake.
                    // A queued batch needs another pass to start.
                    if !self.pending.is_empty() {
                        crate::wake::notify();
                    }
                    return (!self.cancel.load(Ordering::Relaxed)).then_some(track);
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => self.running = None,
            }
        }
        if !self.pending.is_empty()
            && let Err(e) = self.start(scan, load)
        {
            return Some(Err(e.to_string()));
        }
        None
    }

    fn start(
        &mut self,
        scan: bool,
        read: impl Fn(&Path) -> Result<Track, String> + Send + 'static,
    ) -> std::io::Result<()> {
        let paths = std::mem::take(&mut self.pending);
        self.cancel = Arc::default();
        let cancel = self.cancel.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new().spawn(move || {
            let _wake = crate::wake::on_drop();
            let sender = tx;
            let files = if scan {
                discover(&paths[0], &cancel)
            } else {
                paths
            };
            for path in files {
                if cancel.load(Ordering::Relaxed) || sender.send(read(&path)).is_err() {
                    break;
                }
                crate::wake::notify();
            }
        })?;
        self.running = Some(rx);
        self.select = std::mem::take(&mut self.select_pending);
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Sidecars {
    auto: Worker,
    manual: Worker,
    chosen: bool,
    pixels: usize,
}

impl Sidecars {
    pub(super) fn cancel(&mut self) {
        self.auto.cancel();
        self.manual.cancel();
        self.chosen = false;
        self.pixels = 0;
    }
}

impl Player {
    pub(crate) fn keep_caption(&mut self) {
        self.ui.sidecars.chosen = true;
        self.ui.sidecars.manual.select = false;
        self.ui.sidecars.manual.select_pending = false;
    }

    pub(super) fn open_caption(&mut self, path: PathBuf) {
        let manual = &mut self.ui.sidecars.manual;
        if manual.pending.len() < LIMIT {
            manual.pending.push(path);
            manual.select_pending = true;
            crate::wake::notify();
        } else {
            self.msg = "Too many pending subtitles".into();
        }
    }

    pub(super) fn discover_captions(&mut self, path: PathBuf) {
        self.prefer_caption();
        if !bear_player::network::remote(&self.list[self.idx]) {
            self.ui.sidecars.auto.pending.push(path);
            crate::wake::notify();
        }
    }

    fn preferred_index(&self, lang: &str) -> usize {
        let code = lang.split(['_', '-', '.']).next().unwrap_or("");
        let iso = language_code(code);
        self.ui
            .captions
            .iter()
            .position(|(name, _)| {
                code.len() >= 2
                    && name
                        .to_lowercase()
                        .split(['.', ' ', '-', '_'])
                        .any(|v| v == code || v == iso)
            })
            .unwrap_or(0)
    }
    fn prefer_caption(&mut self) {
        if self.ui.sidecars.chosen {
            // A toggle while opening preserves visibility. Still install the
            // first track so toggling back on can display it.
            if self.cues.is_empty()
                && let Some((_, cues)) = self.ui.captions.get(self.ui.caption)
            {
                self.cues = cues.clone();
            }
            return;
        }
        let lang = std::env::var("BEAR_SUBTITLE_LANG")
            .or_else(|_| std::env::var("LANG"))
            .unwrap_or_default()
            .to_lowercase();
        let index = self.preferred_index(&lang);
        if let Some((_, cues)) = self.ui.captions.get(index)
            && (self.ui.caption != index || self.cues.is_empty())
        {
            self.ui.caption = index;
            self.cc = true;
            self.cues = cues.clone();
        }
    }

    fn add_caption(&mut self, track: Track, manual: bool) -> Result<(), String> {
        let s = &mut self.ui.sidecars;
        if s.pixels + track.pixels > 128 << 20 {
            return Err("Bitmap subtitle memory limit reached".into());
        }
        if !track.frames.is_empty() {
            s.pixels += track.pixels;
            self.ui.bitmaps.insert(track.name.clone(), track.frames);
        }
        if manual && s.manual.select {
            s.chosen = true;
            self.ui.caption = self.ui.captions.len();
            self.cc = true;
            self.cues = track.cues.clone();
        }
        self.ui.captions.push((track.name, track.cues));
        self.prefer_caption();
        crate::wake::invalidate();
        Ok(())
    }

    pub(super) fn poll_sidecars(&mut self) {
        // Captions dropped together with a movie must survive tracks() resetting
        // the embedded list. Keep them pending until the open has completed.
        if self.media.is_none() && self.loader.busy() {
            return;
        }
        if let Some(Ok(track)) = self.ui.sidecars.auto.poll(true) {
            let _ = self.add_caption(track, false);
        }
        if let Some(result) = self.ui.sidecars.manual.poll(false)
            && let Err(e) = result.and_then(|track| self.add_caption(track, true))
        {
            self.msg = e;
        }
    }
}

#[test]
fn discovery_bounds_and_orders_candidates() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    for i in 0..40 {
        fs::write(path(&format!("film.{i:02}.srt")), "").unwrap();
    }
    for name in ["film.srt", "film.sub", "film.00.txt", "film2.srt"] {
        fs::write(path(name), "").unwrap();
    }
    let media = path("film.mkv");
    let found = discover(&media, &AtomicBool::new(false));
    assert_eq!(found.len(), LIMIT);
    assert_eq!(found[0], path("film.srt"));
    assert_eq!(found[1], path("film.00.srt"));
    assert_eq!(found[LIMIT - 1], path("film.30.srt"));
    assert!(discover(&media, &AtomicBool::new(true)).is_empty());
}

fn language_code(code: &str) -> &str {
    match code {
        "en" => "eng",
        "fr" => "fra",
        "de" => "deu",
        "it" => "ita",
        "es" => "spa",
        "ja" => "jpn",
        "pt" => "por",
        "zh" => "zho",
        "ko" => "kor",
        _ => code,
    }
}

#[cfg(test)]
fn wait(p: &mut Player) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let idle = |w: &Worker| w.running.is_none() && w.pending.is_empty();
    while !idle(&p.ui.sidecars.auto) || !idle(&p.ui.sidecars.manual) {
        p.poll_sidecars();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(test)]
fn exercise_cancellation(p: &mut Player, c: &mut WindowCanvas) {
    // Hold a read open until the user has paused, opened a menu and closed
    // the media. No time-based assumptions about the worker or filesystem.
    let (entered, reading) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    p.ui.sidecars
        .auto
        .start(true, move |path| {
            entered.send(()).unwrap();
            gate.recv_timeout(Duration::from_secs(5)).unwrap();
            load(path)
        })
        .unwrap();
    reading.recv_timeout(Duration::from_secs(5)).unwrap();
    p.poll_sidecars();
    p.action(Action::Key(K::Space), c).unwrap();
    assert!(!p.playing);
    p.action(Action::Menu(Menu::Subtitles), c).unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Subtitles));
    p.action(Action::Clear, c).unwrap();
    assert!(p.list.is_empty());
    release.send(()).unwrap();
    wait(p);
    assert!(p.ui.captions.is_empty());
}
#[cfg(test)]
pub(super) fn exercise(p: &mut Player, dir: &Path, c: &mut WindowCanvas) {
    exercise_cancellation(p, c);
    // An explicit drop during the new open takes precedence over discovery.
    let manual = dir.join("other.srt");
    fs::write(&manual, "1\n00:00:00,000 --> 00:00:03,000\nManual").unwrap();
    p.ingest(vec![dir.into(), manual.clone()], true);
    p.drain_storage().unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Unsaved));
    p.action(Action::Resolve(library::Decision::Discard), c)
        .unwrap();
    p.poll_sidecars();
    assert!(p.ui.captions.is_empty());
    p.wait_ready();
    wait(p);
    assert_eq!(p.ui.captions.len(), 2);
    assert_eq!(p.cues[0].2, "Manual");
    exercise_selection(p, c, manual);
}
#[cfg(test)]
fn exercise_selection(p: &mut Player, c: &mut WindowCanvas, manual: PathBuf) {
    // A still newer menu choice and visibility toggle outrank a pending read.
    let i =
        p.ui.captions
            .iter()
            .position(|(n, _)| n == "a.en.srt")
            .unwrap();
    p.ingest(vec![manual.clone()], false);
    p.drain_storage().unwrap();
    p.poll_sidecars();
    p.action(Action::Subtitle(i), c).unwrap();
    p.key(K::C);
    wait(p);
    assert!(!p.cc);
    assert_eq!(p.cues[0].2, "Example");

    fs::remove_file(manual).unwrap();
    p.load(0);
    p.wait_ready();
    wait(p);
    assert!(p.cc);
    assert_eq!(p.cues[0].2, "Example");
}

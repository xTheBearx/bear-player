//! Sync loaded tracks, playback position and a growing media file.

use super::*;

impl Player {
    /// Store the position now and then. This is no time to wait for a disk.
    pub(super) fn checkpoint(&mut self) {
        self.note();
        self.queue_history(false);
    }
    pub fn remember(&mut self) {
        self.note();
        self.queue_history(true);
    }
    pub(super) fn note(&mut self) {
        if self.ui.history.file.is_some()
            && self.media.is_some()
            && let Some(path) = self.list.get(self.idx)
            && !bear_player::network::remote(path)
        {
            self.ui.history.record(path, self.pos)
        }
    }
    // Snapshot names outside painting. A click must select the device as
    // displayed even when a hotplug notification precedes it in the batch.
    pub(super) fn refresh_devices(&mut self) {
        self.ui.output_devices.clear();
        if let Some(system) = self.audio.devices() {
            for i in 0..system.num_audio_playback_devices().unwrap_or(0) {
                if let Ok(name) = system.audio_playback_device_name(i) {
                    self.ui.output_devices.push(name)
                }
            }
        }
    }
    pub(crate) fn discard_mark(&mut self) {
        self.ui.lib.pending = None;
    }
    pub(crate) fn enter_disc(&mut self) {
        let mut visited = Vec::new();
        loop {
            visited.push(self.idx);
            let Some((target, time)) = self.ui.navigation.enter(&self.list[self.idx]) else {
                break;
            };
            let next = self.queue_destination(target);
            if next == self.idx {
                self.ui.lib.pending = Some(time);
                break;
            }
            if visited.len() >= 16 || visited.contains(&next) {
                break;
            }
            self.idx = next;
            self.ui.lib.pending = Some(time);
            if time > 0. {
                break;
            }
        }
    }
    pub(super) fn queue_destination(&mut self, path: PathBuf) -> usize {
        self.list
            .iter()
            .position(|v| v == &path)
            .unwrap_or_else(|| {
                self.list.push(path);
                self.list.len() - 1
            })
    }
    pub(super) fn open_destination(&mut self, path: PathBuf, t: f64) {
        let i = self.queue_destination(path);
        self.start(i, false);
        if self.idx == i && t > 0. {
            self.ui.lib.pending = Some(t);
        }
        self.reset_order()
    }
    pub fn load(&mut self, i: usize) {
        self.start(i, true);
        self.reset_order()
    }
    fn resume_time(&self, path: &std::path::Path) -> f64 {
        self.ui
            .history
            .recent
            .iter()
            .find(|x| x.0 == path)
            .map_or(0., |x| self.ui.analysis.resume(x.1))
    }
    pub fn tracks(&mut self, restore: bool) {
        let path = self.list[self.idx].clone();
        let abs = files::saved_path(&path).unwrap_or(path);
        let t = self.resume_time(&abs);
        self.ui.audio_index = 0;
        self.ui.caption = 0;
        self.ui.sub.reset();
        self.delay = 0.;
        if let Some(m) = self.media.as_mut() {
            self.ui.sub.fonts = std::mem::take(&mut m.fonts);
        }
        self.ui.captions.clear();
        if let Some(m) = &self.media {
            let duration = m.duration();
            self.ui.captions = embedded(m);
            // An explicit tab, bookmark or disc position takes priority
            // over history. Seek just once, before saving the new position.
            if let Some(target) = self.ui.lib.pending.take() {
                self.seek(target)
            } else if restore && t > 0. && t < duration {
                self.seek(t)
            }
        }
        self.discover_captions(abs);
        self.remember()
    }
    /// More may be known of a file that began to play before it was read.
    pub fn learn(&mut self) {
        let Some(m) = &mut self.media else { return };
        let facts = m.learn();
        if !std::mem::take(&mut m.fresh) {
            return;
        }
        crate::wake::invalidate();
        // Metadata arriving during a preview must preserve font indices.
        self.ui.sub.fonts.append(&mut m.fonts);
        // Captions of other files follow those of the film.
        let new = embedded(m);
        let old = self.ui.captions.len().min(new.len());
        let i = self.ui.caption;
        if i < old && self.ui.captions[i].1 == self.cues {
            self.cues = new[i].1.clone()
        }
        self.ui.captions.splice(..old, new);
        if let Some(facts) = facts {
            self.loader.learn(facts.details);
            if let Some(m) = self.media.take() {
                self.watch_growth(&m);
                self.media = Some(m)
            }
        }
    }
    /// Open the current file again, for example after more of it has arrived.
    pub(super) fn reload(&mut self) {
        if let Some(p) = self.list.get(self.idx).cloned() {
            if self.media.is_none() {
                self.start(self.idx, false);
                return;
            }
            self.reopen_video(p, self.ui.audio_index)
        }
    }
    pub(crate) fn watch_growth(&mut self, m: &Playback) {
        let partial = !m.source.missing.is_empty() || m.source.notice.is_some();
        self.ui.stamp = self.current_stamp().filter(|_| partial)
    }
    pub(super) fn current_stamp(&self) -> Option<(u64, Option<std::time::SystemTime>)> {
        let path = self.list.get(self.idx)?;
        if bear_player::network::remote(path) {
            return None;
        }
        let meta = path.metadata().ok()?;
        Some((meta.len(), meta.modified().ok()))
    }
    /// Open an incomplete file again if it has changed since.
    pub(crate) fn grown(&mut self) -> bool {
        // While a download runs, one look at each place is enough for a while.
        let wait = Duration::from_secs(5);
        let recent = |(t, at): (f64, Instant)| (t - self.pos).abs() < 1. && at.elapsed() < wait;
        let changed = !self.ui.tried.is_some_and(recent)
            && self.ui.stamp.is_some()
            && self.current_stamp() != self.ui.stamp;
        if changed {
            self.ui.tried = Some((self.pos, Instant::now()));
            self.ui.stamp = None;
            self.reload()
        }
        changed
    }
    pub(super) fn store(&mut self) {
        if self.ui.history.file.is_some() {
            let settings = self.ui.history.clone();
            self.store_snapshot(storage::Kind::Settings, move || settings.save());
        }
    }
}

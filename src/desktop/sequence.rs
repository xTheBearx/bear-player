//! Choose the next track and apply queue edits without losing playback.

use super::*;

impl Player {
    pub(crate) fn clear_preview(&mut self) {
        self.ui.sidecars.cancel();
        self.ui.capture.clear_preview();
        self.ui.bitmaps.clear();
    }
    pub(super) fn reset_order(&mut self) {
        self.ui.past.clear();
        self.ui.bag.clear();
        if !self.ui.shuffle {
            return;
        }
        let mut seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as usize
            | 1;
        let bag = &mut self.ui.bag;
        bag.extend((0..self.list.len()).filter(|i| *i != self.idx));
        for i in (1..bag.len()).rev() {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            bag.swap(i, seed % (i + 1))
        }
    }

    fn finish_navigation(&mut self) -> bool {
        if let Some(path) = self.list.get(self.idx)
            && let Some((target, t)) = self.ui.navigation.finish(path)
        {
            if target == *path {
                self.seek(t);
            } else {
                self.open_destination(target, t);
            }
            return true;
        }
        false
    }

    fn next_track(&mut self, manual: bool) -> Option<usize> {
        if self.ui.shuffle {
            if self.ui.bag.is_empty() && (manual || self.ui.repeat_all) {
                self.reset_order()
            }
            let n = self
                .ui
                .bag
                .pop()
                .or_else(|| (manual || self.ui.repeat_all).then_some(self.idx));
            if n.is_some() {
                self.ui.past.push(self.idx)
            }
            n
        } else if self.idx + 1 < self.list.len() {
            Some(self.idx + 1)
        } else if self.ui.repeat_all || manual {
            Some(0)
        } else {
            None
        }
    }
    pub fn advance(&mut self, manual: bool) {
        if self.list.is_empty() {
            return;
        }
        // The end of an incomplete file may have arrived by now.
        let reloading = self.loader.busy() && self.ui.tried.is_some_and(|t| t.0 == self.pos);
        if !manual && (reloading || self.grown() || self.finish_navigation()) {
            return;
        }
        if let Some(i) = self.next_track(manual) {
            self.start(i, false)
        } else {
            self.stop();
            self.remember()
        }
    }
    pub fn previous(&mut self) {
        if self.ui.shuffle {
            if let Some(i) = self.ui.past.pop() {
                self.ui.bag.push(self.idx);
                self.start(i, false)
            }
        } else {
            self.start(self.idx.saturating_sub(1), false)
        }
    }
    pub(super) fn reorder(&mut self, i: usize, j: usize) {
        if i == j || i >= self.list.len() || j >= self.list.len() {
            return;
        }
        let old = self.list.remove(i);
        self.list.insert(j, old);
        self.idx = if i == self.idx {
            j
        } else if i < self.idx && self.idx <= j {
            self.idx - 1
        } else if j <= self.idx && self.idx < i {
            self.idx + 1
        } else {
            self.idx
        };
        self.reset_order()
    }
    pub(super) fn clear(&mut self) {
        self.ui.rows = Default::default();
        self.ui.watch = Default::default();
        self.ui.compare.close();
        self.remember();
        self.stop();
        self.loader.clear_details();
        self.media = None;
        self.idx = 0;
        self.list.clear();
        self.reset_track();
        self.cues.clear();
        self.ui.captions.clear();
        self.ui.offset = 0;
        self.reset_order()
    }
    fn append_tracks(&mut self, files: Vec<PathBuf>, replace: bool, position: Option<f64>) {
        if replace {
            self.ui.lib.replaced();
            self.ui.lib.filter = 0;
            self.ui.lib.query.clear();
            self.clear()
        }
        let empty = self.list.is_empty();
        if !empty && !replace {
            self.record_edit();
        }
        self.list.extend(files);
        if empty {
            self.load(0);
            if position.is_some() && self.idx == 0 {
                self.ui.lib.pending = position;
            }
        } else {
            self.reset_order()
        }
    }
    pub(super) fn add_files(&mut self, batch: playlist::Pending) {
        let replace = batch.replace;
        if !batch.files.is_empty() {
            if replace && self.ui.lib.edited() {
                return self.prepare_replace(batch);
            }
            self.append_tracks(batch.files, replace, batch.position);
        } else if batch.captions.is_empty() {
            self.msg = "No playable entries found".into()
        }
        for p in batch.captions {
            self.open_caption(p);
        }
    }
}

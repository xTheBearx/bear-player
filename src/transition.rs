// Preload one successor. Its PCM window moves with the mix cursor, while
// the SDL queue and the active stream remain undisturbed until handoff.
use super::*;
#[derive(Default)]
pub struct Next {
    loader: engine::Loader,
    target: Option<(usize, PathBuf)>,
    media: Option<Playback>,
    mixed: f64,
    pub ready: bool,
}
impl Next {
    pub fn cancel(&mut self) {
        self.loader.cancel();
        self.target = None;
        self.media = None;
        self.mixed = 0.;
        self.ready = false;
    }
    pub fn mix(&mut self, x: [f32; 2], remaining: f64, seconds: f64, step: f64) -> [f32; 2] {
        if seconds <= 0. || remaining > seconds || !self.ready {
            return x;
        }
        let Some(m) = &self.media else { return x };
        let length = seconds.min(m.duration() * 0.5);
        if remaining > length {
            return x;
        }
        let Some(other) = m.sample((self.mixed * m.rate as f64) as usize) else {
            return x;
        };
        self.mixed += step;
        let factor = (self.mixed / (remaining + self.mixed)).clamp(0., 1.) as f32;
        std::array::from_fn(|i| x[i] + (other[i] - x[i]) * factor)
    }
}
impl Player {
    #[cfg(test)]
    pub fn next_ready(&self) -> bool {
        self.next.ready
    }
    pub fn preload(&mut self) {
        let n = &mut self.next;
        let Some(m) = &self.media else {
            n.cancel();
            return;
        };
        if self.repeat
            || self.ui.shuffle
            || self.marks[1].is_some()
            || self.speed != 1.
            || self.sound.delay != 0
            || m.video
            || !m.audio
            || self.loader.busy()
            || m.duration() - self.pos > self.fade as f64 + 8.
        {
            n.cancel();
            return;
        }
        let index = if self.idx + 1 < self.list.len() {
            self.idx + 1
        } else if self.ui.repeat_all {
            0
        } else {
            n.cancel();
            return;
        };
        let Some(path) = self.list.get(index) else {
            n.cancel();
            return;
        };
        if !n
            .target
            .as_ref()
            .is_some_and(|(i, p)| *i == index && p == path)
        {
            n.cancel();
            n.target = Some((index, path.clone()));
            n.loader.open(path.clone(), 0, false);
        }
        if let Some((Ok(media), _, _)) = n.loader.poll()
            && media.audio
            && !media.video
        {
            n.media = Some(media);
        }
        if let Some(media) = &mut n.media {
            n.ready = media.poll(n.mixed).unwrap_or(false);
        }
    }
    pub fn promote(&mut self) {
        let Some(media) = self.next.media.take() else {
            return;
        };
        let Some((idx, _)) = self.next.target.take() else {
            return;
        };
        self.idx = idx;
        self.pos = 0.;
        self.head = self.next.mixed;
        self.sound.set_track(media.replay);
        self.media = Some(media);
        self.next.cancel();
        self.cues.clear();
        self.ui.captions.clear();
        self.marks = [None; 2];
        self.msg.clear();
        self.tracks(false);
        self.ui.behind = true;
    }
}

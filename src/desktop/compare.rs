// A second worker shares the primary media clock. Its audio is drained by
// Playback::poll but never sent to the output device.
use super::*;
#[derive(Default)]
pub(crate) struct Compare {
    loader: engine::Loader,
    pub reference: Option<Playback>,
    pub title: String,
    pub ready: bool,
    pub revision: u64,
}
impl Compare {
    pub fn active(&self) -> bool {
        self.loader.busy() || self.reference.is_some()
    }
    pub fn pending(&self) -> bool {
        self.active() && !self.ready
    }
    pub fn close(&mut self) {
        self.loader.cancel();
        self.reference = None;
        self.ready = false;
        self.title.clear()
    }
    pub fn open(&mut self, path: PathBuf) {
        self.close();
        self.revision = self.revision.wrapping_add(1);
        self.title = filename(&path);
        self.loader.open(path, 0, false)
    }
    fn time(m: &Playback, t: f64) -> f64 {
        t.min((m.duration() - 0.000001).max(0.))
    }
    pub fn seek(&mut self, t: f64) {
        if let Some(m) = &mut self.reference
            && !m.source.still
        {
            m.seek(Self::time(m, t));
            self.ready = false
        }
    }
    pub fn poll(&mut self, time: f64) -> Result<bool, String> {
        if let Some((result, _, _)) = self.loader.poll() {
            let media = result?;
            if !media.source.video {
                return Err("Comparison requires a video or image".into());
            }
            self.reference = Some(media);
            self.seek(time)
        }
        if let Some(m) = &mut self.reference {
            let t = Self::time(m, time);
            if m.output
                .shown
                .is_some_and(|i| i > m.timeline.frame(t, m.source.fps))
            {
                m.seek(t)
            }
            self.ready = m.poll(t)? && !m.output.frames.is_empty();
            return Ok(self.ready);
        }
        Ok(!self.loader.busy())
    }
}

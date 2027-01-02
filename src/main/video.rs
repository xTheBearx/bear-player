//! Match video delivery to the current renderer and picture effects.
use super::*;
#[cfg(any(windows, target_os = "linux"))]
use desktop::Desktop;

#[cfg(any(windows, target_os = "linux"))]
fn sharing(m: &mut Playback, card: Option<Card>, ui: &Desktop) -> Option<bool> {
    #[cfg(target_os = "linux")]
    let supported = {
        let flag = std::env::var_os("BEAR_DMABUF");
        flag.as_deref() == Some("1".as_ref())
    };
    #[cfg(windows)]
    let supported = ui.d3d11 && window::sharing_enabled();
    let available = !m.isolated() && ui.picture.aligned() && supported;
    let on = available && card == Some(Card::Any);
    m.prefer_direct(on);
    m.output.direct.as_ref().map(|_| !on)
}

impl Player {
    #[cfg(any(windows, target_os = "linux"))]
    pub(super) fn retry_pixels(&mut self) -> bool {
        if let Some(m) = self.media.as_mut().filter(|m| m.output.direct.is_some()) {
            m.stop_direct();
            self.seek(self.pos);
            return true;
        }
        false
    }

    fn video_card(&mut self) -> Option<Card> {
        let card = self.ui.history.card.then_some(self.ui.card);
        self.ui.picture.card = card.is_some_and(|c| c != Card::Nothing);
        if self.ui.picture.toned() || self.ui.compare.active() {
            return None;
        }
        // Fixed describes the layouts we can consume. Keep GPU controls and
        // transforms tied to the actual renderer, even for software YUV.
        if self
            .media
            .as_ref()
            .is_some_and(|m| self.ui.reduces_video(m))
        {
            return Some(Card::Fixed);
        }
        card
    }
    fn sync_inspector(&mut self) {
        let inspect = self.ui.inspector != 0;
        if self
            .media
            .as_mut()
            .is_some_and(|m| m.inspect_frames(inspect))
        {
            // Replace buffered pictures, even when paused. Switching between
            // inspector overlays reuses the same grid.
            self.seek_quietly();
        }
    }
    pub(super) fn prepare_video(&mut self) -> Result<(), engine::Failure> {
        self.sync_inspector();
        let card = self.video_card();
        if let Some(m) = self.media.as_mut()
            && m.frame_ready(self.pos)?
            && !m.output.frames.is_empty()
        {
            self.ui.health.ready();
            let card = card.filter(|_| !self.ui.adaptive.wanted(m.output.first_field));
            m.keep_planes(card.unwrap_or_default());
            #[cfg(any(windows, target_os = "linux"))]
            if let Some(retry) = sharing(m, card, &self.ui) {
                if retry {
                    self.retry_pixels();
                } else {
                    self.ui.picture.reset_frame();
                }
                return Ok(());
            }
            let i = m.timeline.frame(self.pos, m.source.fps);
            let index = i.saturating_sub(m.origin()).min(m.output.frames.len() - 1);
            let raw = &m.output.frames[index];
            self.ui
                .adaptive
                .update(i, m.output.first_field, (m.source.w, m.source.h), raw);
            self.ui.picture.reveal(i, m, self.ui.adaptive.pixels(raw));
        }
        Ok(())
    }
}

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
    let on = card == Some(Card::Any)
        && ui.history.decode
        && ui.picture.aligned()
        && !engine::isolated::enabled()
        && supported;
    m.prefer_direct(on);
    m.direct.as_ref().map(|_| !on)
}

impl Player {
    #[cfg(any(windows, target_os = "linux"))]
    pub(super) fn retry_pixels(&mut self) -> bool {
        if let Some(m) = self.media.as_mut().filter(|m| m.direct.is_some()) {
            m.stop_direct();
            self.seek(self.pos);
            return true;
        }
        false
    }

    pub(super) fn prepare_video(&mut self) -> Result<(), String> {
        let card = self.ui.history.card.then_some(self.ui.card);
        self.ui.picture.card = card.is_some_and(|c| c != Card::Nothing);
        let plain = !self.ui.picture.toned() && !self.ui.compare.active();
        let card = card.filter(|_| plain);
        if let Some(m) = self.media.as_mut()
            && m.poll(self.pos)?
            && !m.frames.is_empty()
        {
            self.ui.health.ready();
            let card = card.filter(|_| !self.ui.adaptive.wanted(m.first_field));
            m.keep_planes(card.unwrap_or_default());
            m.decode_on_card(self.ui.history.decode);
            #[cfg(any(windows, target_os = "linux"))]
            if let Some(retry) = sharing(m, card, &self.ui) {
                if retry {
                    self.retry_pixels();
                } else {
                    self.ui.picture.reset_frame();
                }
                return Ok(());
            }
            let i = m.timeline.frame(self.pos, m.fps);
            let index = i.saturating_sub(m.origin()).min(m.frames.len() - 1);
            let raw = &m.frames[index];
            self.ui.adaptive.update(i, m.first_field, m.w, m.h, raw);
            self.ui.picture.reveal(i, m, self.ui.adaptive.pixels(raw));
        }
        Ok(())
    }
}

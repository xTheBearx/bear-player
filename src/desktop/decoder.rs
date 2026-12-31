//! Scope hardware decoding consent to the foreground file or this session.
use super::*;
use crate::engine::isolated;
use std::path::Path;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    File,
    Session,
}

#[derive(Default)]
pub(super) struct Decoder {
    scope: Option<Scope>,
    // A file grant expires at the next queue entry, even at the same path.
    target: Option<PathBuf>,
    prompt: u64,
    switching: Option<f64>,
}

fn local_video(path: &Path) -> bool {
    if !isolated::local_file(path) {
        return false;
    }
    let ext = extension(path);
    ext != "ifo"
        && associations::TYPES.iter().any(|format| {
            let mut names = format.extensions.split_whitespace();
            format.group == 1 && names.any(|e| e == ext)
        })
}

impl Decoder {
    fn select(&mut self, path: Option<&Path>) {
        self.switching = None;
        if self.scope != Some(Scope::Session) {
            self.scope = None;
        }
        self.target = path
            .filter(|p| self.scope.is_some() && local_video(p))
            .map(Path::to_owned);
    }

    fn revoke(&mut self) {
        self.scope = None;
        self.target = None;
    }

    fn permits(&self, path: &Path, scan: bool) -> bool {
        !scan && self.scope.is_some() && self.target.as_deref() == Some(path)
    }

    fn status(&self, media: Option<&Playback>, scan: bool) -> &'static str {
        if self.switching.is_some() {
            return "Switching decoder";
        }
        match media {
            None => "No active decoder",
            Some(m) if m.isolated() => {
                if scan {
                    "Decoder isolation on · Scan on"
                } else {
                    "Decoder isolation on"
                }
            }
            Some(_) => self.unrestricted(),
        }
    }

    fn unrestricted(&self) -> &'static str {
        match self.target.as_ref().and(self.scope) {
            Some(Scope::File) => "Decoder isolation off · This file",
            Some(Scope::Session) => "Decoder isolation off · This session",
            _ => "Decoder isolation off",
        }
    }
}

impl Player {
    /// The details of the file, and what decodes its video.
    pub(super) fn facts(&self) -> Option<bear_player::Details> {
        let mut d = self.loader.details()?.clone();
        let m = self.media.as_ref().filter(|m| m.source.video);
        if self.hardware_requested()
            && let Some(m) = m
            && let Some(s) = d.sections.iter_mut().find(|s| s.title == "Video")
        {
            let device = m.device().unwrap_or("Processor".into());
            // Before the long rows about the encoder.
            let names = ["Codec", "Profile"];
            let at = s.rows.iter().rposition(|r| names.contains(&r.0.as_str()));
            s.rows
                .insert(at.map_or(0, |i| i + 1), ("Decoded by".into(), device))
        }
        Some(d)
    }
    pub(super) fn decoder_on(&self) -> bool {
        self.ui.decoder.scope.is_some() && !crate::antivirus::enabled()
    }

    pub(super) fn can_trust_file(&self) -> bool {
        !crate::antivirus::enabled()
            && !self.loader.busy()
            && self
                .media
                .as_ref()
                .is_some_and(|m| m.source.video && !m.source.still && !m.source.live)
            && self.list.get(self.idx).is_some_and(|p| local_video(p))
    }

    pub(crate) fn hardware_requested(&self) -> bool {
        let scan = crate::antivirus::enabled();
        self.list
            .get(self.idx)
            .is_some_and(|p| self.ui.decoder.permits(p, scan))
    }

    pub(super) fn decoder_status(&self) -> String {
        self.ui
            .decoder
            .status(self.media.as_ref(), crate::antivirus::enabled())
            .into()
    }

    pub(super) fn leave_video(&mut self) {
        if matches!(self.ui.menu, Some(Menu::Decoder(_))) {
            self.ui.menu = None;
        }
        self.ui
            .decoder
            .select(self.list.get(self.idx).map(PathBuf::as_path));
    }

    pub(super) fn toggle_decoder(&mut self, page: usize) {
        if crate::antivirus::enabled() {
            self.ui.menu = Some(Menu::Video);
            self.ui.page = page;
            self.msg = "Scanning requires decoder isolation".into();
            return;
        }
        if self.decoder_on() {
            self.ui.menu = Some(Menu::Video);
            self.ui.page = page;
            let active = self.media.as_ref().is_some_and(|m| !m.isolated());
            self.ui.decoder.revoke();
            self.change_decoder(active);
            return;
        }
        self.let_go();
        let state = &mut self.ui.decoder;
        state.prompt = state.prompt.wrapping_add(1);
        self.ui.menu = Some(Menu::Decoder(state.prompt));
    }

    pub(super) fn allow_decoder(&mut self, id: u64, session: bool) {
        if id != self.ui.decoder.prompt || crate::antivirus::enabled() {
            return;
        }
        let current = self.can_trust_file();
        if !session && !current {
            return;
        }
        let state = &mut self.ui.decoder;
        state.scope = Some(if session { Scope::Session } else { Scope::File });
        let pending = self.loader.busy();
        state.target = self
            .list
            .get(self.idx)
            .filter(|p| current || (pending && local_video(p)))
            .cloned();
        self.ui.menu = Some(Menu::Video);
        self.change_decoder(current);
    }

    pub(super) fn scan_policy_changed(&mut self, enabled: bool) {
        if enabled {
            self.ui.decoder.revoke();
            self.ui.compare.close();
            self.ui.tiles.reset();
            let active = self.media.as_ref().is_some_and(|m| !m.isolated());
            self.change_decoder(active);
        } else if let Some(path) = self.list.get(self.idx) {
            self.loader.reopen_pending(path, false);
        }
    }

    fn change_decoder(&mut self, current: bool) {
        isolated::restrict();
        self.next.cancel();
        self.ui.preload.cancel();
        let Some(path) = self.list.get(self.idx).cloned() else {
            return;
        };
        if !current || self.media.is_none() {
            self.loader.reopen_pending(&path, self.hardware_requested());
            return;
        }
        // Retire the old decoder before the replacement can fail. Preserve
        // the clock, audio track, captions and play/pause state across open.
        self.audio.pause();
        self.audio.clear();
        self.ui.rescue = Default::default();
        self.ui.decoder.switching = self.media.take().map(|m| m.duration());
        if self.loader.busy() {
            self.loader.reopen_pending(&path, self.hardware_requested());
        } else {
            self.reopen_video(path, self.ui.audio_index);
        }
    }

    pub(crate) fn reopen_video(&mut self, path: PathBuf, track: usize) {
        let scan = crate::antivirus::enabled();
        if self.ui.decoder.permits(&path, scan) {
            self.loader.trusted(path, track, false);
        } else {
            self.loader.open(path, track, false);
        }
    }

    pub(crate) fn take_switch(&mut self) -> bool {
        self.ui.decoder.switching.take().is_some()
    }

    pub(crate) fn seek_duration(&self) -> f64 {
        self.media
            .as_ref()
            .map(Playback::duration)
            .or(self.ui.decoder.switching)
            .unwrap_or_default()
    }
}

#[cfg(test)]
pub(super) fn exercise(
    p: &mut Player,
    c: &mut WindowCanvas,
    font: &Font,
    surface: &mut view::Surface,
) {
    p.ui.menu = Some(Menu::Video);
    p.action(Action::Decode, c).unwrap();
    let Some(Menu::Decoder(id)) = p.ui.menu else {
        panic!()
    };
    assert!(!p.decoder_on());
    view::present(surface, c, font, p).unwrap();
    let file = |a| matches!(a, Action::Consent(n, false) if n == id);
    assert!(p.ui.buttons.iter().any(|(_, a)| file(*a)));
    p.action(Action::CancelDecoder(id), c).unwrap();
    p.action(Action::Consent(id, true), c).unwrap();
    assert!(!p.decoder_on());
    switch_file(p, c, id);
    p.ui.menu = None;
    view::present(surface, c, font, p).unwrap();
}

#[cfg(test)]
fn switch_file(p: &mut Player, c: &mut WindowCanvas, id: u64) {
    let was = (p.pos, p.playing, p.ui.audio_index);
    p.action(Action::Decode, c).unwrap();
    let Some(Menu::Decoder(next)) = p.ui.menu else {
        panic!()
    };
    p.action(Action::Consent(id, true), c).unwrap();
    assert!(!p.decoder_on());
    p.action(Action::Consent(next, false), c).unwrap();
    assert!(p.hardware_requested());
    p.wait_ready();
    assert_eq!((p.pos, p.playing, p.ui.audio_index), was);
    assert!(p.decoder_status().contains("This file"));
    let facts = p.facts().unwrap();
    assert_eq!(facts.get("Video", "Decoded by"), Some("Processor"));
    p.action(Action::Decode, c).unwrap();
    p.wait_ready();
    assert!(!p.decoder_on());
    assert_eq!((p.pos, p.playing, p.ui.audio_index), was);
}

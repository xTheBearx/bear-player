//! Network, caption, window and transport commands.
use super::*;

fn network_path(url: &str, radio: bool) -> Option<PathBuf> {
    let url = url.trim();
    if url.starts_with("rtp://") || url.starts_with("rtsp://") {
        return Some(url.into());
    }
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return None;
    }
    Some(if radio {
        format!("radio+{url}").into()
    } else {
        url.into()
    })
}

fn cue_index(cues: &[Cue], time: f64, previous: bool) -> usize {
    if previous {
        cues.partition_point(|c| c.0 < time - 0.1).saturating_sub(1)
    } else {
        cues.partition_point(|c| c.0 <= time + 0.001)
    }
}

impl Player {
    pub(super) fn network_action(&mut self, a: Action) {
        match a {
            Action::AddAddress => {
                self.ui.append = true;
                self.ui.menu = Some(Menu::Network)
            }
            Action::Browse(i) => {
                if let Some(url) = self.ui.servers.open(i) {
                    self.ingest(vec![url.into()], true)
                } else {
                    self.ui.menu = Some(Menu::Servers)
                }
            }
            Action::Back => {
                self.ui.servers.up();
                self.ui.menu = Some(Menu::Servers)
            }
            Action::Connect(radio) => {
                let replace = !self.ui.append;
                let url = std::mem::take(&mut self.ui.url);
                if let Some(path) = network_path(&url, radio) {
                    self.ingest(vec![path], replace)
                } else {
                    self.msg = "Enter HTTP, HTTPS, RTP or RTSP".into()
                }
            }
            _ => unreachable!("wrong network_action action"),
        }
    }

    pub(super) fn caption_action(&mut self, a: Action) {
        match a {
            Action::ResetTiming => {
                self.delay = 0.;
                self.ui.sub.reset_timing();
            }
            Action::Second(n) => {
                self.keep_caption();
                self.ui.sub.second = n;
                self.cc = true;
            }
            Action::Jump(i) => self.jump_caption(i),
            Action::Sync(i) => {
                if let Some((a, _, _)) = self.cues.get(i) {
                    self.msg = self.ui.sub.align(*a, self.pos, &mut self.delay);
                }
            }
            Action::Key(K::F5 | K::F6) => {
                let t = (self.pos - self.delay) / self.ui.sub.rate();
                let previous = matches!(a, Action::Key(K::F5));
                self.jump_caption(cue_index(&self.cues, t, previous));
            }
            Action::Subtitle(i) => self.select_caption_track(i),
            _ => unreachable!("wrong caption_action action"),
        }
    }

    fn select_caption_track(&mut self, i: usize) {
        if let Some((_, v)) = self.ui.captions.get(i) {
            self.cc = true;
            self.ui.caption = i;
            self.cues = v.clone();
            self.keep_caption();
        }
    }

    fn jump_caption(&mut self, i: usize) {
        if let Some((a, _, _)) = self.cues.get(i) {
            self.seek(a * self.ui.sub.rate() + self.delay);
        }
    }

    pub(super) fn window_action(&mut self, a: Action, c: &mut WindowCanvas) -> Result<(), String> {
        match a {
            Action::Key(K::Y) => self.toggle_pip(c)?,
            Action::Key(K::U) => {
                let pin = !c.window().is_always_on_top();
                c.window_mut().set_always_on_top(pin);
            }
            Action::Key(K::F) => {
                let full = c.window().fullscreen_state() == FullscreenType::Off;
                c.window_mut().set_fullscreen(if full {
                    FullscreenType::Desktop
                } else {
                    FullscreenType::Off
                })?
            }

            _ => unreachable!("wrong window_action action"),
        }
        Ok(())
    }

    fn toggle_pip(&mut self, c: &mut WindowCanvas) -> Done {
        use sdl2::video::WindowPos::Positioned;
        let window = c.window_mut();
        if let Some(((w, h), (x, y), pin)) = self.ui.pip.take() {
            self.ui.fit.update(c, self.ui.history.size, false);
            let window = c.window_mut();
            window.set_size(w, h).map_err(|e| e.to_string())?;
            window.set_position(Positioned(x), Positioned(y));
            window.set_always_on_top(pin);
        } else {
            window.set_fullscreen(FullscreenType::Off)?;
            self.ui.pip = Some((window.size(), window.position(), window.is_always_on_top()));
            self.ui.fit.update(c, self.ui.history.size, true);
            let window = c.window_mut();
            let (w, h) = zoom::mini();
            window.set_size(w, h).map_err(|e| e.to_string())?;
            window.set_always_on_top(true);
        }
        self.ui.hidden = self.ui.pip.is_some();

        Ok(())
    }

    pub(super) fn play_key(&mut self, a: Action) {
        match a {
            Action::Key(K::Z) => self.cycle_crossfade(),
            Action::Key(K::I) => self.cycle_interval(),
            Action::Key(K::F10) => {
                self.ui.inspector = (self.ui.inspector + 1) % 4;
            }
            Action::Key(K::F7) => self.toggle_comparison(),
            Action::Key(K::F8) => self.export(false),
            Action::Key(K::F9) => self.export(true),
            Action::Key(K::X) => {
                self.ui.shuffle = !self.ui.shuffle;
                self.reset_order()
            }
            Action::Key(k) => self.key(k),

            _ => unreachable!("wrong play_key action"),
        }
    }

    fn cycle_crossfade(&mut self) {
        self.fade = match self.fade {
            0 => 1,
            1 => 3,
            3 => 5,
            _ => 0,
        };
        self.seek(self.pos);
        self.msg = format!("Audio crossfade · {} s", self.fade);
    }

    fn toggle_comparison(&mut self) {
        if self.ui.compare.active() {
            self.ui.compare.close();
            self.msg = "Comparison closed".into()
        } else if self.media.as_ref().is_some_and(|m| m.source.video) {
            self.dialog(Dialog::Compare)
        } else {
            self.msg = "Play a video before comparing".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn radio_prefix_is_for_web_streams_only() {
        for url in ["http://host/", "https://host/"] {
            let padded = format!(" {url} ");
            assert_eq!(network_path(&padded, false), Some(url.into()));
            assert_eq!(
                network_path(&padded, true),
                Some(format!("radio+{url}").into())
            );
        }
        for url in ["rtp://host", "rtsp://host"] {
            assert_eq!(network_path(url, true), Some(url.into()));
        }
        assert_eq!(network_path("file:///tmp/test", false), None);
    }

    #[test]
    fn caption_steps_skip_the_current_cue_and_stop_at_the_ends() {
        let cues = [(1., 1.5, String::new()), (2., 2.5, String::new())];
        assert_eq!(cue_index(&cues, 0., true), 0);
        assert_eq!(cue_index(&cues, 2.05, true), 0);
        assert_eq!(cue_index(&cues, 2.11, true), 1);
        assert_eq!(cue_index(&cues, 0.9995, false), 1);
        assert_eq!(cue_index(&cues, 2., false), cues.len());
    }
}

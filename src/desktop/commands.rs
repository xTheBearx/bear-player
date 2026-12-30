//! Apply a desktop action and keep menu state in sync.

use super::*;

impl Player {
    pub(super) fn action(&mut self, a: Action, c: &mut WindowCanvas) -> Result<(), String> {
        // Ignore an old button hit after a shortcut or drop has changed menus.
        if matches!(a, Action::Scan) && self.ui.menu != Some(Menu::Files) {
            return Ok(());
        }
        if matches!(a, Action::Decode) && crate::engine::isolated::enabled() {
            self.msg = view::DECODE_UNAVAILABLE.into();
            return Ok(());
        }
        let page = self.ui.page;
        let old = self.ui.menu.take();
        self.ui.page = 0;
        if old == Some(Menu::Playlist) && !matches!(a, Action::Keep | Action::Playlist(_)) {
            self.ui.pending_playlist = None;
        }

        self.dispatch(a, c, old, page)?;
        // The sound can be paused or moved while it is compared.
        if old == Some(Menu::Sound) && matches!(a, Action::Key(_) | Action::Skip(_)) {
            self.ui.menu = old
        }
        if self.ui.menu != old {
            self.ui.focus = None
        }
        Ok(())
    }

    fn dispatch(
        &mut self,
        a: Action,
        c: &mut WindowCanvas,
        old: Option<Menu>,
        page: usize,
    ) -> Result<(), String> {
        use Action as A;
        match a {
            A::Menu(m) => self.open_menu(m, old),
            A::Playlist(_) | A::Scan | A::Keep | A::Slide(_) | A::Line | A::Beside(_) => {
                self.menu_action(a, old, page)
            }
            A::Tab(_)
            | A::CloseTab(_)
            | A::Sort(_)
            | A::Watch
            | A::Filter(_)
            | A::Name(_)
            | A::Store(_)
            | A::Saved(_)
            | A::Mark(_) => self.library_action(a),
            A::AddAddress | A::Browse(_) | A::Back | A::Connect(_) | A::Buffer => {
                self.network_action(a)
            }
            A::Sound(_) | A::Channels(_) | A::Device(_) | A::Audio(_) => self.audio_action(a, page),
            A::Adjust(_) | A::Card | A::Decode => self.video_action(a, page),
            A::Key(K::F5 | K::F6)
            | A::Style(_)
            | A::Second(_)
            | A::Jump(_)
            | A::Sync(_)
            | A::Subtitle(_) => self.caption_action(a),
            A::Key(K::Y | K::U | K::F) => self.window_action(a, c)?,
            A::Key(_) => self.play_key(a),
            A::Group(_)
            | A::FileType(_)
            | A::ResetSelection
            | A::ApplyDefaults
            | A::CheckUpdate
            | A::InstallUpdate => self.settings_action(a, old),
            A::SelectLook(_)
            | A::Accent(_)
            | A::Size(_)
            | A::SkipMissing
            | A::Remember(_)
            | A::Forget => self.history_action(a),
            A::View(_) | A::ToggleQueue | A::Details | A::Copy => self.view_action(a, c),
            A::Drop(i) if i == self.idx => self.action(A::Remove, c)?,
            A::Drop(_)
            | A::Dialog(_)
            | A::Recent(_)
            | A::DiscButton(_)
            | A::Chapter(_)
            | A::Skip(_)
            | A::Track(_)
            | A::Reload
            | A::Repair(_)
            | A::Clear
            | A::Remove => self.queue_action(a),
            A::Seek | A::Hide | A::Volume => (),
        }
        Ok(())
    }

    fn open_menu(&mut self, m: Menu, old: Option<Menu>) {
        if m == Menu::Devices && old != Some(m) {
            self.refresh_devices();
        }
        if m == Menu::Defaults {
            self.ui.defaults.selected.clear();
            self.ui.defaults.group = 0;
        }
        if m == Menu::Disc {
            self.ui.disc_revision = self.ui.disc_revision.wrapping_add(1);
            (self.ui.disc, self.ui.disc_picture) = self
                .list
                .get(self.idx)
                .map(|p| self.ui.navigation.presentation(p, self.pos))
                .unwrap_or_default();
        }
        if matches!(m, Menu::Library | Menu::Marks | Menu::Saved) {
            self.discover()
        }
        if m == Menu::Bookmark {
            self.ui.lib.input.clear();
        }
        self.ui.append = false;
        if m == Menu::Search {
            self.ui.offset = 0;
            self.ui.facts = false;
            if self.ui.full {
                self.ui.over = Some(false)
            } else {
                self.ui.collapsed = false
            }
        }

        if old != Some(m) {
            self.ui.menu = Some(m)
        }
    }

    fn menu_action(&mut self, a: Action, old: Option<Menu>, page: usize) {
        match a {
            Action::Playlist(choice) if old == Some(Menu::Playlist) => {
                if let Some(batch) = self.ui.pending_playlist.take() {
                    self.finish_playlist(batch, choice);
                }
            }
            Action::Scan => {
                let enabled = !crate::antivirus::enabled();
                crate::antivirus::set(enabled);
                // The next track may already have been buffered under the
                // previous setting. Reopen it under the new scan policy.
                self.next.cancel();
                self.ui.capture.clear_preview();
                if let Some(path) = self.list.get(self.idx) {
                    self.loader.reopen_pending(path);
                }
                self.msg = if enabled {
                    "Scan before playback is on for this session"
                } else {
                    "Scan before playback is off for this session"
                }
                .into();
                self.ui.page = page;
                self.ui.menu = old
            }
            Action::Keep | Action::Slide(_) | Action::Line | Action::Beside(_) => {
                if let Action::Beside(side) = a {
                    self.ui.beside.open = Some(side)
                }
                self.ui.menu = old;
                self.ui.page = page
            }
            Action::Playlist(_) => (),

            _ => unreachable!("wrong menu_action action"),
        }
    }

    fn library_action(&mut self, a: Action) {
        match a {
            Action::Tab(i) => self.switch_tab(i),
            Action::CloseTab(i) => self.close_tab(i),
            Action::Sort(kind) => self.sort_list(kind),
            Action::Watch => self.toggle_watch(),
            Action::Filter(kind) => {
                self.ui.lib.filter = kind;
                self.ui.offset = 0
            }
            Action::Name(smart) => {
                self.ui.lib.smart = smart;
                self.ui.lib.input.clear();
                self.ui.menu = Some(Menu::Name);
            }
            Action::Store(bookmark) => {
                self.msg = match self.save_named(bookmark) {
                    Ok(()) => "Saved".into(),
                    Err(e) => e,
                };
            }
            Action::Saved(i) => {
                if let Err(e) = self.open_saved(i) {
                    self.msg = e
                }
            }
            Action::Mark(i) => {
                if let Some((_, path, t)) = self.ui.lib.marks.get(i).cloned() {
                    self.ingest(vec![path], true);
                    self.ui.lib.pending = Some(t);
                }
            }

            _ => unreachable!("wrong library_action action"),
        }
    }

    fn network_action(&mut self, a: Action) {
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
                let url = url.trim();
                if url.starts_with("rtp://") || url.starts_with("rtsp://") {
                    self.ingest(vec![url.into()], replace)
                } else if url.starts_with("http://") || url.starts_with("https://") {
                    self.ingest(
                        vec![PathBuf::from(if radio {
                            format!("radio+{url}")
                        } else {
                            url.to_owned()
                        })],
                        replace,
                    )
                } else {
                    self.msg = "Enter HTTP, HTTPS, RTP or RTSP".into()
                }
            }
            Action::Buffer => {
                self.ui.buffer = (self.ui.buffer + 1) % 4;
                bear_player::network::set_buffer([256, 1024, 4096, 64][self.ui.buffer]);
                self.ui.menu = Some(Menu::Network);
            }

            _ => unreachable!("wrong network_action action"),
        }
    }

    fn audio_action(&mut self, a: Action, page: usize) {
        match a {
            Action::Sound(control) => {
                self.retune(control);
                self.ui.menu = Some(Menu::Sound);
                self.ui.page = page;
            }
            Action::Channels(n) => {
                self.output(self.device.clone(), n);
                self.ui.history.channels = self.audio.wanted();
                self.store()
            }
            Action::Device(None) => self.output(None, self.audio.wanted()),
            Action::Device(Some(i)) => {
                if let Some(name) = self.ui.output_devices.get(i) {
                    self.output(Some(name.clone()), self.audio.wanted())
                } else {
                    self.msg = "No sound device found".into()
                }
            }
            Action::Audio(i) => {
                if let Some(p) = self.list.get(self.idx) {
                    self.loader.open(p.clone(), i, false);
                }
            }

            _ => unreachable!("wrong audio_action action"),
        }
    }

    fn video_action(&mut self, a: Action, page: usize) {
        match a {
            Action::Adjust(a) => {
                self.repaint(a);
                self.ui.page = page;
                self.ui.menu = Some(Menu::Video);
            }
            Action::Card => {
                self.ui.history.card = !self.ui.history.card;
                self.ui.picture.reset_frame();
                self.ui.generation = self.ui.generation.wrapping_add(1);
                self.ui.page = page;
                self.ui.menu = Some(Menu::Video);
                self.store()
            }
            Action::Decode => {
                self.ui.history.decode = !self.ui.history.decode;
                self.ui.menu = Some(Menu::Video);
                self.ui.page = page;
                if let Some(m) = &mut self.media {
                    m.decode_on_card(self.ui.history.decode)
                }
                if self.media.as_ref().is_some_and(|m| m.video && !m.live) {
                    // What is there was still decoded the other way.
                    self.seek(self.pos)
                }
                self.store()
            }

            _ => unreachable!("wrong video_action action"),
        }
    }

    fn caption_action(&mut self, a: Action) {
        match a {
            Action::Style(setting) => {
                if matches!(setting, captions::Setting::Reset) {
                    self.delay = 0.;
                }
                self.ui.sub.adjust(setting);
                self.ui.menu = Some(Menu::Style);
            }
            Action::Second(n) => {
                self.keep_caption();
                self.ui.sub.second = n;
                self.cc = true;
            }
            Action::Jump(i) => {
                if let Some((a, _, _)) = self.cues.get(i) {
                    self.seek(a * self.ui.sub.rate() + self.delay);
                }
            }
            Action::Sync(i) => {
                if let Some((a, _, _)) = self.cues.get(i) {
                    self.msg = self.ui.sub.align(*a, self.pos, &mut self.delay);
                }
            }
            Action::Key(K::F5 | K::F6) => {
                let t = (self.pos - self.delay) / self.ui.sub.rate();
                let index = if matches!(a, Action::Key(K::F5)) {
                    self.cues
                        .partition_point(|c| c.0 < t - 0.1)
                        .saturating_sub(1)
                } else {
                    self.cues.partition_point(|c| c.0 <= t + 0.001)
                };
                if let Some(cue) = self.cues.get(index) {
                    self.seek(cue.0 * self.ui.sub.rate() + self.delay);
                }
            }
            Action::Subtitle(i) => {
                if let Some((_, v)) = self.ui.captions.get(i) {
                    self.cc = true;
                    self.ui.caption = i;
                    self.cues = v.clone();
                    self.keep_caption();
                }
            }

            _ => unreachable!("wrong caption_action action"),
        }
    }

    fn window_action(&mut self, a: Action, c: &mut WindowCanvas) -> Result<(), String> {
        match a {
            Action::Key(K::Y) => {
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
                    self.ui.pip =
                        Some((window.size(), window.position(), window.is_always_on_top()));
                    self.ui.fit.update(c, self.ui.history.size, true);
                    let window = c.window_mut();
                    let (w, h) = zoom::mini();
                    window.set_size(w, h).map_err(|e| e.to_string())?;
                    window.set_always_on_top(true);
                }
                self.ui.hidden = self.ui.pip.is_some();
            }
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

    fn play_key(&mut self, a: Action) {
        match a {
            Action::Key(K::Z) => {
                self.fade = match self.fade {
                    0 => 1,
                    1 => 3,
                    3 => 5,
                    _ => 0,
                };
                self.seek(self.pos);
                self.msg = format!("Audio crossfade · {} s", self.fade);
            }
            Action::Key(K::I) => {
                self.loader.interval = (self.loader.interval + 1) % 7;
                if self.media.as_ref().is_some_and(|m| m.still) {
                    let paused = !self.playing;
                    self.start(self.idx, false);
                    self.playing = !paused;
                }
                self.msg = format!("Slideshow · {} s per image", self.loader.seconds());
            }
            Action::Key(K::F10) => {
                self.ui.inspector = (self.ui.inspector + 1) % 4;
            }
            Action::Key(K::F7) => {
                if self.ui.compare.active() {
                    self.ui.compare.close();
                    self.msg = "Comparison closed".into()
                } else if self.media.as_ref().is_some_and(|m| m.video) {
                    self.dialog(Dialog::Compare)
                } else {
                    self.msg = "Play a video before comparing".into()
                }
            }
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

    fn settings_action(&mut self, a: Action, old: Option<Menu>) {
        match a {
            Action::Group(group) if old == Some(Menu::Defaults) => {
                self.ui.defaults.group = group;
                self.ui.menu = old;
            }
            Action::FileType(i) if old == Some(Menu::Defaults) => {
                let selected = &mut self.ui.defaults.selected;
                if !selected.insert(i) {
                    selected.remove(&i);
                }
                self.ui.menu = old;
            }
            Action::ResetSelection if old == Some(Menu::Defaults) => {
                self.ui.defaults.selected.clear();
                self.ui.menu = old;
            }
            Action::ApplyDefaults if old == Some(Menu::Defaults) => {
                self.msg = self.ui.defaults.apply();
            }
            Action::CheckUpdate => {
                self.ui.updates.check();
                self.ui.menu = Some(Menu::Updates);
            }
            Action::InstallUpdate if old == Some(Menu::Updates) => {
                self.ui.updates.install();
                self.ui.menu = old;
            }
            Action::Group(_)
            | Action::FileType(_)
            | Action::ResetSelection
            | Action::ApplyDefaults
            | Action::InstallUpdate => (),

            _ => unreachable!("wrong settings_action action"),
        }
    }

    fn history_action(&mut self, a: Action) {
        match a {
            Action::SelectLook(look) => {
                self.ui.history.look = look;
                self.store()
            }
            Action::Accent(i) => {
                self.ui.history.accent = i;
                self.store()
            }
            Action::Size(v) => {
                self.ui.history.size = v;
                self.ui.menu = Some(Menu::Size);
                self.store()
            }
            Action::SkipMissing => {
                self.ui.history.skip = !self.ui.history.skip;
                self.store()
            }
            Action::Remember(on) => {
                if let Err(e) = self.ui.history.remember(on) {
                    self.msg = format!("Settings error · {e}")
                } else if on {
                    self.remember()
                }
                self.ui.menu = Some(Menu::Recent)
            }
            Action::Forget => {
                if let Err(e) = self.ui.history.forget() {
                    self.msg = e.to_string()
                }
            }

            _ => unreachable!("wrong history_action action"),
        }
    }

    fn view_action(&mut self, a: Action, c: &mut WindowCanvas) {
        match a {
            Action::View(v) => {
                self.ui.layout = v;
                self.ui.facts &= v != Layout::Cinema;
                self.ui.collapsed = v == Layout::Cinema
            }
            Action::ToggleQueue | Action::Details if self.ui.full => {
                let facts = matches!(a, Action::Details);
                self.ui.over = Some(facts).filter(|_| self.ui.over != Some(facts));
                self.ui.scroll = 0
            }
            Action::ToggleQueue => {
                // From the details the first press goes back to the queue.
                self.ui.collapsed = !self.ui.collapsed && !self.ui.facts;
                self.ui.facts = false
            }
            Action::Details => {
                self.ui.facts = !self.ui.facts;
                self.ui.scroll = 0
            }
            Action::Copy => {
                if let Some(d) = self.facts() {
                    let clipboard = c.window().subsystem().clipboard();
                    self.msg = match clipboard.set_clipboard_text(&d.text()) {
                        Ok(()) => "Details copied".into(),
                        Err(e) => e,
                    }
                }
            }

            _ => unreachable!("wrong view_action action"),
        }
    }

    fn queue_action(&mut self, a: Action) {
        match a {
            Action::Drop(i) if i < self.list.len() => self.drop_file(i),
            Action::DiscButton(i) => {
                if let Some((_, path, t)) = self.ui.disc.get(i).cloned() {
                    self.ui.navigation.activate(i);
                    self.open_destination(path, t);
                }
            }
            Action::Dialog(d) => self.dialog(d),
            Action::Recent(i) => {
                if let Some((p, _)) = self.ui.history.recent.get(i) {
                    self.ingest(vec![p.clone()], true)
                }
            }
            Action::Chapter(i) => {
                if let Some((t, _)) = self.media.as_ref().and_then(|m| m.chapters.get(i)) {
                    self.seek(*t)
                }
            }
            Action::Reload => self.reload(),
            Action::Repair(choice) => self.mend(choice),
            Action::Clear => self.clear(),
            Action::Remove if !self.list.is_empty() => {
                self.remember();
                let paused = !self.playing;
                self.media = None;
                self.list.remove(self.idx);
                if self.list.is_empty() {
                    self.clear()
                } else {
                    self.load(self.idx.min(self.list.len() - 1));
                    self.playing &= !paused
                }
            }
            Action::Skip(seconds) => self.seek(self.pos + seconds as f64),
            Action::Track(i) => self.load(i),
            Action::Drop(_) | Action::Remove => (),

            _ => unreachable!("wrong queue_action action"),
        }
    }
}

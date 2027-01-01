//! Apply a desktop action and keep menu state in sync.

use super::*;
mod guard;
mod playback;
mod routing;

type Done = Result<(), String>;

impl Player {
    pub(super) fn action(&mut self, a: Action, c: &mut WindowCanvas) -> Done {
        if let Action::RunCommand(i) = a {
            return self.run_command(i, c);
        }
        if self.defer_queue_action(a) || guard::stale(a, self.ui.menu) {
            return Ok(());
        }
        if let Action::Choose(kind, _) = a
            && !self.ui.beside.accepts(kind, self.ui.menu)
        {
            return Ok(());
        }
        self.before_queue_edit(a);
        let page = self.ui.page;
        let old = self.ui.menu.take();
        self.ui.page = 0;
        let keep = matches!(a, Action::Keep | Action::Playlist(_));
        if old == Some(Menu::Playlist) && !keep {
            self.ui.pending_playlist = None;
        }

        self.dispatch(a, c, (old, page))?;
        self.finish_action(a, old);
        Ok(())
    }

    fn before_queue_edit(&mut self, a: Action) {
        use Action::{Clear, Drop, Filter, Remove, Revision, Sort};
        let changed = matches!(a, Clear | Remove | Drop(_) | Sort(_));
        if changed && !self.list.is_empty() {
            self.cancel_import();
            self.record_edit();
        }
        if matches!(a, Drop(_) | Filter(_) | Sort(_) | Revision(_)) {
            self.ui.rows = Default::default();
        }
    }

    fn finish_action(&mut self, a: Action, old: Option<Menu>) {
        if old == Some(Menu::Commands) && matches!(a, Action::Hide) && self.ui.commands.from_guide {
            self.ui.menu = Some(Menu::Guide);
        }
        // The sound can be paused or moved while it is compared.
        let playback = matches!(a, Action::Key(_) | Action::Skip(_));
        if old == Some(Menu::Sound) && playback {
            self.ui.menu = old
        }
        if self.ui.menu != old {
            self.ui.signing_details = false;
            self.let_go();
            self.ui.pressed = false;
            self.ui.editor = Default::default();
            self.close_preview(old);
            self.ui.beside = Default::default();
            self.ui.focus = None
        } else if matches!(a, Action::Choose(..)) {
            self.ui.beside.select(None)
        }
    }

    fn close_preview(&mut self, old: Option<Menu>) {
        if old == Some(Menu::Updates) && self.ui.menu.is_none() {
            self.ui.updates.cancel();
        }
        if old == Some(Menu::Sound) && self.ui.audition.is_some() {
            self.finish_sound(false)
        }
        if old == Some(Menu::Style) {
            self.ui.sub.edit(captions::Edit::Cancel);
        }
    }

    fn library_action(&mut self, a: Action) {
        match a {
            Action::Revision(redo) => self.revision(redo),
            Action::ReopenTab => self.reopen_queue(),
            Action::Tab(i) => self.switch_tab(i),
            Action::CloseTab(i) => self.close_tab(i),
            Action::Sort(kind) => self.sort_list(kind),
            Action::Watch => self.toggle_watch(),
            Action::Filter(kind) => {
                self.ui.lib.filter = kind;
                self.ui.offset = 0
            }
            _ => self.saved_action(a),
        }
    }

    fn saved_action(&mut self, a: Action) {
        match a {
            Action::Name(smart) => {
                self.ui.lib.smart = smart;
                self.ui.lib.input.clear();
                self.ui.menu = Some(Menu::Name);
            }
            Action::Store(bookmark) => {
                self.msg = match self.save_named(bookmark) {
                    Ok(()) => "Saving…".into(),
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
                    self.ingest_at(vec![path], true, Some(t));
                }
            }

            _ => unreachable!("wrong library_action action"),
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
                    self.reopen_video(p.clone(), i);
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
            Action::Decode => self.toggle_decoder(page),
            _ => unreachable!("wrong video_action action"),
        }
    }
}

impl Player {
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
            Action::Group(_)
            | Action::FileType(_)
            | Action::ResetSelection
            | Action::ApplyDefaults => (),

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
                self.store()
            }
            Action::SkipMissing => {
                self.ui.history.skip = !self.ui.history.skip;
                self.store()
            }
            Action::Remember(on) => {
                self.change_recent(on);
                self.ui.menu = Some(Menu::Recent)
            }
            Action::Forget => self.clear_recent(),
            _ => unreachable!("wrong history_action action"),
        }
    }

    fn view_action(&mut self, a: Action, c: &mut WindowCanvas) {
        match a {
            Action::View(v) => {
                self.ui.layout = v;
                self.ui.follow_layout();
                self.ui.facts &= v != Layout::Cinema;
                self.ui.collapsed = v == Layout::Cinema
            }
            Action::ToggleQueue | Action::Details if self.ui.full => {
                let facts = matches!(a, Action::Details);
                let show = self.ui.over != Some(facts);
                self.ui.over = show.then_some(facts);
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
            Action::Copy => self.copy_details(c),
            _ => unreachable!("wrong view_action action"),
        }
    }

    fn copy_details(&mut self, c: &WindowCanvas) {
        let Some(details) = self.facts() else {
            return;
        };
        let clipboard = c.window().subsystem().clipboard();
        self.msg = match clipboard.set_clipboard_text(&details.text()) {
            Ok(()) => "Details copied".into(),
            Err(e) => e,
        };
    }

    fn open_disc_button(&mut self, i: usize) {
        if let Some((_, path, t)) = self.ui.disc.get(i).cloned() {
            self.ui.navigation.activate(i);
            self.open_destination(path, t);
        }
    }

    fn queue_action(&mut self, a: Action) {
        match a {
            Action::Drop(i) if i < self.list.len() => self.drop_file(i),
            Action::DiscButton(i) => self.open_disc_button(i),
            Action::Dialog(d) => self.dialog(d),
            Action::Recent(i) => {
                if let Some((p, _)) = self.ui.history.recent.get(i) {
                    self.ingest(vec![p.clone()], true)
                }
            }
            Action::Chapter(i) => {
                let current = self.media.as_ref();
                if let Some((t, _)) = current.and_then(|m| m.source.chapters.get(i)) {
                    self.seek(*t)
                }
            }
            Action::Reload => self.reload(),
            Action::Repair(choice) => self.mend(choice),
            _ => self.edit_queue(a),
        }
    }

    fn edit_queue(&mut self, a: Action) {
        match a {
            Action::Clear => self.clear(),
            Action::Remove if self.ui.rows.count() > 0 => {
                self.remove_selection();
            }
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
            Action::Track(i) => {
                if i < self.list.len() {
                    self.load(i);
                }
            }
            Action::Drop(_) | Action::Remove => (),
            _ => unreachable!("wrong edit_queue action"),
        }
    }
}

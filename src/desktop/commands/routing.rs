//! Route desktop commands and keep popup selection in sync.
use super::*;
use Action as A;
use Action::{AddAddress, Audio, Back, Browse, Channels, Connect, Device, Sound};
use Action::{ApplyDefaults, CheckUpdate, ReleasePage, ResetSelection};
use Action::{Beside, Field, Keep, Line, Playlist, Scan, Slide};
use Action::{DownloadUpdate, InstallUpdate};

type Output = Result<(), String>;
type Previous = (Option<Menu>, usize);

impl Player {
    pub(super) fn dispatch(
        &mut self,
        a: Action,
        c: &mut WindowCanvas,
        previous: Previous,
    ) -> Output {
        match a {
            A::ReleaseNotes | A::SigningDetails | A::CopyFingerprint => {
                self.publisher_action(a, c, previous);
            }
            A::Choose(kind, i) => self.choose(kind, i),
            A::Edit(edit) => {
                if !self.ui.sub.edit(edit) {
                    self.ui.menu = Some(Menu::Style);
                }
            }
            A::FinishSound(apply) => self.finish_sound(apply),
            A::Preference(value) => {
                // Normal actions dismiss their menu. Preferences keeps its
                // page and draft until Close or a successful OK.
                self.ui.menu = previous.0;
                self.preference(value);
            }
            A::Manual(target) => self.read_manual(target, previous.0),
            A::Menu(m) => self.open_menu(m, previous.0),
            _ => return self.tools(a, c, previous),
        }
        Ok(())
    }

    fn tools(&mut self, a: A, c: &mut WindowCanvas, old: Previous) -> Output {
        match a {
            A::Quit => {
                if self.confirm_exit(false) {
                    self.ui.lib.exit = true;
                }
            }
            A::PasteAddress => self.paste_url(c, old.0),
            A::CloseCurrent => {
                self.action(A::CloseTab(self.ui.lib.place()), c)?;
            }
            A::Navigate(next) => self.navigate_queue(next),
            A::SelectAll => self.select_all(),
            A::CycleAudio => self.next_audio(c)?,
            _ => return self.extras(a, c, old),
        }
        Ok(())
    }

    fn paste_url(&mut self, c: &WindowCanvas, old: Option<Menu>) {
        let clipboard = c.window().subsystem().clipboard();
        if let Ok(text) = clipboard.clipboard_text()
            && text.len() <= 8192
            && text.contains("://")
        {
            self.ui.url = text.trim().to_owned();
        }
        self.open_menu(Menu::Network, old);
    }

    fn extras(&mut self, a: A, c: &mut WindowCanvas, old: Previous) -> Output {
        match a {
            A::PhotoZoom(k) => {
                self.zoom_key(k);
            }
            A::Gallery(value) => self.gallery_action(value),
            A::Pixels => self.actual_pixels(),
            A::Page(n) => self.photo_page(n),
            A::Segment => self.segment_export(),
            A::Analyze(value) => self.analysis_change(value),
            A::OpenDiagnostics => self.open_diagnostics(),
            A::Report => self.export_report(c)?,
            A::Consent(id, session) => self.allow_decoder(id, session),
            _ => return self.route(a, c, old),
        }
        Ok(())
    }

    fn route(&mut self, a: A, c: &mut WindowCanvas, prior: Previous) -> Output {
        let (old, page) = prior;
        match a {
            Playlist(_) | Scan | Field | Keep | Slide(_) | Line | Beside(_) => {
                self.menu_action(a, old, page)
            }
            A::Revision(_)
            | A::ReopenTab
            | A::Tab(_)
            | A::CloseTab(_)
            | A::Sort(_)
            | A::Watch
            | A::Filter(_)
            | A::Name(_)
            | A::Store(_)
            | A::Saved(_)
            | A::Mark(_) => self.library_action(a),
            AddAddress | Browse(_) | Back | Connect(_) => {
                self.network_action(a);
            }
            Sound(_) | Channels(_) | Device(_) | Audio(_) => {
                self.audio_action(a, page);
            }
            A::Adjust(_) | A::Card | A::Decode => self.video_action(a, page),
            _ => return self.route_keys(a, c, old),
        }
        Ok(())
    }

    fn route_keys(
        &mut self,
        a: Action,
        c: &mut WindowCanvas,
        old: Option<Menu>,
    ) -> Result<(), String> {
        match a {
            A::Key(K::F5 | K::F6)
            | A::ResetTiming
            | A::Second(_)
            | A::Jump(_)
            | A::Sync(_)
            | A::Subtitle(_) => self.caption_action(a),
            A::Key(K::Y | K::U | K::F) => self.window_action(a, c)?,
            A::Key(_) => self.play_key(a),
            A::Group(_) | A::FileType(_) | ResetSelection | ApplyDefaults => {
                self.settings_action(a, old)
            }
            CheckUpdate | ReleasePage | DownloadUpdate | InstallUpdate => {
                self.update_action(a);
            }
            _ => return self.route_queue(a, c),
        }
        Ok(())
    }

    fn route_queue(&mut self, a: Action, c: &mut WindowCanvas) -> Output {
        match a {
            A::CancelDecoder(_) => self.ui.menu = Some(Menu::Video),
            A::SelectLook(_)
            | A::Accent(_)
            | A::Size(_)
            | A::SkipMissing
            | A::Remember(_)
            | A::Forget => self.history_action(a),
            A::View(_) | A::ToggleQueue | A::Details | A::Copy => {
                self.view_action(a, c);
            }
            A::Recovery => self.session_toggle(),
            A::RestoreQueue => self.session_restore(),
            A::DiscardQueue => self.session_discard(),
            A::Drop(i) if i == self.idx => self.queue_action(A::Remove),
            A::Seek | A::Interval | A::Hide | A::Volume => (),
            _ => self.queue_action(a),
        }
        Ok(())
    }

    fn open_menu(&mut self, m: Menu, old: Option<Menu>) {
        self.ui.health.action("menu");
        if m == Menu::Guide {
            self.ui.manual.start();
        } else if old == Some(m) {
            return;
        }
        match m {
            Menu::Commands => self.begin_commands(old),
            Menu::Devices | Menu::Audio => self.refresh_devices(),
            Menu::Sound => self.begin_sound(),
            Menu::Style => self.ui.sub.begin_style(),
            Menu::Preferences(_) => self.begin_preferences(),
            Menu::Disc => self.refresh_disc(),
            _ => self.prepare_list(m),
        }
        self.ui.append = false;
        self.ui.menu = Some(m)
    }

    fn prepare_list(&mut self, m: Menu) {
        match m {
            Menu::Defaults => {
                self.ui.defaults.selected.clear();
                self.ui.defaults.group = 0;
            }
            Menu::Library | Menu::Marks | Menu::Saved => self.discover(),
            Menu::Bookmark => self.ui.lib.input.clear(),
            Menu::Search => self.show_search(),
            _ => (),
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
                self.toggle_scan();
                self.ui.page = page;
                self.ui.menu = old
            }
            A::Field | Keep | Slide(_) | Line | Beside(_) => {
                if let Action::Beside(side) = a {
                    self.ui.focus = None;
                    self.ui.beside.select(Some(side))
                }
                self.ui.menu = old;
                self.ui.page = page
            }
            Action::Playlist(_) => (),

            _ => unreachable!("wrong menu_action action"),
        }
    }

    fn refresh_disc(&mut self) {
        self.ui.disc_revision = self.ui.disc_revision.wrapping_add(1);
        (self.ui.disc, self.ui.disc_picture) = self
            .list
            .get(self.idx)
            .map(|p| self.ui.navigation.presentation(p, self.pos))
            .unwrap_or_default();
    }

    fn show_search(&mut self) {
        self.ui.offset = 0;
        self.ui.facts = false;
        if self.ui.full {
            self.ui.over = Some(false)
        } else {
            self.ui.collapsed = false
        }
    }
    fn toggle_scan(&mut self) {
        let enabled = !crate::antivirus::enabled();
        crate::antivirus::set(enabled);
        // The next track may already have been buffered under the
        // previous setting. Reopen it under the new scan policy.
        self.next.cancel();
        self.ui.preload.cancel();
        self.ui.analysis.reset();
        self.ui.capture.clear_preview();
        self.scan_policy_changed(enabled);
        self.msg = if enabled {
            "Scan before playback is on for this session"
        } else {
            "Scan before playback is off for this session"
        }
        .into();
    }
}

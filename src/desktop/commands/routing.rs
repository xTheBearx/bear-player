//! Route desktop commands and keep popup selection in sync.
use super::*;
use Action as A;
use Action::{Audio, Browse, Buffer, Channels, Connect, Device};
use Action::{Beside, Keep, Line, Playlist, Scan, Slide};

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
            A::Preference(value) => self.preference(value),
            A::Gallery(value) => self.gallery_action(value),
            A::Pixels => self.actual_pixels(),
            A::Page(n) => self.photo_page(n),
            A::Segment => self.segment_export(),
            A::Analyze(value) => self.analysis_change(value),
            A::Report => self.export_report(c)?,
            A::Consent(id, session) => self.allow_decoder(id, session),
            A::Menu(m) => self.open_menu(m, previous.0),
            _ => return self.route_controls(a, c, previous),
        }
        Ok(())
    }

    fn route_controls(
        &mut self,
        a: Action,
        c: &mut WindowCanvas,
        (old, page): Previous,
    ) -> Result<(), String> {
        match a {
            Playlist(_) | Scan | Keep | Slide(_) | Line | Beside(_) => {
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
            A::AddAddress | Browse(_) | A::Back | Connect(_) | Buffer => {
                self.network_action(a);
            }
            A::Sound(_) | Channels(_) | Device(_) | Audio(_) => {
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
            A::Drop(i) if i == self.idx => self.action(A::Remove, c)?,
            A::Seek | A::Interval | A::Hide | A::Volume => (),
            _ => self.queue_action(a),
        }
        Ok(())
    }

    fn open_menu(&mut self, m: Menu, old: Option<Menu>) {
        self.ui.health.action("menu");
        if m == Menu::Devices && old != Some(m) {
            self.refresh_devices();
        }
        if m == Menu::Defaults {
            self.ui.defaults.selected.clear();
            self.ui.defaults.group = 0;
        }
        if m == Menu::Disc {
            self.refresh_disc();
        }
        if matches!(m, Menu::Library | Menu::Marks | Menu::Saved) {
            self.discover()
        }
        if m == Menu::Bookmark {
            self.ui.lib.input.clear();
        }
        self.ui.append = false;
        if m == Menu::Search {
            self.show_search();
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
                self.toggle_scan();
                self.ui.page = page;
                self.ui.menu = old
            }
            Keep | Slide(_) | Line | Beside(_) => {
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

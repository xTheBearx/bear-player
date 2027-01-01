//! Reflect command prerequisites before offering a keyboard or click target.
use super::*;
use Action as A;
use dials::Side;

impl Player {
    pub(in crate::desktop) fn command_enabled(&self, action: Action) -> bool {
        let current = self.list.get(self.idx);
        let local = current.is_some_and(|path| !bear_player::network::remote(path));
        if self.ui.asking.is_some() && matches!(action, A::Dialog(_)) {
            return false;
        }
        match action {
            A::Gallery(_) => current.is_some_and(|path| gallery::local(path)),
            A::Watch => local || self.ui.watch.root.is_some(),
            A::Segment => self.can_export_segment(),
            A::Analyze(change) => self.can_analyze(change),
            _ => self.file_command_enabled(action, current.is_some(), local),
        }
    }

    fn file_command_enabled(&self, action: Action, current: bool, local: bool) -> bool {
        let repair = local && !self.ui.mend.busy();
        match action {
            A::Repair(mend::Choice::PlanBatch) => !self.list.is_empty() && !self.ui.mend.busy(),
            A::Dialog(Dialog::Healthy) | A::Repair(_) => repair,
            A::Menu(Menu::Hevc(mend::Prompt::Choose(_))) => repair,
            A::Dialog(Dialog::Subtitle) | A::Reload | A::Details | A::Beside(Side::This) => current,
            _ => self.queue_command_enabled(action),
        }
    }

    fn queue_command_enabled(&self, action: Action) -> bool {
        let any = !self.list.is_empty();
        let history = &self.ui.history;
        match action {
            A::Sort(_) => self.list.len() > 1,
            A::CloseCurrent | A::Navigate(_) => self.ui.lib.following() != self.ui.lib.place(),
            A::Clear | A::Remove | A::SelectAll | A::Dialog(Dialog::Save) => any,
            A::Name(_) | A::Menu(Menu::Bookmark) => any && history.file.is_some(),
            A::Forget => history.leftover || !history.recent.is_empty(),
            A::Beside(Side::List(Menu::Continue)) => history.recent.iter().any(|v| v.1 > 0.),
            A::Menu(Menu::Marks | Menu::Saved) => history.file.is_some(),
            _ => self.media_command_enabled(action),
        }
    }

    fn media_command_enabled(&self, action: Action) -> bool {
        let media = self.media.as_ref();
        let video = media.is_some_and(|m| m.source.video);
        let chapters = media.is_some_and(|m| !m.source.chapters.is_empty());
        match action {
            A::Key(k) => self.key_enabled(k, video, chapters),
            A::Beside(Side::List(Menu::Chapters)) => chapters,
            A::Beside(Side::List(Menu::Secondary)) => self.ui.captions.len() > 1,
            A::CycleAudio => media.is_some_and(|m| m.audio_tracks() > 1),
            A::Skip(_) => media.is_some_and(|m| !m.source.live && !m.source.still),
            A::Menu(Menu::Find | Menu::Align) => !self.cues.is_empty(),
            A::Slide(_) | A::Adjust(_) => video,
            _ => true,
        }
    }

    fn key_enabled(&self, key: K, video: bool, chapters: bool) -> bool {
        match key {
            K::Space | K::S => !self.list.is_empty(),
            K::N | K::P => self.list.len() > 1,
            K::F5 | K::F6 => !self.cues.is_empty(),
            K::PageUp | K::PageDown => chapters,
            K::LeftBracket | K::RightBracket => self.media.is_some() && !self.is_still(),
            K::Backslash => self.marks != [None, None],
            _ => self.video_key_enabled(key, video),
        }
    }

    fn video_key_enabled(&self, key: K, video: bool) -> bool {
        match key {
            K::F7 => video || self.ui.compare.active(),
            K::F8 | K::F9 => self.can_export_frame(),
            K::Period | K::Comma => video && !self.is_still(),
            _ => true,
        }
    }
}

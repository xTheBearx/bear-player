//! Match the native frame to the applied palette, independently of video overlays.
use super::Desktop;
#[cfg(test)]
use super::Look;

impl Desktop {
    pub(in crate::desktop) fn refresh_appearance(&self) {
        if let Some(wake) = &self.appearance {
            // A pending wake already covers later settings changes.
            let _ = wake.try_send(());
        }
    }

    #[cfg(windows)]
    pub(in crate::desktop) fn sync_title_bar(&mut self, window: &sdl2::video::Window) {
        use super::{system, windows};
        if let Some(dark) = self.title_bar_change(system::light(), windows::high_contrast()) {
            windows::set_title_bar(window, dark);
        }
    }

    // A Windows contrast theme owns the frame even for a fixed player theme.
    pub(in crate::desktop) fn title_bar_change(
        &mut self,
        light: bool,
        high_contrast: bool,
    ) -> Option<bool> {
        let dark = !high_contrast && !self.history.look.is_light(light);
        (self.title_bar_dark.replace(dark) != Some(dark)).then_some(dark)
    }
}

#[test]
fn first_show_and_switches_follow_the_saved_look_only_once() {
    for (look, dark) in [
        (Look::Light, false),
        (Look::Dark, true),
        (Look::Contrast, true),
    ] {
        let mut ui = Desktop::default();
        ui.history.look = look;
        assert_eq!(ui.title_bar_change(dark, false), Some(dark));
        ui.full = true;
        ui.history.accent = Some(1);
        assert_eq!(ui.title_bar_change(!dark, false), None);
        ui.history.look = if dark { Look::Light } else { Look::Dark };
        assert_eq!(ui.title_bar_change(dark, false), Some(!dark));
        assert_eq!(ui.title_bar_change(dark, false), None);
    }
}

#[test]
fn follow_system_tracks_changes_and_honors_windows_contrast() {
    let mut ui = Desktop::default();
    ui.history.look = Look::System;
    assert_eq!(ui.title_bar_change(true, false), Some(false));
    assert_eq!(ui.title_bar_change(false, false), Some(true));
    assert_eq!(ui.title_bar_change(false, true), Some(false));
    ui.history.look = Look::Dark;
    assert_eq!(ui.title_bar_change(true, true), None);
    assert_eq!(ui.title_bar_change(true, false), Some(true));
    ui.history.look = Look::System;
    assert_eq!(ui.title_bar_change(true, false), Some(false));
}

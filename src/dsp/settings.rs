//! Save the adjustable audio controls independently of decoder and meter state.

use super::Sound;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Profile {
    fine: bool,
    settings: [[i8; 31]; 2],
    bass: i8,
    treble: i8,
    level: bool,
    dynamics: usize,
    replay: bool,
    delay: i32,
    spectrum: bool,
}

impl Sound {
    pub(crate) fn profile(&self) -> Profile {
        Profile {
            fine: self.fine,
            settings: self.settings,
            bass: self.bass,
            treble: self.treble,
            level: self.level,
            dynamics: self.dynamics,
            replay: self.replay,
            delay: self.delay,
            spectrum: self.spectrum,
        }
    }

    /// The stream may have advanced to another sample rate or track while
    /// the user was listening. Retune the current stream in place.
    pub(crate) fn restore_profile(&mut self, original: Profile, rate: f32) {
        self.fine = original.fine;
        self.settings = original.settings;
        self.bass = original.bass;
        self.treble = original.treble;
        self.level = original.level;
        self.dynamics = original.dynamics;
        self.replay = original.replay;
        self.delay = original.delay;
        self.spectrum = original.spectrum;
        self.tune(rate);
    }
}

#[test]
fn undo_reset_restores_both_curves_and_effects_on_the_current_track() {
    use super::Control::*;
    let mut sound = Sound::default();
    let gains = [Gain(5, 3), Bands(true), Gain(17, -5), Bass(4), Treble(-2)];
    let effects = [Dynamics(2), Level, Replay, Spectrum, Delay(-750)];
    for control in gains.into_iter().chain(effects) {
        sound.adjust(control);
    }
    let profile = sound.profile();
    sound.adjust(Reset);
    sound.set_track(-6.);
    let current_gain = sound.tag_gain;
    sound.ear.listen(true);
    sound.restore_profile(profile, 44100.);
    assert_eq!(sound.band(17), -5);
    assert!(sound.response(1000., 44100.) < -4.);
    assert_eq!(sound.tag_gain, current_gain);
    assert!(sound.ear.on && sound.level && sound.replay && sound.spectrum);
    assert_eq!((sound.dynamics, sound.delay), (2, -750));
    assert_eq!((sound.bass, sound.treble), (4, -2));
    sound.adjust(Bands(false));
    assert_eq!(sound.band(5), 3);
}

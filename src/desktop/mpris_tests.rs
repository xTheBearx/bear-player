//! Exercise MPRIS and tray callbacks without a desktop bus.

use super::*;

#[test]
fn playback_status_distinguishes_stop_from_pause_at_zero() {
    for (playing, stopped, expected) in [
        (false, true, "Stopped"),
        (false, false, "Paused"),
        (true, false, "Playing"),
    ] {
        let state = State {
            playing,
            stopped,
            loaded: true,
            can_play: true,
            ..Default::default()
        };
        assert_eq!(status(&state), expected);
    }
    assert_eq!(status(&State::default()), "Stopped");
    assert!(metadata(&State::default()).is_empty());
}
#[test]
fn tray_and_transport_commands_preserve_order() {
    let shared = Shared::default();
    let (tray, player) = (Tray(shared.clone()), Transport(shared.clone()));
    tray.activate(0, 0);
    tray.secondary_activate(0, 0);
    player.play_pause();
    player.next();
    player.previous();
    player.stop();
    let events = std::mem::take(&mut shared.desk().commands);
    assert!(matches!(
        events.as_slice(),
        [
            Command::ToggleWindow,
            Command::Toggle,
            Command::Toggle,
            Command::Next,
            Command::Previous,
            Command::Stop
        ]
    ));
}
#[test]
fn scroll_position_and_volume() {
    let (mut native, player) = transport();
    let shared = native.shared.clone();
    let tray = Tray(shared.clone());
    let mut volume = 0.5;
    for delta in [120, 120, -120, 120] {
        tray.scroll(delta, "vertical".into());
        let event = shared.desk().commands.pop();
        let Some(Command::AdjustVolume(step)) = event else {
            panic!()
        };
        volume += step;
    }
    assert!((volume - 0.6).abs() < 1e-6);
    let path = "/org/mpris/MediaPlayer2/track/3";
    player.set_position(path.try_into().unwrap(), 12_345_000);
    let Some(Command::Position(id, t)) = shared.desk().commands.pop() else {
        panic!()
    };
    assert_eq!((id.as_str(), t), (path, 12.345));
    // A value that was set is there at once, and stays until the window
    // has taken it over.
    assert!(player.set_volume(f64::NAN).is_err());
    player.set_volume(7.).unwrap();
    player.set_rate(0.1).unwrap();
    assert_eq!(native.tick(&State::default()).len(), 2);
    assert_eq!((player.volume(), player.rate()), (1.5, 0.5));
    assert!(native.tick(&State::default()).is_empty());
    assert_eq!(player.volume(), 0.);
}

fn transport() -> (Native, Transport) {
    let shared = Shared::default();
    let player = Transport(shared.clone());
    let (_, ended) = mpsc::channel();
    let native = Native {
        shared,
        old: State::default(),
        ended,
    };
    (native, player)
}

#[test]
fn held_pictures_report_metadata_without_a_seek_bar() {
    let (mut native, player) = transport();
    let mut state = State {
        title: "Bear Player".into(),
        track: "/org/mpris/MediaPlayer2/track/3".into(),
        loaded: true,
        can_play: true,
        next: true,
        speed: 1.,
        ..Default::default()
    };
    assert!(native.tick(&state).is_empty());
    assert_eq!(player.playback_status(), "Paused");
    assert!(player.can_play() && player.can_go_next());
    assert!(!player.can_seek());
    let metadata = player.metadata();
    assert_eq!(metadata["xesam:title"], Variant::from("Bear Player"));
    assert_eq!(metadata["mpris:length"], Variant::from(0_i64));
    let track = ObjectPath::try_from(state.track.as_str()).unwrap();
    assert_eq!(metadata["mpris:trackid"], Variant::from(track));

    state.length = 5_000_000;
    state.playing = true;
    assert!(native.tick(&state).is_empty());
    assert_eq!(player.playback_status(), "Playing");
    assert_eq!(player.rate(), 1.);
    let timed = player.metadata();
    assert_eq!(timed["mpris:length"], Variant::from(state.length));
    assert!(!player.can_seek());
}

#[test]
fn seek_commands_and_notifications_use_microseconds() {
    let (mut native, player) = transport();
    let mut state = State {
        loaded: true,
        seek: true,
        length: 30_000_000,
        ..Default::default()
    };
    assert!(native.tick(&state).is_empty());
    assert!(player.can_seek());
    player.play();
    player.seek(-1_500_000);
    player.pause();
    let commands = native.tick(&state);
    let events = commands.as_slice();
    let [Command::Play, Command::Jump(delta), Command::Pause] = events else {
        panic!("Lost or reordered media commands");
    };
    assert_eq!(*delta, -1.5);

    state.position = 12_345_000;
    assert!(native.tick(&state).is_empty());
    assert_eq!(player.position(), state.position);
    assert_eq!(native.shared.desk().seeked.take(), Some(state.position));
    // Normal progress after the jump must not emit another seek signal.
    state.position += 20_000;
    assert!(native.tick(&state).is_empty());
    assert_eq!(player.position(), state.position);
    assert!(native.shared.desk().seeked.is_none());
}

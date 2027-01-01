//! Verify routing, filter response, loudness and time stretching.

use super::*;

#[test]
fn boost_does_not_cut_off() {
    let wave = |i: usize, hz: f64| (i as f64 * hz * std::f64::consts::TAU / 48000.).sin() as f32;
    // Soft sound becomes louder by exactly that much.
    let mut boost = Boost::default();
    for i in 0..48000 {
        let x = wave(i, 440.) * 0.6;
        let y = boost.apply(Now::stereo([x; 2]), 1.5, 48000.);
        assert!((y.x[0] - x * 1.5).abs() < 1e-6)
    }
    // Up to 100 % nothing changes.
    let x = Now::stereo([0.9, -0.3]);
    assert_eq!(boost.apply(x, 1., 48000.), x);
    // A loud tone keeps its shape.
    for hz in [40., 440., 5000.] {
        let mut boost = Boost::default();
        for i in 0..96000 {
            let y = boost.apply(Now::stereo([wave(i, hz); 2]), 1.5, 48000.).x[0];
            assert!(y.abs() <= 1.);
            assert!(i < 4800 || (y - wave(i, hz)).abs() < 0.005, "{hz} {i}")
        }
    }
}

#[test]
fn audio_modes() {
    let mut dsp = Sound::default();
    dsp.adjust(Control::Bands(true));
    dsp.adjust(Control::Gain(17, 6));
    dsp.adjust(Control::Spectrum);
    dsp.reset(48000.);
    let mut peak = 0f32;
    for i in 0..4800 {
        let x = (std::f32::consts::TAU * 1000. * i as f32 / 48000.).sin() * 0.2;
        let y = dsp.process(Now::stereo([x, x]), 48000.);
        peak = peak.max(y.x[0]);
    }
    assert!((peak - 0.4).abs() < 0.02);
    assert!(dsp.bars[17] > dsp.bars[5]);
    dsp.adjust(Control::Reset);
    dsp.adjust(Control::Level);
    dsp.adjust(Control::Dynamics(2));
    dsp.reset(48000.);
    let mut y = 0.;
    for _ in 0..48000 {
        y = dsp.process(Now::stereo([1.; 2]), 48000.).x[0];
    }
    assert!(y > 0. && y < 0.4);
}
#[test]
fn every_channel_keeps_its_place() {
    let x = Now {
        x: std::array::from_fn(|i| (i + 1) as f32 / 10.),
        wide: true,
    };
    let play = |channels: u8| {
        let mut data = vec![];
        let x = Now {
            x: fold(x.x, channels),
            wide: true,
        };
        let x = Boost::default().apply(Sound::default().process(x, 48000.), 1., 48000.);
        route(x, channels, true, &mut data);
        data
    };
    assert_eq!(play(8), x.x);
    let six = play(6);
    // What is louder than possible is held back in all of them alike.
    let scale = six[0] / x.x[0];
    let side = |i: usize| (x.x[i + 2] + x.x[i] * std::f32::consts::FRAC_1_SQRT_2) * scale;
    let want = [0.1, 0.2, 0.3, 0.4].map(|v| v * scale);
    assert!((six[5] - 1.).abs() < 1e-6 && (six[4] - side(4)).abs() < 1e-6);
    assert!(six.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6));
    check_independent_filters(x)
}

fn check_independent_filters(x: Now) {
    let mut dsp = Sound::default();
    dsp.adjust(Control::Bass(6));
    dsp.reset(48000.);
    let mut y = x;
    for _ in 0..48000 {
        y = dsp.process(x, 48000.)
    }
    assert!(y.x.iter().zip(x.x).all(|(a, b)| (a - b).abs() < 0.01));
}
#[test]
fn tuning_leaves_no_gap() {
    let mut dsp = Sound::default();
    dsp.adjust(Control::Bass(6));
    dsp.reset(48000.);
    let mut last = 0f32;
    let mut step = 0f32;
    for i in 0..48000 {
        if i % 4800 == 0 {
            dsp.adjust(Control::Bass(6 - (i / 4800) as i8));
            dsp.tune(48000.)
        }
        let x = (std::f32::consts::TAU * 90. * i as f32 / 48000.).sin() * 0.2;
        let y = dsp.process(Now::stereo([x, x]), 48000.).x[0];
        step = step.max((y - last).abs());
        last = y
    }
    // As steep as the loudest wave itself, and no more.
    assert!(
        step < 0.4 * std::f32::consts::TAU * 90. / 48000. * 1.5,
        "{step}"
    );
}
#[test]
fn response_is_what_the_filters_do() {
    let mut dsp = Sound::default();
    dsp.adjust(Control::Bands(true));
    for (i, v) in [(10, 9), (11, 6), (17, -8), (25, 12)] {
        dsp.adjust(Control::Gain(i, v))
    }
    dsp.adjust(Control::Bass(-5));
    dsp.adjust(Control::Treble(4));
    for hz in [60., 200., 230., 900., 1000., 6300., 15000.] {
        dsp.reset(48000.);
        let (mut before, mut after) = (0., 0.);
        for i in 0..96000 {
            let x = (std::f32::consts::TAU * (hz * i as f32 / 48000.).fract()).sin() * 0.1;
            let y = dsp.process(Now::stereo([x, x]), 48000.).x[0];
            if i >= 48000 {
                before += (x * x) as f64;
                after += (y * y) as f64
            }
        }
        let real = 10. * (after / before).log10() as f32;
        let said = dsp.response(hz, 48000.);
        assert!((real - said).abs() < 0.1, "{hz} {real} {said}");
    }
}

#[test]
fn gain_fields() {
    assert_eq!(parse_gain(b"REPLAYGAIN_TRACK_GAIN=-7.35 dB"), Some(-7.35));
    assert_eq!(parse_gain(b"replaygain_track_gain\0+3.2 dB"), Some(3.2));
}

#[test]
fn pitch_at_different_speeds() {
    for speed in [0.25, 0.5, 1., 1.5, 2., 3.] {
        let mut synth = Stretch::default();
        let mut prev = 0.;
        let mut rises = 0;
        for i in 0..24000 {
            let x = synth
                .next(i as f64 * speed / 48000., speed, (44100, 48000), |j| {
                    Some([(j as f64 * std::f64::consts::TAU * 440. / 44100.).sin() as f32; 8])
                })
                .unwrap()[0];
            if prev < 0. && x >= 0. {
                rises += 1
            }
            prev = x;
        }
        assert!((218..=221).contains(&rises), "{speed}x {rises}");
    }
}

#[test]
fn stereo_routing_uses_only_requested_channels() {
    for n in [1, 2, 6, 8] {
        let mut data = vec![];
        route(Now::stereo([1., -1.]), n, true, &mut data);
        assert_eq!(data.len(), n as usize);
        assert!(n < 6 || data[n as usize - 1] != 0.);
        data.clear();
        route(Now::stereo([1., -1.]), n, false, &mut data);
        assert_eq!(data.len(), n as usize);
        assert!(data.iter().skip(2).all(|v| *v == 0.));
    }
}

#[test]
fn interpolation_stops_at_the_end_and_holds_the_last_sample() {
    let source = |i| [[0.; 8], [1.; 8]].get(i).copied();
    assert_eq!(interpolate(&source, -0.25), None);
    assert_eq!(interpolate(&source, 0.25), Some([0.25; 8]));
    assert_eq!(interpolate(&source, 1.75), Some([1.; 8]));
    assert_eq!(interpolate(&source, 2.), None);
}

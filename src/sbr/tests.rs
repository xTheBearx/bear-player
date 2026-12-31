//! Small, deterministic SBR payloads for coupled gains and frame state.

use super::*;
use crate::bits::Writer;

fn coupled() -> Vec<u8> {
    let mut w = Writer::default();
    // At 48 kHz the final linear high band covers bins 19 and 20.
    w.flag(true)
        .flag(false)
        .put(4, 4)
        .put(4, 0)
        .put(3, 7)
        .put(2, 0);
    w.flag(true).flag(false).put(2, 0).flag(false).put(2, 0);
    // One shared fixed envelope, no deltas, no inverse filtering.
    w.flag(false).flag(true).put(5, 0).put(4, 0).put(2, 0);
    // Equal balance, then no tonal or extension data.
    w.put(7, 0).put(5, 0).put(6, 12).put(5, 6).put(3, 0);
    w.data
}

#[test]
fn one_coupled_band_preserves_balance_and_noise_phase() {
    let mut decoder = Sbr::default();
    let bytes = coupled();
    let mut r = Bits::new(&bytes);
    let data = decoder.parse(&mut r, 48000, 2).unwrap();
    assert_eq!(r.pos, 61);
    let h = decoder.header.as_ref().unwrap();
    assert_eq!(h.high, [19, 21]);
    assert_eq!(h.source[19..21], [9, 10]);
    for d in &data {
        assert_eq!(d.grid.edges, [0, 32]);
        assert_eq!(d.energy[0][19..21], [64.; 2]);
        assert_eq!(d.noise[0][19..21], [64.; 2]);
    }
    let (samples, stereo) = decoder.apply(
        Some(data),
        &[[0.; 2]; 1024],
        Output {
            pair: true,
            spread: false,
            half: false,
        },
    );
    assert!(!stereo);
    assert_eq!(samples.len(), 2048);
    assert!(samples.iter().all(|p| p[0] == p[1] && p[0].is_finite()));
    assert_eq!(decoder.banks[0].seed, 64);
    assert_eq!(decoder.banks[1].clock, 32);
}

#[test]
fn incomplete_coupled_payload_and_oversized_grid_are_rejected() {
    let bytes = coupled();
    for end in 0..61 {
        let mut r = Bits {
            data: &bytes,
            pos: 0,
            end,
        };
        assert!(Sbr::default().parse(&mut r, 48000, 2).is_none());
    }
    assert!(Grid::parse(&mut Bits::new(&[0b00110000])).is_none());
    assert!(Grid::parse(&mut Bits::new(&[0xff; 2])).is_none());
}

#[test]
fn neutral_parametric_stereo_has_equal_channels_across_frames() {
    let mut stereo = ps::Stereo::default();
    let slots = vec![[[0.25, -0.125]; 64]; 38];
    for _ in 0..2 {
        let mut r = Bits::new(&[0]);
        stereo.parse(&mut r).unwrap();
        assert_eq!(r.pos, 4);
        let [l, r] = stereo.process(&slots);
        assert_eq!(l, r);
        assert_eq!(l[31][63], slots[31][63]);
    }
}

#[test]
fn half_rate_passthrough_retains_core_frame_length() {
    let mut decoder = Sbr::default();
    let output = Output {
        pair: false,
        spread: true,
        half: true,
    };
    let (samples, stereo) = decoder.apply(None, &[[0.25, 0.]; 1024], output);
    assert!(!stereo);
    assert_eq!(samples.len(), 1024);
    assert!(samples.iter().all(|p| p[1] == 0. && p[0].is_finite()));
    assert!(samples.iter().any(|p| p[0] != 0.));
}

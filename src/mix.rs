// Stereo downmix shared by every codec. ITU-R BS.775 coefficients: front
// channels keep unity gain, centre and surround are 3 dB down, a single rear
// centre is split again and the LFE channel is dropped. The matrix is scaled
// so that full scale on every channel cannot clip.
use crate::surround::{Full, Mixed};
/// Speaker positions are the bit numbers of a WAVE channel mask.
pub(crate) type Speaker = u8;
pub(crate) const FL: Speaker = 0;
pub(crate) const FR: Speaker = 1;
pub(crate) const FC: Speaker = 2;
pub(crate) const LFE: Speaker = 3;
pub(crate) const BL: Speaker = 4;
pub(crate) const BR: Speaker = 5;
pub(crate) const FLC: Speaker = 6;
pub(crate) const FRC: Speaker = 7;
pub(crate) const BC: Speaker = 8;
pub(crate) const SL: Speaker = 9;
pub(crate) const SR: Speaker = 10;
/// Unknown or silent channel.
pub(crate) const NONE: Speaker = 255;
const SIDE: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// What a channel adds to the stereo mix and to each speaker.
pub(crate) type Gains = Mixed;
pub(crate) const LEFT: Gains = [1., 0., 0., 0., 0., 0., 0., 0., 0., 0.];
pub(crate) const RIGHT: Gains = [0., 1., 0., 0., 0., 0., 0., 0., 0., 0.];
pub(crate) const BOTH: Gains = [1., 1., 0., 0., 0., 0., 0., 0., 0., 0.];

/// Unscaled contribution of a speaker to the left and right outputs.
pub(crate) fn gain(s: Speaker) -> [f32; 2] {
    match s {
        FL | FLC => [1., 0.],
        FR | FRC => [0., 1.],
        FC => [SIDE; 2],
        // Rear, side and height channels of either side.
        BL | SL | 12 | 15 => [SIDE, 0.],
        BR | SR | 14 | 17 => [0., SIDE],
        BC | 11 | 13 | 16 => [0.5; 2],
        _ => [0.; 2],
    }
}
/// Fold overhead channels toward the nearest pair of speakers.
fn height(s: Speaker) -> &'static [(usize, f32)] {
    match s {
        11 | 13 => &[(0, 0.5), (1, 0.5)],
        12 => &[(0, SIDE)],
        14 => &[(1, SIDE)],
        15 => &[(4, SIDE)],
        16 => &[(4, 0.5), (5, 0.5)],
        17 => &[(5, SIDE)],
        _ => &[],
    }
}
/// Its share of each of the speakers of `surround::Full`.
fn spot(s: Speaker) -> Full {
    let mut v = [0.; 8];
    // The first six mask positions match the surround layout directly.
    if s <= BR {
        v[s as usize] = 1.;
        return v;
    }
    let list: &[(usize, f32)] = match s {
        FLC => &[(0, 1.)],
        FRC => &[(1, 1.)],
        BC => &[(4, SIDE), (5, SIDE)],
        SL => &[(6, 1.)],
        SR => &[(7, 1.)],
        _ => height(s),
    };
    for &(i, x) in list {
        v[i] = x
    }
    v
}
pub(crate) fn gains(s: Speaker) -> Gains {
    let (pair, spots) = (gain(s), spot(s));
    std::array::from_fn(|i| if i < 2 { pair[i] } else { spots[i - 2] })
}
/// With a single pair of speakers behind the listener, that is the side pair.
pub(crate) fn beside(v: &mut Mixed) {
    (v[8], v[9]) = (v[6], v[7]);
    (v[6], v[7]) = (0., 0.)
}
/// Whether there is more than stereo sound.
pub(crate) fn wide(weights: &[Gains]) -> bool {
    weights.iter().any(|w| w[2..] != [0.; 8])
}
/// Attenuation which keeps the louder output of a set of gains within unity.
pub(crate) fn headroom(gains: impl Iterator<Item = [f32; 2]>) -> f32 {
    let sum = gains.fold([0f32; 2], |a, g| [a[0] + g[0], a[1] + g[1]]);
    1. / sum[0].max(sum[1]).max(1.)
}
pub(crate) fn weights(speakers: &[Speaker]) -> Vec<Gains> {
    // A lone channel is mono whatever its position is called.
    if let [_] = speakers {
        return vec![BOTH];
    }
    let scale = headroom(speakers.iter().map(|&s| gain(s)));
    let stereo = speakers.iter().all(|&s| s <= FR || s == NONE);
    let sides = speakers.iter().any(|s| matches!(*s, SL | SR));
    let one = |&s: &Speaker| {
        let mut v = gains(s);
        if stereo {
            v[2..].fill(0.)
        } else if !sides {
            beside(&mut v)
        }
        v[0] *= scale;
        v[1] *= scale;
        v
    };
    speakers.iter().map(one).collect()
}
/// Channel order of WAVE and most PCM files without a mask.
pub(crate) fn wave_order(channels: usize) -> &'static [Speaker] {
    match channels {
        1 => &[FC],
        2 => &[FL, FR],
        3 => &[FL, FR, LFE],
        4 => &[FL, FR, FC, BC],
        5 => &[FL, FR, FC, BL, BR],
        6 => &[FL, FR, FC, LFE, BL, BR],
        7 => &[FL, FR, FC, LFE, BC, SL, SR],
        8 => &[FL, FR, FC, LFE, BL, BR, SL, SR],
        _ => &[],
    }
}
/// Speakers of a WAVE channel mask, lowest bit first. Channels beyond the
/// mask have no position and a missing mask selects the usual order.
pub(crate) fn mask_order(mask: usize, channels: usize) -> Vec<Speaker> {
    let mut v: Vec<_> = match (mask, channels) {
        (0, ..=8) => return wave_order(channels).to_vec(),
        (0, _) => vec![FL, FR],
        _ => (0..18).filter(|b| mask >> b & 1 != 0).collect(),
    };
    v.resize(channels, NONE);
    v
}
/// Channel order of Vorbis I section 4.3.9, which RFC 7845 adopts for Opus.
pub(crate) fn vorbis_order(channels: usize) -> &'static [Speaker] {
    match channels {
        1 => &[FC],
        2 => &[FL, FR],
        3 => &[FL, FC, FR],
        4 => &[FL, FR, BL, BR],
        5 => &[FL, FC, FR, BL, BR],
        6 => &[FL, FC, FR, BL, BR, LFE],
        7 => &[FL, FC, FR, SL, SR, BC, LFE],
        8 => &[FL, FC, FR, SL, SR, BL, BR, LFE],
        _ => &[],
    }
}
#[test]
fn downmix_never_clips() {
    for n in 1..=8 {
        for order in [wave_order(n), vorbis_order(n)] {
            assert_eq!(order.len(), n);
            let w = weights(order);
            for side in 0..2 {
                let sum: f32 = w.iter().map(|v| v[side]).sum();
                assert!(sum <= 1.00001 && sum > 0.5, "{n} {sum}");
            }
        }
    }
    let w = weights(wave_order(6));
    assert!((w[0][0] - 0.41421).abs() < 0.0001 && (w[2][1] - 0.29289).abs() < 0.0001);
    assert_eq!(w[3][..2], [0.; 2]);
    assert_eq!(weights(&[FL, FR]), [LEFT, RIGHT]);
    assert!(!wide(&weights(&[FL, FR, NONE])) && !wide(&weights(&[FC])));
}
#[test]
fn surround_pairs_follow_layout_and_mask() {
    // The rear pair of 5.1 plays at the side, that of 7.1 behind.
    let place = |w: &Gains| w[2..].iter().position(|&v| v == 1.);
    for (order, want) in [
        (wave_order(6), &[0, 1, 2, 3, 6, 7][..]),
        (vorbis_order(6), &[0, 2, 1, 6, 7, 3]),
        (wave_order(8), &[0, 1, 2, 3, 4, 5, 6, 7]),
    ] {
        let w = weights(order);
        assert!(wide(&w));
        assert!(w.iter().map(place).eq(want.iter().copied().map(Some)))
    }
    assert_eq!(weights(wave_order(4))[3][6..], [0., 0., SIDE, SIDE]);
    assert_eq!(weights(wave_order(7))[4][6..], [SIDE, SIDE, 0., 0.]);
    assert_eq!(mask_order(0x60f, 6), [FL, FR, FC, LFE, SL, SR]);
    assert_eq!(mask_order(3, 3), [FL, FR, NONE]);
}

#[test]
fn base_and_height_channels_route_to_their_nearest_speakers() {
    for s in FL..=BR {
        assert_eq!(
            spot(s),
            std::array::from_fn(|i| if i == s as usize { 1. } else { 0. })
        );
    }
    assert_eq!(spot(FLC), spot(FL));
    assert_eq!(spot(FRC), spot(FR));
    assert_eq!(spot(11)[..2], [0.5; 2]);
    assert_eq!(spot(16)[4..6], [0.5; 2]);
    assert_eq!(spot(12)[0], SIDE);
    assert_eq!(spot(17)[5], SIDE);
    assert_eq!(spot(NONE), [0.; 8]);
}

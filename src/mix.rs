// Stereo downmix shared by every codec. ITU-R BS.775 coefficients: front
// channels keep unity gain, centre and surround are 3 dB down, a single rear
// centre is split again and the LFE channel is dropped. The matrix is scaled
// so that full scale on every channel cannot clip.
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
/// Attenuation which keeps the louder output of a set of gains within unity.
pub(crate) fn headroom(gains: impl Iterator<Item = [f32; 2]>) -> f32 {
    let sum = gains.fold([0f32; 2], |a, g| [a[0] + g[0], a[1] + g[1]]);
    1. / sum[0].max(sum[1]).max(1.)
}
pub(crate) fn weights(speakers: &[Speaker]) -> Vec<[f32; 2]> {
    // A lone channel is mono whatever its position is called.
    if let [_] = speakers {
        return vec![[1.; 2]];
    }
    let scale = headroom(speakers.iter().map(|&s| gain(s)));
    speakers
        .iter()
        .map(|&s| gain(s).map(|v| v * scale))
        .collect()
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
    assert_eq!(w[3], [0.; 2]);
    assert_eq!(weights(&[FL, FR]), [[1., 0.], [0., 1.]]);
    assert_eq!(mask_order(0x60f, 6), [FL, FR, FC, LFE, SL, SR]);
    assert_eq!(mask_order(3, 3), [FL, FR, NONE]);
}

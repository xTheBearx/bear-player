//! Block decoders for Microsoft ADPCM and the two IMA layouts.
use super::*;

impl Format {
    // A short final block yields fewer frames. A block which does not hold
    // its own header is silent.
    pub(super) fn block(&self, b: &[u8], out: &mut Pcm) {
        let c = self.channels;
        let mut all = vec![];
        let mut put = |i: usize, ch: usize, v: i32| {
            if all.len() <= i {
                all.resize(i + 1, mix::Gains::default())
            }
            for (o, w) in all[i].iter_mut().zip(self.weights[ch]) {
                *o += v as f32 / 32768. * w
            }
        };
        match self.tag {
            MS => microsoft(b, c, &mut put),
            QT => quicktime(b, &mut put),
            _ => wave_ima(b, c, &mut put),
        }
        if !all.is_empty() {
            out.add(mix::wide(&self.weights), all)
        }
    }
}
const COEFFICIENTS: [[i32; 2]; 7] = [
    [256, 0],
    [512, -256],
    [0, 0],
    [192, 64],
    [240, 0],
    [460, -208],
    [392, -232],
];
const ADAPT: [i32; 16] = [
    230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
];
const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
fn ima(s: &mut (i32, i32), code: u8) -> i32 {
    let step = STEPS[s.1 as usize];
    let mut d = step >> 3;
    for (bit, shift) in [(4, 0), (2, 1), (1, 2)] {
        if code & bit != 0 {
            d += step >> shift
        }
    }
    s.0 = (s.0 + if code & 8 != 0 { -d } else { d }).clamp(-32768, 32767);
    s.1 = (s.1 + [-1, -1, -1, -1, 2, 4, 6, 8][(code & 7) as usize]).clamp(0, 88);
    s.0
}

fn ms_step(predicted: i32, delta: &mut i32, code: u8) -> i32 {
    // Sustained large codes can triple the step repeatedly. Keep the
    // multiplier wide until both predictor and next step have been bounded.
    let signed = i64::from(code ^ 8) - 8;
    let step = i64::from(*delta);
    *delta = (step * i64::from(ADAPT[code as usize]) / 256).clamp(16, i64::from(i32::MAX)) as i32;
    (i64::from(predicted) + signed * step).clamp(-32768, 32767) as i32
}

fn microsoft(b: &[u8], c: usize, put: &mut impl FnMut(usize, usize, i32)) {
    if b.len() < 7 * c {
        return;
    }
    let word = |i: usize| i16::from_le_bytes([b[i], b[i + 1]]) as i32;
    let mut state: Vec<_> = (0..c)
        .map(|ch| {
            let k = COEFFICIENTS[(b[ch] as usize).min(6)];
            let at = |i: usize| word(c + 2 * (i * c + ch));
            (k, at(0), at(1), at(2))
        })
        .collect();
    for (ch, s) in state.iter().enumerate() {
        put(0, ch, s.3);
        put(1, ch, s.2);
    }
    let nibbles = b[7 * c..].iter().flat_map(|v| [v >> 4, v & 15]);
    for (n, code) in nibbles.enumerate() {
        let (k, delta, a, z) = &mut state[n % c];
        let predicted = (*a * k[0] + *z * k[1]) / 256;
        let v = ms_step(predicted, delta, code);
        (*z, *a) = (*a, v);
        put(2 + n / c, n % c, v);
    }
}

fn quicktime(b: &[u8], put: &mut impl FnMut(usize, usize, i32)) {
    for (ch, b) in b.as_chunks::<34>().0.iter().enumerate() {
        let head = i16::from_be_bytes([b[0], b[1]]) as i32;
        let mut s = (head & !127, (head & 127).min(88));
        for (i, v) in b[2..].iter().flat_map(|v| [v & 15, v >> 4]).enumerate() {
            put(i, ch, ima(&mut s, v));
        }
    }
}

fn wave_ima(b: &[u8], c: usize, put: &mut impl FnMut(usize, usize, i32)) {
    if b.len() < 4 * c {
        return;
    }
    for (ch, h) in b.as_chunks::<4>().0.iter().take(c).enumerate() {
        let first = i16::from_le_bytes([h[0], h[1]]) as i32;
        let mut s = (first, (h[2] as i32).min(88));
        put(0, ch, first);
        let mut i = 1;
        for group in b[4 * c..].chunks_exact(4 * c) {
            for v in group[4 * ch..4 * ch + 4]
                .iter()
                .flat_map(|v| [v & 15, v >> 4])
            {
                put(i, ch, ima(&mut s, v));
                i += 1
            }
        }
    }
}

#[test]
fn large_ms_steps_preserve_pcm_clipping_without_integer_wrap() {
    let f = Format::adpcm(8000, MS, 32, &[mix::FC]).unwrap();
    let mut block = [0x88; 32];
    block[..7].copy_from_slice(&[0, 255, 127, 0, 0, 0, 0]);
    block[31] = 0x77;
    let mut out = Pcm::default();
    f.decode(&block, &mut out).unwrap();
    assert_eq!(out.len(), f.unit);
    assert!(out[2..out.len() - 2].iter().all(|&v| v == [-1.; 2]));
    assert_eq!(out[out.len() - 1], [32767. / 32768.; 2]);
}

#[test]
fn empty_adpcm_layouts_do_not_enter_stride_arithmetic() {
    for tag in [IMA, MS, QT] {
        assert!(Format::adpcm(8000, tag, 8, &[]).is_none());
    }
}

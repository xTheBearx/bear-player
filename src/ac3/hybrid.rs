// ETSI TS 102 366, Annex E.2.4. An AHT bin carries one vector of
// six mantissas covering the entire frame, in frequency-major order.
use super::{Bits, Channel, vectors::VQ};
use std::sync::LazyLock;
pub(super) const POINTERS: [usize; 64] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 8, 8, 8, 9, 9, 9, 10, 10, 10, 10, 11, 11, 11, 11, 12, 12, 12, 12,
    13, 13, 13, 13, 14, 14, 14, 14, 15, 15, 15, 15, 16, 16, 16, 16, 17, 17, 17, 17, 18, 18, 18, 18,
    18, 18, 18, 18, 19, 19, 19, 19, 19, 19, 19, 19, 19,
];
const WIDTH: [usize; 20] = [
    0, 2, 3, 4, 5, 7, 8, 9, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16,
];
const OFFSET: [usize; 8] = [0, 0, 4, 12, 28, 60, 188, 444];
static BASIS: LazyLock<[[f64; 6]; 6]> = LazyLock::new(|| {
    std::array::from_fn(|m| {
        std::array::from_fn(|j| {
            if j == 0 {
                1.
            } else {
                std::f64::consts::SQRT_2
                    * ((j * (2 * m + 1)) as f64 * std::f64::consts::PI / 12.).cos()
            }
        })
    })
});

fn signed(b: &mut Bits, n: usize) -> Option<i32> {
    let sign = 1i32 << (n - 1);
    Some((b.get(n)? as i32 ^ sign) - sign)
}
fn scalar(b: &mut Bits, m: usize, gain: usize) -> Option<f64> {
    let bits = m - gain;
    let value = signed(b, bits)?;
    if gain == 0 {
        return Some(2. * value as f64 / ((1 << m) - 1) as f64);
    }
    if value != -(1 << (bits - 1)) {
        return Some(value as f64 / (1 << (m - 1)) as f64);
    }
    // The most negative short word escapes to the outer quantizer.
    // Negative levels run up to -1, positive levels start at 1/G.
    let (n, step, bias) = if gain == 1 {
        (m - 1, 1. / ((1 << (m - 1)) - 1) as f64, 0.5)
    } else {
        (m, 1.5 / ((1 << m) - 1) as f64, 0.25)
    };
    let large = signed(b, n)?;
    Some(if large >= 0 {
        bias + large as f64 * step
    } else {
        -bias + (large + 1) as f64 * step
    })
}
fn gains(b: &mut Bits, bap: &[usize]) -> Option<[usize; 256]> {
    let mode = b.get(2)?;
    let limit = [0, 11, 16, 16][mode];
    let mut gains = [0; 256];
    let mut packed = 0;
    let mut divisor = 0;
    for (k, &p) in bap.iter().enumerate() {
        if !(8..=limit).contains(&p) {
            continue;
        }
        if mode != 3 {
            gains[k] = mode * b.get(1)?;
            continue;
        }
        if divisor == 0 {
            packed = b.get(5)?;
            if packed >= 27 {
                return None;
            }
            divisor = 9;
        }
        gains[k] = (packed / divisor) % 3;
        divisor /= 3;
    }
    Some(gains)
}

fn vector(b: &mut Bits, p: usize, gain: usize) -> Option<[f64; 6]> {
    let mut x = [0.; 6];
    if p < 8 {
        let index = OFFSET[p] + b.get(WIDTH[p])?;
        x = VQ[index].map(|v| v as f64 / 32768.);
    } else {
        for v in &mut x {
            *v = scalar(b, WIDTH[p], gain)?
        }
    }
    Some(x)
}

pub(super) fn unpack(b: &mut Bits, c: &mut Channel, block: usize) -> Option<()> {
    let data = c.hybrid.as_mut()?;
    if block == 0 {
        let gains = gains(b, c.bap.get(c.lo..c.end)?)?;
        data.resize(c.end, [0.; 6]);
        for k in c.lo..c.end {
            let p = c.bap[k];
            if p == 0 {
                continue;
            }
            let x = vector(b, p, gains[k - c.lo])?;
            for (out, row) in data[k].iter_mut().zip(BASIS.iter()) {
                *out = row.iter().zip(x).map(|(a, b)| a * b).sum::<f64>()
            }
        }
    }
    c.coeff.fill(0.);
    for k in c.lo..c.end {
        c.coeff[k] = data.get(k)?[block] * 2f64.powi(-c.exp[k])
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_five_bit_vector_in_published_order() {
        // ETSI TS 102 366 E.3.4, index zero, transformed with the six-point basis.
        let mut c = Channel {
            end: 1,
            hybrid: Some(Vec::new()),
            ..Channel::default()
        };
        c.bap[0] = 4;
        let mut b = Bits::new(&[0]);
        for (block, expected) in [
            0.6999984160257832,
            0.8929318866748287,
            0.9615405597229031,
            0.8303790234712631,
            0.5415524921435787,
            0.24602193836789338,
        ]
        .into_iter()
        .enumerate()
        {
            unpack(&mut b, &mut c, block).unwrap();
            assert!((c.coeff[0] - expected).abs() < 1e-12);
        }
        assert_eq!(b.pos, 7);
    }
    #[test]
    fn packed_gains_skip_unallocated_and_unscaled_bins() {
        // Mode three, values 21 = 210 base three, 9 = 100 base three.
        let mut bits = Bits::new(&[0b11101010, 0b10010000]);
        let gain = gains(&mut bits, &[8, 0, 9, 16, 17, 8]).unwrap();
        assert_eq!(&gain[..6], &[2, 0, 1, 0, 0, 1]);
        assert_eq!(bits.pos, 12);
    }
    #[test]
    fn reject_reserved_gain_group_and_short_vector() {
        let mut c = Channel {
            end: 1,
            hybrid: Some(Vec::new()),
            ..Channel::default()
        };
        c.bap[0] = 8;
        assert!(unpack(&mut Bits::new(&[0xff; 16]), &mut c, 0).is_none());
        c.bap[0] = 7;
        assert!(unpack(&mut Bits::new(&[0]), &mut c, 0).is_none());
    }
}

//! CELT stereo terminal symbols and uncoded folding side effects.

use super::*;

#[test]
fn singleton_pair_spends_one_raw_bit_per_available_channel() {
    for (budget, spent, a, b) in [(7, 0, 1., 1.), (8, 1, -1., 1.), (16, 2, -1., -1.)] {
        let mut range = Range::new(&[3]);
        let mut seed = 123;
        let mut shape = Shape {
            r: &mut range,
            spread: 0,
            remaining: budget,
            seed: &mut seed,
        };
        let (mut left, mut right, mut keep) = ([0.], [0.], [0.]);
        let plan = Plan {
            bits: 0,
            lm: 0,
            blocks: 1,
            tf: 0,
            log: 0,
            low: &[],
            fill: 1,
        };
        let mask = shape.pair((&mut left, &mut right), plan, false, &mut keep);
        assert_eq!((left, right, keep, mask), ([a], [b], [a], 1));
        assert_eq!(shape.remaining, budget - spent * 8);
        assert_eq!(range.raw_bits, spent as usize);
        assert_eq!(seed, 123);
    }
}

#[test]
fn folded_stereo_keeps_mid_and_advances_one_seed_per_sample() {
    let mut range = Range::new(&[]);
    let mut seed = 0;
    let mut shape = Shape {
        r: &mut range,
        spread: 0,
        remaining: 0,
        seed: &mut seed,
    };
    let (mut left, mut right, mut keep) = ([0.; 4], [0.; 4], [0.; 4]);
    let plan = Plan {
        bits: 0,
        lm: 1,
        blocks: 2,
        tf: 0,
        log: 16,
        low: &[1.; 4],
        fill: 1,
    };
    let mask = shape.pair((&mut left, &mut right), plan, true, &mut keep);
    assert_eq!(mask, 1);
    assert_eq!(seed, 2868466484);
    assert_eq!(range.raw_bits, 0);
    assert_eq!(left, right);
    for (sample, folded) in left.into_iter().zip(keep) {
        assert!((sample - folded).abs() < 1e-12);
    }
}

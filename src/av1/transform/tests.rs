//! Guard inverse transform ranges, rounding and lane independence.
use super::*;

#[test]
fn constant_blocks_match_the_general_transform() {
    for depth in [8, 10, 12] {
        for tx in 0..19 {
            for dc in [-32768, -500, 3, 77, 1000, 32767] {
                let mut one = vec![100u16; 64 * 64];
                let mut two = one.clone();
                let mut values = [0; 1024];
                values[0] = dc;

                let unit = Unit {
                    eob: 1,
                    count: 1,
                    kind: 0,
                    rows: 1,
                };
                inverse(&mut values, (tx, unit), (&mut one, 64), depth);
                values[0] = dc;
                inverse(
                    &mut values,
                    (tx, Unit { eob: 2, ..unit }),
                    (&mut two, 64),
                    depth,
                );
                assert_eq!(one, two, "size {tx} value {dc} depth {depth}");
                assert!(values.iter().all(|&v| v == 0));
            }
        }
    }
}

#[test]
fn dc_broadcast_preserves_lane_signs_and_inactive_samples() {
    fn check<const N: u32>() {
        let mut t = [V::default(); 64];
        t[0].0 = [4096, -4096, 0, 0, 0, 0, 0, 8192];
        dct::<N>(&mut t, 32767);
        for row in &t[..1 << N] {
            assert_eq!(row.0, [2896, -2896, 0, 0, 0, 0, 0, 5792]);
        }
        assert!(t[1 << N..].iter().all(|row| row.0 == [0; 8]));
    }
    check::<2>();
    check::<3>();
    check::<4>();
    check::<5>();
    check::<6>();
}

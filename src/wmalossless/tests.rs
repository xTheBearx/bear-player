//! Regression tests for WMA Lossless prediction, channel layouts and seeking.
use super::blocks::restore_stereo;
use super::prediction::{reconstruct, residual, restore};
use super::state::{CrossFilter, Filter, FixedFilter, State, seed_width};
use super::{Cache, Format, Grid, Layout};
use crate::{bits::Bits, surround::Mixed};
#[test]
fn independent_layout_bounds() {
    // Empty masks cannot advance any channel.
    assert!(
        Grid {
            shift: 2,
            channels: 2
        }
        .layout(&mut Bits::new(&[0; 8]), 512, false)
        .is_none()
    );
    // Left uses a full frame. Right selects two halves. The last
    // ready channel and the last unit both have implicit fields.
    let data = [0b01010010];
    for end in 0..=7 {
        let mut bits = Bits::new(&data);
        bits.end = end;
        let parsed = Grid {
            shift: 1,
            channels: 2,
        }
        .layout(&mut bits, 512, false);
        assert_eq!(parsed.is_some(), end == 7);
        if let Some(plan) = parsed {
            assert_eq!(plan.sizes[0][..2], [2, 0]);
            assert_eq!(plan.sizes[1][..2], [1, 1]);
            assert!(plan.reset);
        }
    }
}

#[test]
fn seed_width_boundaries() {
    for (shift, bits) in [
        (0, 0),
        (1, 1),
        (2, 2),
        (3, 2),
        (4, 3),
        (7, 3),
        (8, 4),
        (15, 4),
    ] {
        for end in 0..=bits {
            let mut b = Bits::new(&[0xff]);
            b.end = end;
            assert_eq!(
                seed_width(&mut b, shift),
                (end == bits).then_some(1 + (1 << bits))
            );
            assert_eq!(b.pos, if end == bits { bits } else { 0 });
        }
    }
}

#[test]
fn difference_range_is_checked_after_integration() {
    for depth in [16, 24] {
        let half = 1i32 << (depth - 1);
        let mut filter = FixedFilter {
            shift: 0,
            coefficients: vec![1],
            history: vec![Default::default()],
        };
        let mut values = [-half, 2 * half - 1, 1 - 2 * half];
        filter.apply(0, &mut values).unwrap();
        assert_eq!(values, [-half, half - 1, -half]);
        restore(&mut values, 1, half.into()).unwrap();
        let mut invalid = [-1];
        filter.apply(0, &mut invalid).unwrap();
        assert!(restore(&mut invalid, 1, half.into()).is_none());
        assert!(restore(&mut [half / 2], 2, half.into()).is_none());
    }
}

#[test]
fn reject_overflow_in_predictor_sum() {
    let mut stage = Filter {
        shift: 0,
        weights: vec![1; 8],
        history: vec![1],
        ..Filter::default()
    };
    assert!(reconstruct(&mut stage, false, &mut [i32::MAX], 16).is_none());
    let mut cross = CrossFilter {
        shift: 0,
        weights: vec![vec![1, 0]],
        history: [-1].into(),
    };
    assert!(cross.apply(&mut [vec![i32::MIN]], 1).is_none());
}

#[test]
fn predictor_seed_bounds() {
    let mut filter = Filter {
        weights: vec![0; 24],
        shift: 15,
        ..Filter::default()
    };
    // Five count bits, four width bits, then two six-bit weights.
    let data = 0b0000_1010_0000_1001_1111_0000_0000_0000_u32.to_be_bytes();
    for end in 0..=21 {
        let mut b = Bits::new(&data);
        b.end = end;
        assert_eq!(filter.read_weights(&mut b).is_some(), end == 21);
    }
    assert_eq!(&filter.weights[..3], &[8192, -4096, 0]);
    // A five-bit count can exceed this non-power-of-two order.
    assert!(filter.read_weights(&mut Bits::new(&[0xff; 80])).is_none());
}

#[test]
fn seek_cache_respects_resets_and_limits() {
    let mut cache = Cache::default();
    for i in 1..=257 {
        cache.save(128 * i, &State::default(), false);
    }
    assert_eq!(cache.points.len(), 256);
    assert_eq!(cache.resume(0, 192).0, 0);
    cache.save(300, &State::default(), true);
    assert_eq!(cache.resume(0, 299).0, 256);
    assert_eq!(cache.resume(0, 320).0, 300);
    assert_eq!(cache.resume(301, 320).0, 301);
    assert_eq!(cache.resume(301, 384).0, 384);
}

#[test]
fn rice_remainder_and_escape_bounds() {
    // 32 unary ones, terminator, four-bit extension of 9, remainder 2.
    let word = format!("{}0{:05b}100110", "1".repeat(32), 3);
    let mut data = [0; 6];
    for (i, x) in word.bytes().enumerate() {
        data[i / 8] |= (x - b'0') << (7 - i % 8);
    }
    for end in 0..=word.len() {
        let mut bits = Bits::new(&data);
        bits.end = end;
        assert_eq!(residual(&mut bits, 3), (end == word.len()).then_some(83));
    }
    assert_eq!(residual(&mut Bits::new(&[255; 6]), 0), None);
    assert_eq!(residual(&mut Bits::new(&[0b10000000]), 1), Some(-1));
    assert_eq!(residual(&mut Bits::new(&[0b11000000]), 0), Some(1));
}

#[test]
fn reject_truncated_or_nonliteral_frames() {
    // Five-bit length, 0001 literal, no omitted bits, one signed word.
    let bytes = 0xE0A00000u32.to_be_bytes();
    let mut samples = [[0.; 10]; 1];
    let frame = Format::new(0, &[[1.; 10]], 16);
    let decode = |b: &mut Bits, samples: &mut [Mixed]| {
        frame.decode_frame(&mut State::default(), b, 5, samples)
    };
    assert_eq!(decode(&mut Bits::new(&bytes), &mut samples), Some(1));
    assert_eq!(samples, [[-1.; 10]]);
    for limit in 0..28 {
        let mut b = Bits::new(&bytes);
        b.end = limit;
        assert!(decode(&mut b, &mut samples).is_none());
    }
    let mut invalid = bytes;
    invalid[1] = 0;
    assert!(decode(&mut Bits::new(&invalid), &mut samples).is_none());
}

#[test]
fn shared_intervals_route_once_in_first_channel_order() {
    let mut plan = Layout::default();
    plan.sizes[0][0] = 2;
    plan.sizes[1][..2].copy_from_slice(&[1, 1]);
    plan.sizes[2][0] = 2;
    assert_eq!(
        plan.intervals(3, 2).collect::<Vec<_>>(),
        [(0, 2), (0, 1), (1, 1)]
    );
    let mix = [[1.; 10], [2.; 10], [3.; 10]];
    let routing = plan.routing(&mix, 0, 2);
    assert_eq!(&routing[..3], &[mix[0], [0.; 10], mix[2]]);
}

#[test]
fn stereo_restoration_rounds_negative_odd_differences_down() {
    let mut data = [vec![0, 0, 2], vec![-3, 3, 0]];
    restore_stereo(&mut data).unwrap();
    assert_eq!(data, [vec![2, -1, 2], vec![-1, 2, 2]]);
    assert!(restore_stereo(&mut data[..1]).is_none());
    assert!(restore_stereo(&mut [vec![i32::MAX], vec![-1]]).is_none());
}

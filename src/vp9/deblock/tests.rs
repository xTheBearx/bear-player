//! Compare scalar and lane filters on flat and changing boundaries.
use super::*;

#[test]
fn smooth_filters_select_reach_at_each_depth() {
    for depth in [8, 10, 12] {
        let l = limits(0, depth)[20];
        for (size, reach) in [(0, 2), (1, 3), (2, 7)] {
            let mut samples = [[1i16 << (depth - 1); 8]; 16];
            let old = samples;
            assert_eq!(smooth(&mut samples, size, l, depth), reach);
            assert_eq!(samples, old);
        }
    }
}

fn check_wide<const N: usize>(old: &[L; 16], mask: L) {
    let (first, last) = (7 - N, 8 + N);
    let mut actual = [[-1; 8]; 16];
    let mut want = actual;
    wide::<N>(&mut actual, old, mask);
    for i in first + 1..last {
        for (k, &on) in mask.iter().enumerate() {
            if on == 0 {
                continue;
            }
            let mut sum = old[i][k] as usize;
            for j in 0..=2 * N {
                let at = (i + j).saturating_sub(N).clamp(first, last);
                sum += old[at][k] as usize;
            }
            want[i][k] = ((sum + N + 1) / (2 * N + 2)) as i16;
        }
    }
    assert_eq!(actual, want);
}

#[test]
fn wide_filter_matches_literal_averages_and_leaves_masked_lanes_alone() {
    for depth in [8, 10, 12] {
        let max = (1 << depth) - 1;
        for seed in 0..16 {
            let samples = std::array::from_fn(|i| {
                std::array::from_fn(|k| ((i * 301 + k * 103 + seed * 97) as i16) & max)
            });
            for mask in [[-1; 8], [-1, 0, -1, -1, 0, 0, -1, 0]] {
                check_wide::<3>(&samples, mask);
                check_wide::<7>(&samples, mask);
            }
        }
        check_wide::<7>(&[[max; 8]; 16], [-1; 8]);
    }
}

#[test]
fn constant_lines_skip_stores_only_for_the_required_filter_neighbourhood() {
    for depth in [8, 10, 12] {
        let max = (1 << depth) - 1;
        let l = limits(0, depth)[20];
        let line: L = std::array::from_fn(|k| (k * max / 7) as i16);
        for (size, radius) in [(0, 2), (1, 4), (2, 8)] {
            let mut flat = [line; 16];
            assert_eq!(filter_edge(&mut flat, size, l, depth), 0);
            assert_eq!(flat, [line; 16]);
            check_each_lane(line, (size, radius), l, depth);
        }
    }
}
fn check_each_lane(line: L, (size, radius): (usize, usize), l: Limits, depth: usize) {
    let flat = [line; 16];
    // A difference in just one lane, even at the outermost sample.
    for row in 0..16 {
        for lane in 0..8 {
            let mut samples = flat;
            samples[row][lane] ^= 1;
            let mut expected = samples;
            let reach = smooth(&mut expected, size, l, depth);
            let actual = filter_edge(&mut samples, size, l, depth);
            let inside = (8 - radius..8 + radius).contains(&row);
            assert_eq!(actual, if inside { reach } else { 0 });
            assert_eq!(samples, expected);
        }
    }
}

#[test]
fn one_step_in_one_lane_matches_the_scalar_narrow_filter() {
    for depth in [8, 10, 12] {
        let l = limits(0, depth)[20];
        let step = 8 << (depth - 8);
        let delta = 3 * step / 8;
        for lane in 0..8 {
            let mut samples = [[0; 8]; 16];
            for row in &mut samples[8..] {
                row[lane] = step;
            }
            // Low variance on either side. The two centre samples move
            // by 3/8 of the step and their neighbours move half as far.
            let mut expected = samples;
            expected[6][lane] = (delta + 1) >> 1;
            expected[7][lane] = delta;
            expected[8][lane] -= delta;
            expected[9][lane] -= (delta + 1) >> 1;
            assert_eq!(filter_edge(&mut samples, 0, l, depth), 2);
            assert_eq!(samples, expected);
        }
    }
}

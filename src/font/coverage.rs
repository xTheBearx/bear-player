//! Accumulate glyph edge coverage for one row of pixels.

/// Add a line that crosses a row of pixels: what lies right of it is covered.
pub(super) fn cover(cells: &mut [f32], from: f32, to: f32, height: f32) {
    let (a, b) = (from.min(to), from.max(to));
    let (first, last) = (a as usize, b as usize);
    let mut add = |x: usize, share: f32, middle: f32| {
        // The middle says how much of this pixel lies left of the line.
        let v = share * height;
        if let Some([here, next]) = cells.get_mut(x..x + 2) {
            *here += v * (1. - middle);
            *next += v * middle
        }
    };
    if first == last {
        return add(first, 1., (a + b) / 2. - first as f32);
    }
    for x in first..=last {
        let (l, r) = (a.max(x as f32), b.min(x as f32 + 1.));
        add(x, (r - l) / (b - a), (l + r) / 2. - x as f32)
    }
}

#[test]
fn reversed_edges_have_equal_coverage() {
    let mut a = [0.; 5];
    let mut b = [0.; 5];
    cover(&mut a, 0.25, 2.75, 0.5);
    cover(&mut b, 2.75, 0.25, 0.5);
    assert_eq!(a, b);
    assert!((a.iter().sum::<f32>() - 0.5).abs() < 1e-6);
}

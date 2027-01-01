// What the samples of a decoded picture tell about parameters that do not
// change how the data is read.

/// How much more samples change at the edges of blocks than inside them. The
/// wrong scale of the coefficients shows there.
pub fn edges<T: Into<i32> + Copy>(p: &[T], w: usize) -> f64 {
    let (mut edge, mut inner) = ([0u64; 2], [0u64; 2]);
    let mut add = |at: usize, d: u32| {
        let t = if at.is_multiple_of(4) {
            &mut edge
        } else {
            &mut inner
        };
        t[0] += d as u64;
        t[1] += 1;
    };
    for (y, pair) in p.windows(2 * w).step_by(w).enumerate() {
        for x in 1..w {
            let v = pair[w + x].into();
            let (a, b) = (pair[w + x - 1].into(), pair[x].into());
            add(x, v.abs_diff(a));
            add(y + 1, v.abs_diff(b));
        }
    }
    let mean = |t: [u64; 2]| (t[0] as f64 + 1.) / t[1].max(1) as f64;
    mean(edge) / mean(inner)
}
/// Share of samples at the limits of the range.
pub fn clipped(p: &[u8]) -> f64 {
    p.iter().filter(|v| matches!(v, 0 | 255)).count() as f64 / p.len().max(1) as f64
}
/// Whether lines next to the right or bottom edge repeat the one before, as
/// encoders fill up a size that is no multiple of their blocks.
pub fn padded<T: Into<i32> + Copy>(p: &[T], w: usize, [right, bottom]: [usize; 2]) -> bool {
    let h = p.len() / w.max(1);
    if right + 17 > w || bottom + 17 > h {
        return false;
    }
    type Range = (usize, usize);
    let change = |x: Range, y: Range, back: usize| {
        let (mut sum, mut n) = (0u64, 0u64);
        for y in y.0..y.1 {
            for x in x.0..x.1 {
                let at = y * w + x;
                sum += p[at].into().abs_diff(p[at - back].into()) as u64;
                n += 1
            }
        }
        sum as f64 / n.max(1) as f64
    };
    let mut fine = true;
    if right > 1 {
        let inside = change((w - right - 16, w - right), (0, h), 1);
        fine &= change((w - right + 1, w), (0, h), 1) < inside * 0.6 + 0.2
    }
    if bottom > 1 {
        let inside = change((0, w), (h - bottom - 16, h - bottom), w);
        fine &= change((0, w), (h - bottom + 1, h), w) < inside * 0.6 + 0.2
    }
    fine
}
/// The value at which a measure dips. A curve without a clear dip leaves the
/// usual one.
pub fn dip(curve: &[(i32, f64)], usual: i32) -> i32 {
    let depth = |w: &[(i32, f64)]| ((w[0].1 + w[2].1) / 2. - w[1].1, w[1].0);
    let mut list: Vec<(f64, i32)> = curve.windows(3).map(depth).collect();
    list.sort_by(|a, b| b.0.total_cmp(&a.0));
    match list[..] {
        // Large offsets are rare.
        [(a, v), (b, _), ..] if a > b * if v.abs() > 3 { 3. } else { 1.4 } => v,
        _ => usual,
    }
}
#[test]
fn dips_are_found() {
    let curve = [5., 4.9, 4.5, 4.8, 4.9, 4.89];
    let curve: Vec<_> = (0..).zip(curve).collect();
    assert_eq!(dip(&curve, 9), 2);
    let flat: Vec<_> = (0..).zip([5., 5.1, 5., 5.1, 5., 5.1]).collect();
    assert_eq!(dip(&flat, 9), 9);
}
#[test]
fn filling_is_recognised() {
    // Noise above lines that repeat the last one.
    let mut p: Vec<u8> = (0..64 * 40u32).map(|v| ((v * v * 31) >> 5) as u8).collect();
    assert!(!padded(&p, 64, [0, 8]));
    let line = p[64 * 31..64 * 32].to_vec();
    for row in p[64 * 32..].chunks_mut(64) {
        row.copy_from_slice(&line)
    }
    assert!(padded(&p, 64, [0, 8]));
    assert!(!padded(&p, 64, [30, 60]));
}

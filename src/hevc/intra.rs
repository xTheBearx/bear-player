// Intra sample prediction, H.265 8.4.4.2. Neighbouring samples are kept in
// one line that runs from the bottom of the left column to the corner and
// on to the end of the top row, so filtering needs no special cases.
const ANGLE: [i32; 33] = [
    32, 26, 21, 17, 13, 9, 5, 2, 0, -2, -5, -9, -13, -17, -21, -26, -32, -26, -21, -17, -13, -9,
    -5, -2, 0, 2, 5, 9, 13, 17, 21, 26, 32,
];
const INVERSE: [i32; 15] = [
    -4096, -1638, -910, -630, -482, -390, -315, -256, -315, -390, -482, -630, -910, -1638, -4096,
];
pub type Line = [u16; 129];
/// How one block is predicted.
#[derive(Clone, Copy)]
pub struct Shape {
    pub n: usize,
    pub mode: usize,
    pub depth: usize,
    /// The block is luma: boundary samples may be filtered.
    pub luma: bool,
    /// Neighbours may be smoothed.
    pub smooth: bool,
    /// Large flat luma blocks interpolate their neighbours.
    pub strong: bool,
    /// Keep the edges of horizontal and vertical prediction exact.
    pub exact: bool,
}
/// Collect the neighbours of a block. `known` tells which units of `unit`
/// samples exist, in line order. Missing ones repeat the nearest known one.
pub fn gather(
    source: (&[u16], usize, usize),
    (n, unit): (usize, usize),
    known: &[bool],
    depth: usize,
) -> Line {
    let mut line = [1 << (depth - 1); 129];
    let side = 2 * n / unit;
    let Some(first) = known.iter().position(|&v| v) else {
        return line;
    };
    let mut last = 0;
    for (i, &available) in known.iter().enumerate().skip(first) {
        if available {
            let (a, b) = fill(source, (n, unit), i, &mut line);
            if i == first {
                let v = line[a];
                line[..a].fill(v)
            }
            last = b
        } else {
            let end = last + if i == side { 1 } else { unit };
            let v = line[last - 1];
            line[last..end].fill(v);
            last = end
        }
    }
    line
}

fn fill(
    (plane, stride, at): (&[u16], usize, usize),
    (n, unit): (usize, usize),
    i: usize,
    line: &mut Line,
) -> (usize, usize) {
    let side = 2 * n / unit;
    if i < side {
        let start = i * unit;
        for k in 0..unit {
            // Position 2n - 1 - start - k down the left column.
            line[start + k] = plane[at + (2 * n - 1 - start - k) * stride - 1]
        }
        (start, start + unit)
    } else if i == side {
        line[2 * n] = plane[at - stride - 1];
        (2 * n, 2 * n + 1)
    } else {
        let start = (i - side - 1) * unit;
        let to = 2 * n + 1 + start;
        line[to..to + unit].copy_from_slice(&plane[at - stride + start..][..unit]);
        (to, to + unit)
    }
}
fn smoothable(s: &Shape) -> bool {
    let n = s.n;
    let far = (s.mode as i32 - 26).abs().min((s.mode as i32 - 10).abs());
    s.smooth
        && s.mode != 1
        && match n {
            8 => far > 7,
            16 => far > 1,
            32 => far != 0,
            _ => false,
        }
}
fn smooth(line: &mut Line, s: &Shape) {
    let n = s.n;
    if !smoothable(s) {
        return;
    }
    let v = |i: usize| line[i] as i32;
    let (start, corner, end) = (v(0), v(2 * n), v(4 * n));
    if s.strong
        && n == 32
        && (corner + end - 2 * v(3 * n)).abs() < 1 << (s.depth - 5)
        && (corner + start - 2 * v(n)).abs() < 1 << (s.depth - 5)
    {
        for i in 1..64 {
            let k = i as i32;
            line[64 - i] = (((64 - k) * corner + k * start + 32) >> 6) as u16;
            line[64 + i] = (((64 - k) * corner + k * end + 32) >> 6) as u16;
        }
        return;
    }
    let old = *line;
    for (o, w) in line[1..4 * n].iter_mut().zip(old.windows(3)) {
        *o = ((w[0] as u32 + 2 * w[1] as u32 + w[2] as u32 + 2) >> 2) as u16
    }
}
wide! {
    fn angular(out: &mut [u16; 1024], reference: &[u16; 98], n: usize, angle: i32) {
        for (y, row) in out.chunks_exact_mut(n).enumerate().take(n) {
            let k = (y as i32 + 1) * angle;
            let start = (33 + (k >> 5)) as usize;
            let f = (k & 31) as u32;
            let source = &reference[start..start + n + 1];
            if f == 0 {
                row.copy_from_slice(&source[..n])
            } else {
                for (o, w) in row.iter_mut().zip(source.windows(2)) {
                    *o = (((32 - f) * w[0] as u32 + f * w[1] as u32 + 16) >> 5) as u16
                }
            }
        }
    }
}
/// Predict a block from its neighbours into the plane.

pub fn predict(plane: &mut [u16], (stride, at): (usize, usize), line: &mut Line, s: Shape) {
    smooth(line, &s);
    match s.mode {
        0 => planar(plane, (stride, at), line, s),
        1 => dc(plane, (stride, at), line, s),
        _ => predict_angle(plane, (stride, at), line, s),
    }
}
fn planar(plane: &mut [u16], (stride, at): (usize, usize), line: &Line, s: Shape) {
    let n = s.n;
    let corner = 2 * n;
    let left = |i: usize| line[corner - 1 - i] as i32;
    let top = |i: usize| line[corner + 1 + i] as i32;
    let shift = n.ilog2();
    let (right, bottom) = (top(n), left(n));
    for y in 0..n {
        let row = &mut plane[at + y * stride..][..n];
        let above = &line[corner + 1..][..n];
        let l = left(y);
        let k = y as i32 + 1;
        for (x, (o, &t)) in row.iter_mut().zip(above).enumerate() {
            let j = x as i32 + 1;
            let m = n as i32;
            *o = (((m - j) * l + j * right + (m - k) * t as i32 + k * bottom + m) >> (shift + 1))
                as u16
        }
    }
}

fn dc(plane: &mut [u16], (stride, at): (usize, usize), line: &Line, s: Shape) {
    let n = s.n;
    let corner = 2 * n;
    let left = |i: usize| line[corner - 1 - i] as i32;
    let top = |i: usize| line[corner + 1 + i] as i32;
    let shift = n.ilog2();
    let sum: i32 = (0..n).map(|i| left(i) + top(i)).sum();
    let dc = (sum + n as i32) >> (shift + 1);
    for row in plane[at..].chunks_mut(stride).take(n) {
        row[..n].fill(dc as u16)
    }
    if s.luma && n < 32 {
        plane[at] = ((left(0) + 2 * dc + top(0) + 2) >> 2) as u16;
        for i in 1..n {
            plane[at + i] = ((top(i) + 3 * dc + 2) >> 2) as u16;
            plane[at + i * stride] = ((left(i) + 3 * dc + 2) >> 2) as u16
        }
    }
}
fn predict_angle(plane: &mut [u16], (stride, at): (usize, usize), line: &Line, s: Shape) {
    let mode = s.mode;
    let n = s.n;
    let max = (1 << s.depth) - 1;
    let corner = 2 * n;
    let left = |i: usize| line[corner - 1 - i] as i32;
    let top = |i: usize| line[corner + 1 + i] as i32;
    let angle = ANGLE[mode - 2];
    let vertical = mode >= 18;

    let reference = angular_line(line, n, (mode, angle), vertical);
    let mut block = [0; 1024];
    angular(&mut block, &reference, n, angle);
    write_angular(&mut plane[at..], stride, &block, (n, vertical));
    if angle == 0 && s.luma && n < 32 && !s.exact {
        let c = line[corner] as i32;
        for i in 0..n {
            if vertical {
                plane[at + i * stride] = (top(0) + ((left(i) - c) >> 1)).clamp(0, max) as u16
            } else {
                plane[at + i] = (left(0) + ((top(i) - c) >> 1)).clamp(0, max) as u16
            }
        }
    }
}

fn write_angular(plane: &mut [u16], stride: usize, block: &[u16], (n, vertical): (usize, bool)) {
    if vertical {
        for (o, b) in plane.chunks_mut(stride).zip(block.chunks_exact(n)).take(n) {
            o[..n].copy_from_slice(b)
        }
    } else {
        for (y, o) in plane.chunks_mut(stride).take(n).enumerate() {
            for (x, o) in o[..n].iter_mut().enumerate() {
                *o = block[x * n + y]
            }
        }
    }
}
fn angular_line(line: &Line, n: usize, (mode, angle): (usize, i32), vertical: bool) -> [u16; 98] {
    let corner = 2 * n;
    // Entry 32 holds the corner. Horizontal modes mirror the line.
    let mut reference = [0; 98];
    for i in 0..=n {
        reference[32 + i] = line[if vertical { corner + i } else { corner - i }]
    }
    let along = |k: usize| line[if vertical { corner - k } else { corner + k }];
    if angle < 0 {
        let last = (n as i32 * angle) >> 5;
        if last < -1 {
            let inverse = INVERSE[mode - 11];
            for i in last..0 {
                let k = ((i * inverse + 128) >> 8) as usize;
                reference[(32 + i) as usize] = along(k)
            }
        }
    } else {
        for i in n + 1..=2 * n {
            reference[32 + i] = line[if vertical { corner + i } else { corner - i }]
        }
    }

    reference
}

#[test]
fn missing_border_uses_midpoint_or_the_first_available_unit() {
    let absent = gather((&[], 0, 0), (4, 4), &[false; 5], 10);
    assert_eq!(absent, [512; 129]);
    let plane = [21, 22, 23, 24, 25, 26, 27, 28];
    let known = [false, false, false, true, false];
    let border = gather((&plane, 8, 8), (4, 4), &known, 8);
    assert_eq!(border[..10], [21; 10]);
    assert_eq!(border[10..13], [22, 23, 24]);
    assert_eq!(border[13..17], [24; 4]);
}

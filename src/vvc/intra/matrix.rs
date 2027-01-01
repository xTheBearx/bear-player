//! Matrix-based intra prediction and interpolation.
use super::super::tables::{MIP_LARGE, MIP_MIDDLE, MIP_SMALL};
use super::border::Border;

/// Matrix based prediction from a few averages of the border.
pub fn matrix(
    b: &Border,
    (w, h, depth): (usize, usize, usize),
    (mode, turned): (usize, bool),
    (out, stride): (&mut [u16], usize),
) {
    let class = match (w, h) {
        (4, 4) => 0,
        (4, _) | (_, 4) | (8, 8) => 1,
        _ => 2,
    };
    let size = if class == 2 { 8 } else { 4 };
    let (input, base, offset) = reduce_border(b, (w, h), turned, (class, depth));
    let most = (1 << depth) - 1;
    let mut small = [0i32; 64];
    for (i, d) in small[..size * size].iter_mut().enumerate() {
        let row: &[u8] = match class {
            0 => &MIP_SMALL[mode][i],
            1 => &MIP_MIDDLE[mode][i],
            _ => &MIP_LARGE[mode][i],
        };
        let sum: i32 = row.iter().zip(&input).map(|(&m, &v)| m as i32 * v).sum();
        *d = (((sum + offset) >> 6) + base).clamp(0, most)
    }
    if turned {
        transpose(&mut small, size);
    }
    expand(b, (w, h), (&small, size), (out, stride));
}
fn transpose(small: &mut [i32; 64], size: usize) {
    for y in 0..size {
        for x in 0..y {
            small.swap(y * size + x, x * size + y)
        }
    }
}
fn reduce_border(
    b: &Border,
    (w, h): (usize, usize),
    turned: bool,
    (class, depth): (usize, usize),
) -> ([i32; 8], i32, i32) {
    let few = if class == 0 { 2 } else { 4 };
    let reduce = |row: &[u16], out: &mut [i32]| {
        let n = row.len() / few;
        for (d, s) in out.iter_mut().zip(row.chunks_exact(n)) {
            let sum: i32 = s.iter().map(|&v| v as i32).sum();
            *d = (sum + (n as i32 >> 1)) >> n.ilog2()
        }
    };
    let mut input = [0; 8];
    let (first, second) = input.split_at_mut(few);
    let (top, left) = (&b.top[1..=w], &b.left[1..=h]);
    reduce(if turned { left } else { top }, first);
    reduce(if turned { top } else { left }, &mut second[..few]);
    let base = input[0];
    let offset = normalize(&mut input, (base, depth), class, few);
    (input, base, offset)
}
fn normalize(input: &mut [i32; 8], (base, depth): (i32, usize), class: usize, few: usize) -> i32 {
    let count = 2 * few - (class == 2) as usize;
    if class == 2 {
        for i in 0..7 {
            input[i] = input[i + 1] - base
        }
    } else {
        input[0] = (1 << (depth - 1)) - base;
        for v in &mut input[1..count] {
            *v -= base
        }
    }
    32 - 32 * input[..count].iter().sum::<i32>()
}
fn expand(
    b: &Border,
    (w, h): (usize, usize),
    (small, size): (&[i32; 64], usize),
    (out, stride): (&mut [u16], usize),
) {
    // Lines between known samples, first across and then down.
    let (across, down) = (w / size, h / size);
    for y in 0..size {
        let line = (y + 1) * down - 1;
        let mut before = b.left[line + 1] as i32;
        for x in 0..size {
            let v = small[y * size + x];
            for i in 1..=across {
                let sum = (across - i) as i32 * before + i as i32 * v;
                out[line * stride + x * across + i - 1] =
                    ((sum + across as i32 / 2) >> across.ilog2()) as u16
            }
            before = v
        }
    }
    if down > 1 {
        expand_down(b, (w, size), down, (out, stride))
    }
}
fn expand_down(
    b: &Border,
    (w, size): (usize, usize),
    down: usize,
    (out, stride): (&mut [u16], usize),
) {
    for x in 0..w {
        let mut before = b.top[x + 1] as i32;
        for y in 0..size {
            let v = out[((y + 1) * down - 1) * stride + x] as i32;
            for i in 1..down {
                let sum = (down - i) as i32 * before + i as i32 * v;
                out[(y * down + i - 1) * stride + x] =
                    ((sum + down as i32 / 2) >> down.ilog2()) as u16
            }
            before = v
        }
    }
}

#[test]
fn turned_and_regular_matrices_preserve_a_neutral_border() {
    let mut b = Border::default();
    b.left.fill(512);
    b.top.fill(512);
    for (w, h) in [(4, 4), (8, 4), (8, 8), (16, 16), (8, 16)] {
        for turned in [false, true] {
            let mut out = [0; 16 * 16];
            matrix(&b, (w, h, 10), (0, turned), (&mut out, w));
            assert!(out[..w * h].iter().all(|&v| v == 512));
            assert!(out[w * h..].iter().all(|&v| v == 0));
        }
    }
}

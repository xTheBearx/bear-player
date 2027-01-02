//! Compare inter prediction with literal interpolation and field samples.
use super::*;

fn literal_pixel(data: &[u8], (i, j): (i32, i32), (fx, fy): (i32, i32)) -> i32 {
    let at = |x: i32, y: i32| data[(y.clamp(0, 31) * 32 + x.clamp(0, 31)) as usize] as i32;
    let row = |x: i32, y: i32| {
        at(x - 2, y) + at(x + 3, y) - 5 * (at(x - 1, y) + at(x + 2, y))
            + 20 * (at(x, y) + at(x + 1, y))
    };
    let col = |x: i32, y: i32| {
        at(x, y - 2) + at(x, y + 3) - 5 * (at(x, y - 1) + at(x, y + 2))
            + 20 * (at(x, y) + at(x, y + 1))
    };
    let c5 = |v: i32| ((v + 16) >> 5).clamp(0, 255);
    let (g, b, h) = (at(i, j), c5(row(i, j)), c5(col(i, j)));
    let (m, s) = (c5(col(i + 1, j)), c5(row(i, j + 1)));
    let c = row(i, j - 2) + row(i, j + 3) - 5 * (row(i, j - 1) + row(i, j + 2))
        + 20 * (row(i, j) + row(i, j + 1));
    let c = ((c + 512) >> 10).clamp(0, 255);
    let two = |a: i32, b: i32| (a + b + 1) >> 1;

    [
        [g, two(g, b), b, two(b, at(i + 1, j))],
        [two(g, h), two(b, h), two(b, c), two(b, m)],
        [h, two(h, c), c, two(c, m)],
        [two(h, at(i, j + 1)), two(h, s), two(c, s), two(s, m)],
    ][fy as usize][fx as usize]
}

fn check_block(s: &Source<u8>, (px, py): (i32, i32), (fx, fy): (i32, i32), size: (usize, usize)) {
    let mut out = [0; 256];
    luma(s, (px * 4 + fx, py * 4 + fy), size, (&mut out, 255));
    for y in 0..size.1 as i32 {
        for x in 0..size.0 as i32 {
            let (i, j) = (px + x, py + y);
            let want = literal_pixel(s.data, (i, j), (fx, fy));
            let have = out[(y * 16 + x) as usize] as i32;
            assert_eq!(have, want, "{fx} {fy} at {i} {j}");
        }
    }
}

#[test]
fn literal_interpolation() {
    // Compare with the formulas of the standard, inside and across borders.
    let data: Vec<u8> = (0..32usize * 32)
        .map(|i| (i * i * 37 % 251 + i % 5) as u8)
        .collect();
    let s = Source {
        data: &data,
        stride: 32,
        w: 32,
        h: 32,
    };
    for (px, py) in [(10, 9), (-9, 27), (29, -3)] {
        for f in 0..16 {
            let (fx, fy) = (f % 4, f / 4);
            for size in [(16, 16), (8, 4), (4, 8)] {
                check_block(&s, (px, py), (fx, fy), size);
            }
        }
    }
}

#[test]
fn whole_field_samples_keep_stride_and_clip_at_both_edges() {
    // The last row ends at the visible width and has no stride padding.
    let data: Vec<u16> = (0..32 * 15 + 16).map(|i| (i * 97 % 4096) as u16).collect();
    let s = Source {
        data: &data,
        stride: 32,
        w: 16,
        h: 16,
    };
    for (x, y) in [(0, 0), (8, 8), (-5, 13), (14, -3)] {
        for (w, h) in [(2, 4), (4, 2), (8, 8), (16, 16)] {
            let mut want = [u16::MAX; 256];
            for i in 0..w * h {
                let row = (y + (i / w) as i32).clamp(0, 15) as usize;
                let col = (x + (i % w) as i32).clamp(0, 15) as usize;
                want[i / w * 16 + i % w] = data[row * s.stride + col];
            }
            let mut out = [u16::MAX; 256];
            if w < 16 {
                chroma(&s, (x * 8, y * 8), (w, h), &mut out);
                assert_eq!(out, want);
            }
            if w >= 4 && h >= 4 {
                out.fill(u16::MAX);
                luma(&s, (x * 4, y * 4), (w, h), (&mut out, 4095));
                assert_eq!(out, want);
            }
        }
    }
}

#[test]
fn chroma_matches_literal_weights_at_every_eighth_and_picture_edge() {
    let mut data = [0; 11 * 8 + 9];
    for (i, v) in data.iter_mut().enumerate() {
        *v = [0, 255, 255, 0, (i * 113) as u8][i % 5];
    }
    let src = Source {
        data: &data,
        stride: 11,
        w: 9,
        h: 9,
    };
    let at = |x: i32, y: i32| data[y.clamp(0, 8) as usize * 11 + x.clamp(0, 8) as usize] as i32;
    for (left, top) in [(0, 0), (-3, 2), (4, -3), (9, 9)] {
        for phase in 0..64 {
            let (x, y) = (phase & 7, phase >> 3);
            let mut out = [113; 256];
            let mut want = out;
            chroma(&src, (left * 8 + x, top * 8 + y), (8, 8), &mut out);
            for i in 0..64 {
                let (u, v) = (left + i % 8, top + i / 8);
                let mix = |v| at(u, v) * (8 - x) + at(u + 1, v) * x;
                let value = (mix(v) * (8 - y) + mix(v + 1) * y + 32) >> 6;
                want[(i / 8 * 16 + i % 8) as usize] = value as u8;
            }
            assert_eq!(out, want, "offset {left},{top}, phase {x},{y}");
        }
    }
}

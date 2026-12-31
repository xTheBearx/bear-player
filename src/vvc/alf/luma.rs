//! Choose and rotate a luma filter for each 4x4 block.
use super::*;
/// Filter luma of an area with a filter for every 4x4 block.
pub(super) fn luma(
    (out, stride): (&mut [u16], usize),
    (w, h): (usize, usize),
    src: &Source,
    (from, bound): (usize, usize),
    (own, set): (Option<&Filters>, usize),
    depth: usize,
) {
    // Two-line sums of slopes, from two lines above the area on.
    let mut sums = [[[0u16; 72]; 4]; 66];
    let count = h / 2 + 2;
    let half = w / 2 + 2;
    let start = src.at - 2 * src.stride - 2;
    for (i, sum) in sums[..count].iter_mut().enumerate() {
        let y = from + 2 * i;
        // The pair lies above `y`. Lines beyond the bound are not used.
        let line = start + 2 * i * src.stride;
        let mut ends = [src.stride; 2];
        if y == bound {
            ends[1] = 0
        } else if y == bound + 2 {
            ends[0] = 0
        }
        slopes(sum, src.d, line, src.stride, ends, half)
    }
    let top = ((1i32 << depth) - 1) as i16;
    for by in 0..h / 4 {
        let y = from + 4 * by;
        // Pairs of lines that count, relative to two lines above the block.
        let (pairs, count) = if y + 4 == bound {
            (0..3, 3)
        } else if y == bound {
            (1..4, 3)
        } else {
            (0..4, 2)
        };
        let mut value = [[0i16; 128]; 12];
        let mut clip = [[0i16; 128]; 12];
        for bx in 0..w / 4 {
            let mut sum = [0u32; 4];
            for p in pairs.clone() {
                for (s, line) in sum.iter_mut().zip(&sums[2 * by + p]) {
                    *s += line[2 * bx..2 * bx + 4]
                        .iter()
                        .map(|&v| v as u32)
                        .sum::<u32>()
                }
            }
            let (class, turn) = class(sum, count, depth);
            let turn = &TURNS[turn];
            match own {
                Some(f) => {
                    let Some(t) = f.luma.get(f.class[class] as usize) else {
                        // The set is missing.
                        for k in 0..12 {
                            value[k][4 * bx..4 * bx + 4].fill(0);
                            clip[k][4 * bx..4 * bx + 4].fill(0)
                        }
                        continue;
                    };
                    for k in 0..12 {
                        let i = turn[k] as usize;
                        value[k][4 * bx..4 * bx + 4].fill(t.value[i]);
                        clip[k][4 * bx..4 * bx + 4].fill(limit(t.clip[i], depth))
                    }
                }
                None => {
                    let t = &FIXED[CLASSES[set & 15][class] as usize];
                    for k in 0..12 {
                        value[k][4 * bx..4 * bx + 4].fill(t[turn[k] as usize] as i16);
                        clip[k][4 * bx..4 * bx + 4].fill(limit(0, depth))
                    }
                }
            }
        }
        for i in 0..4 {
            let (d, shift) = reach(y + i, bound);
            luma_line(
                &mut out[(4 * by + i) * stride..][..w],
                src.d,
                src.at + (4 * by + i) * src.stride,
                src.stride,
                d,
                &value,
                &clip,
                shift,
                top,
            )
        }
    }
}

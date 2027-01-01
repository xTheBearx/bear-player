//! Choose and rotate a luma filter for each 4x4 block.
use super::super::aps::Filters;
use super::super::tables::{CLASSES, FIXED};
use super::region::{Region, Source, bound, limit, reach};

/// Place of every coefficient after turning a filter.
const TURNS: [[u8; 12]; 4] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
    [9, 4, 10, 8, 1, 5, 11, 7, 3, 0, 2, 6],
    [0, 3, 2, 1, 8, 7, 6, 5, 4, 9, 10, 11],
    [9, 8, 10, 4, 3, 7, 11, 5, 1, 0, 2, 6],
];
type Rows<const N: usize> = [[i16; 128]; N];
wide! {
    /// Filter a line of luma with different filters for every four samples.
    fn luma_line(
        out: &mut [u16],
        source: (&[u16], usize, usize),
        reach: usize,
        value: &Rows<12>,
        clip: &Rows<12>,
        shift: u32,
        top: i16,
    ) {
        let (d, at, stride) = source;
        const N: usize = 16;
        let n = out.len().min(128);
        let line = |k: usize| k.min(reach) * stride;
        let [a, b, c] = [line(1), line(2), line(3)];
        let taps = [
            c, b + 1, b, b.wrapping_sub(1), a + 2, a + 1, a, a.wrapping_sub(1), a.wrapping_sub(2),
            3, 2, 1,
        ];
        let now = &d[at..][..n];
        // The margin around the lines permits reading past the last sample.
        let near: [[&[u16]; 2]; 12] = std::array::from_fn(|t| {
            [at.wrapping_add(taps[t]), at.wrapping_sub(taps[t])].map(|i| &d[i..])
        });
        let mut last = [0; N];
        for x in (0..n).step_by(N) {
            let m = N.min(n - x);
            let now: &[u16; N] = match now.get(x..x + N) {
                Some(v) => v.try_into().unwrap(),
                None => {
                    last[..m].copy_from_slice(&now[x..]);
                    &last
                }
            };
            let mut sum = [1i32 << (shift - 1); N];
            for t in 0..12 {
                let mut lines = [[0u16; N]; 2];
                for (v, s) in lines.iter_mut().zip(near[t]) {
                    match s.get(x..x + N) {
                        Some(s) => v.copy_from_slice(s),
                        None => v[..m].copy_from_slice(&s[x..x + m]),
                    }
                }
                let f: &[i16; N] = value[t][x..x + N].try_into().unwrap();
                let k: &[i16; N] = clip[t][x..x + N].try_into().unwrap();
                for i in 0..N {
                    let now = now[i] as i16;
                    let v = bound(lines[0][i] as i16 - now, k[i])
                        + bound(lines[1][i] as i16 - now, k[i]);
                    sum[i] += v as i32 * f[i] as i32
                }
            }
            for i in 0..m {
                let v = now[i] as i32 + (sum[i] >> shift);
                out[x + i] = v.clamp(0, top as i32) as u16
            }
        }
    }
}
wide! {
    /// Sums of second differences in four directions over two lines and two
    /// columns each. The samples form a checkerboard.
    fn slopes(out: &mut [[u16; 72]; 4], d: &[u16], at: usize, stride: usize,
              lines: [usize; 2], n: usize) {
        // `lines` are the distances up from the first and down from the
        // second line.
        for (y, at) in [at, at + stride].into_iter().enumerate() {
            let up = if y == 0 { lines[0] } else { stride };
            let down = if y == 1 { lines[1] } else { stride };
            let now = &d[at + y..][..2 * n];
            let (l, r) = (&d[at + y - 1..][..2 * n], &d[at + y + 1..][..2 * n]);
            let (t, b) = (&d[at + y - up..][..2 * n], &d[at + y + down..][..2 * n]);
            let (tl, br) = (&d[at + y - up - 1..][..2 * n], &d[at + y + down + 1..][..2 * n]);
            let (tr, bl) = (&d[at + y + 1 - up..][..2 * n], &d[at + y + down - 1..][..2 * n]);
            let [h, v, e, f] = &mut *out;
            for i in 0..n {
                let k = 2 * i;
                let two = 2 * now[k] as i32;
                h[i] += (two - l[k] as i32 - r[k] as i32).unsigned_abs() as u16;
                v[i] += (two - t[k] as i32 - b[k] as i32).unsigned_abs() as u16;
                e[i] += (two - tl[k] as i32 - br[k] as i32).unsigned_abs() as u16;
                f[i] += (two - tr[k] as i32 - bl[k] as i32).unsigned_abs() as u16
            }
        }
    }
}
/// Class and turn of a block from its slopes: across, down and diagonal.
fn class(sum: [u32; 4], count: u32, depth: usize) -> (usize, usize) {
    const LEVEL: [u8; 16] = [0, 1, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3, 4];
    const TURN: [u8; 8] = [0, 1, 0, 2, 2, 3, 1, 3];
    let [h, v, e, f] = sum;
    let (hv, dir_hv) = if v > h { ([v, h], 1) } else { ([h, v], 3) };
    let (d, dir_d) = if e > f { ([e, f], 0) } else { ([f, e], 2) };
    let slanted = d[0] as u64 * hv[1] as u64 > hv[0] as u64 * d[1] as u64;
    let (most, first, second) = if slanted {
        (d, dir_d, dir_hv)
    } else {
        (hv, dir_hv, dir_d)
    };
    let strength = if 2 * most[0] > 9 * most[1] {
        2
    } else {
        (most[0] > 2 * most[1]) as usize
    };
    let level = LEVEL[(((h + v) * count) >> (depth - 1)).min(15) as usize] as usize;
    let mut class = level;
    if strength != 0 {
        class += (((first & 1) << 1) + strength) * 5
    }
    (class, TURN[first * 2 + (second >> 1)] as usize)
}

type Sums = [[[u16; 72]; 4]; 66];
/// Filter luma of an area with a filter for every 4x4 block.
pub(super) fn luma(
    (out, stride): (&mut [u16], usize),
    region: Region,
    src: &Source,
    (own, set): (Option<&Filters>, usize),
) {
    let (w, h) = region.size;
    let mut sums = [[[0u16; 72]; 4]; 66];
    accumulate(&mut sums, region, src);
    let top = ((1i32 << region.depth) - 1) as i16;
    for by in 0..h / 4 {
        let y = region.from + 4 * by;
        let mut taps = Coefficients::default();
        taps.choose(&sums, region, (y, by), (own, set));
        for i in 0..4 {
            let (d, shift) = reach(y + i, region.bound);
            luma_line(
                &mut out[(4 * by + i) * stride..][..w],
                (src.d, src.at + (4 * by + i) * src.stride, src.stride),
                d,
                &taps.value,
                &taps.clip,
                shift,
                top,
            )
        }
    }
}

fn accumulate(sums: &mut Sums, region: Region, src: &Source) {
    let Region {
        size: (w, h),
        from,
        bound,
        ..
    } = region;
    // Two-line sums of slopes, from two lines above the area on.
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
}
struct Coefficients {
    value: Rows<12>,
    clip: Rows<12>,
}
impl Default for Coefficients {
    fn default() -> Self {
        Self {
            value: [[0; 128]; 12],
            clip: [[0; 128]; 12],
        }
    }
}
impl Coefficients {
    fn choose(
        &mut self,
        sums: &Sums,
        region: Region,
        (y, by): (usize, usize),
        (own, set): (Option<&Filters>, usize),
    ) {
        let (w, bound, depth) = (region.size.0, region.bound, region.depth);
        // Pairs of lines that count, relative to two lines above the block.
        let (pairs, count) = if y + 4 == bound {
            (0..3, 3)
        } else if y == bound {
            (1..4, 3)
        } else {
            (0..4, 2)
        };
        for bx in 0..w / 4 {
            let sum = sum_slopes(sums, (bx, by), pairs.clone());
            let (class, turn) = class(sum, count, depth);
            let turn = &TURNS[turn];
            match own {
                Some(f) => self.selected((bx, depth), turn, f, class),
                None => self.fixed((bx, depth), turn, set, class),
            }
        }
    }
    fn selected(
        &mut self,
        (bx, depth): (usize, usize),
        turn: &[u8; 12],
        f: &Filters,
        class: usize,
    ) {
        let Self { value, clip } = self;
        let Some(t) = f.luma.get(f.class[class] as usize) else {
            // The set is missing.
            for k in 0..12 {
                value[k][4 * bx..4 * bx + 4].fill(0);
                clip[k][4 * bx..4 * bx + 4].fill(0)
            }
            return;
        };
        for k in 0..12 {
            let i = turn[k] as usize;
            value[k][4 * bx..4 * bx + 4].fill(t.value[i]);
            clip[k][4 * bx..4 * bx + 4].fill(limit(t.clip[i], depth))
        }
    }

    fn fixed(&mut self, (bx, depth): (usize, usize), turn: &[u8; 12], set: usize, class: usize) {
        let Self { value, clip } = self;
        let t = &FIXED[CLASSES[set & 15][class] as usize];
        for k in 0..12 {
            value[k][4 * bx..4 * bx + 4].fill(t[turn[k] as usize] as i16);
            clip[k][4 * bx..4 * bx + 4].fill(limit(0, depth))
        }
    }
}

fn sum_slopes(sums: &Sums, (bx, by): (usize, usize), pairs: std::ops::Range<usize>) -> [u32; 4] {
    let mut sum = [0u32; 4];
    for p in pairs {
        for (s, line) in sum.iter_mut().zip(&sums[2 * by + p]) {
            *s += line[2 * bx..2 * bx + 4]
                .iter()
                .map(|&v| v as u32)
                .sum::<u32>()
        }
    }
    sum
}

#[test]
fn swapping_axis_slopes_keeps_the_luma_class_and_turns_the_taps() {
    assert_eq!(class([100, 10, 20, 20], 2, 10), (20, 3));
    assert_eq!(class([10, 100, 20, 20], 2, 10), (20, 2));
    assert_eq!(class([0; 4], 2, 10).0, 0);
}

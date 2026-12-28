// WMV1 and WMV2 intra and predicted pictures. Prefix books 91..101 use the shared
// numeric assignments in SMPTE ST 421 tables 168, 173–179, 184–186,
// 191–193, 198–200, 205–207 and 212–214. AC entries also store the
// escape increments derived from the maximum level and run in each set.
use crate::bits::Bits;
use std::sync::LazyLock;
const SCAN: [usize; 64] = [
    0, 8, 1, 2, 9, 16, 24, 17, 10, 3, 4, 11, 18, 25, 32, 40, 33, 48, 26, 19, 12, 5, 6, 13, 20, 27,
    34, 41, 56, 49, 57, 42, 35, 28, 21, 14, 7, 15, 22, 29, 36, 43, 50, 58, 51, 59, 44, 37, 30, 23,
    31, 38, 45, 52, 60, 53, 61, 46, 39, 47, 54, 62, 55, 63,
];
static BASIS: LazyLock<[[f64; 8]; 8]> = LazyLock::new(|| {
    std::array::from_fn(|x| {
        std::array::from_fn(|k| {
            if k == 0 {
                0.5_f64.sqrt() * 0.5
            } else {
                0.5 * ((2 * x + 1) as f64 * k as f64 * std::f64::consts::PI / 16.).cos()
            }
        })
    })
});
fn transform(a: [f64; 64]) -> [f64; 64] {
    let mut tmp = [0.; 64];
    for x in 0..8 {
        for y in 0..8 {
            tmp[x * 8 + y] = a[y * 8..][..8]
                .iter()
                .zip(BASIS[x])
                .map(|(v, b)| v * b)
                .sum();
        }
    }
    tmp
}
fn table(b: &mut Bits) -> Option<usize> {
    Some(if b.flag()? { 1 + b.get(1)? } else { 0 })
}
#[derive(Default)]
struct Escape {
    level: usize,
    run: usize,
}
impl Escape {
    fn read(&mut self, b: &mut Bits, book: usize, q: usize) -> Option<(bool, usize, f64)> {
        let mut v = b.code(book)?;
        let mode = if v != 0 {
            0
        } else if b.flag()? {
            1
        } else if b.flag()? {
            2
        } else {
            3
        };
        let (last, run, negative, level) = if mode == 3 {
            let last = b.flag()?;
            if self.level == 0 {
                if q < 8 {
                    self.level = b.get(3)?;
                    if self.level == 0 {
                        self.level = 8 + b.get(1)?
                    }
                } else {
                    self.level = 2;
                    while self.level < 8 && !b.flag()? {
                        self.level += 1
                    }
                }
                self.run = 3 + b.get(2)?;
            }
            (last, b.get(self.run)?, b.flag()?, b.get(self.level)?)
        } else {
            if mode != 0 {
                v = b.code(book)?;
                if v == 0 {
                    return None;
                }
            }
            let run = ((v >> 6) & 63) + if mode == 2 { v >> 20 } else { 0 };
            let level = (v & 63) + if mode == 1 { (v >> 13) & 127 } else { 0 };
            (v & 4096 != 0, run, b.flag()?, level)
        };
        if level == 0 {
            return None;
        }
        let value = (level * 2 * q + ((q - 1) | 1)) as f64;
        Some((last, run, if negative { -value } else { value }))
    }
}
#[derive(Clone, Copy)]
struct Neighbor {
    dc: i32,
    coded: bool,
}
// Inter scan order, measured with one non-zero coefficient at a time.
const INTER: [usize; 64] = [
    0, 8, 1, 2, 9, 16, 24, 17, 10, 3, 4, 11, 18, 25, 32, 40, 48, 56, 41, 33, 26, 19, 12, 5, 6, 13,
    20, 27, 34, 49, 57, 58, 50, 42, 35, 28, 21, 14, 7, 15, 22, 29, 36, 43, 51, 59, 60, 52, 44, 37,
    30, 23, 31, 38, 45, 53, 61, 62, 54, 46, 39, 47, 55, 63,
];
// Books 102..105 map macroblock prefixes to a six-bit residual mask
// and an intra flag. Books 106 and 107 contain biased motion differences
// (six bits per component) or 4096 for a literal pair.
type Vector = [i32; 2];
fn motion(b: &mut Bits, book: usize, neighbors: &[Vector], x: usize, y: usize) -> Option<Vector> {
    let mut v = b.code(book)?;
    if v == 4096 {
        v = b.get(12)?
    }
    let mut result = [0; 2];
    for (i, d) in [(v / 64) as i32 - 32, (v % 64) as i32 - 32]
        .into_iter()
        .enumerate()
    {
        let left = neighbors[x][i];
        let top = neighbors[x + 1][i];
        let right = neighbors[x + 2][i];
        let pred = if y == 0 {
            left
        } else {
            left.clamp(top.min(right), top.max(right))
        };
        result[i] = (pred + d + 32).rem_euclid(64) - 32;
    }
    Some(result)
}
// WMV2 can signal a skip bit for every macroblock, or group the
// bits by row or column and mark an entire group as skipped.
fn skip_map(b: &mut Bits, mw: usize, mh: usize) -> Option<Vec<bool>> {
    let mode = b.get(2)?;
    if mode == 0 {
        return Some(Vec::new());
    }
    let mut map = vec![false; mw * mh];
    let (groups, len) = if mode == 3 { (mw, mh) } else { (mh, mw) };
    for g in 0..groups {
        let all = mode != 1 && b.flag()?;
        for i in 0..len {
            let pos = if mode == 3 { i * mw + g } else { g * mw + i };
            map[pos] = all || b.flag()?;
        }
    }
    Some(map)
}

#[derive(Clone, Copy)]
enum Filter {
    Half(i32),
    Extended(bool),
}
fn predict(
    prev: &[u8],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    mv: Vector,
    filter: Filter,
) -> i32 {
    let [dx, dy] = mv;
    let sx = x as i32 + (dx >> 1);
    let sy = y as i32 + (dy >> 1);
    let at = |i: i32, j: i32| {
        prev[j.clamp(0, height as i32 - 1) as usize * width + i.clamp(0, width as i32 - 1) as usize]
            as i32
    };
    let round = match filter {
        Filter::Half(r) => r,
        Filter::Extended(quarter) => {
            // Filter each row first, saturating the intermediate samples. A
            // horizontal quarter-pixel averages two vertically filtered columns.
            let tap =
                |a: i32, b: i32, c: i32, d: i32| ((9 * (b + c) - a - d + 8) >> 4).clamp(0, 255);
            let column = |half: bool| {
                let row = |y| {
                    if half {
                        tap(at(sx - 1, y), at(sx, y), at(sx + 1, y), at(sx + 2, y))
                    } else {
                        at(sx + (dx & 1), y)
                    }
                };
                if dy & 1 == 0 {
                    row(sy)
                } else {
                    tap(row(sy - 1), row(sy), row(sy + 1), row(sy + 2))
                }
            };
            return if quarter {
                (column(true) + column(false) + 1) >> 1
            } else {
                column(dx & 1 != 0)
            };
        }
    };
    let a = at(sx, sy);
    match (dx & 1, dy & 1) {
        (0, 0) => a,
        (1, 0) => (a + at(sx + 1, sy) + round) >> 1,
        (0, 1) => (a + at(sx, sy + 1) + round) >> 1,
        _ => (a + at(sx + 1, sy) + at(sx, sy + 1) + at(sx + 1, sy + 1) + 1 + round) >> 2,
    }
}

fn picture(
    data: &[u8],
    second: bool,
    w: usize,
    h: usize,
    previous: Option<&[u8]>,
    distance: usize,
) -> Option<Vec<u8>> {
    let mut b = Bits::new(data);
    let inter = match b.get(if second { 1 } else { 2 })? {
        0 => false,
        1 => true,
        _ => return None,
    };
    if inter != previous.is_some() {
        return None;
    }
    if second && !inter {
        b.skip(7)?
    }
    let q = b.get(5)?;
    if q == 0 {
        return None;
    }
    let mut skip = false;
    let mut map = Vec::new();
    let mut extended = false;
    let mut mb = 91;
    let mut mvbook = 107;
    let (chroma, luma, dc) = if inter {
        if second {
            map = skip_map(&mut b, w / 16, h / 16)?;
            let choice = table(&mut b)?;
            mb = 103 + ((q - 1) / 10 + 3 - choice) % 3;
            extended = b.flag()?;
            // Frame-wide 8x8 transform and run/level selection.
            if !b.flag()? || table(&mut b)? != 0 || b.flag()? {
                return None;
            }
            let choice = table(&mut b)?;
            let dc = 92 + b.get(1)? * 2;
            mvbook = 106 + b.get(1)?;
            (97 + choice * 2, 96 + choice * 2, dc)
        } else {
            skip = b.flag()?;
            if b.flag()? {
                return None;
            }
            let choice = table(&mut b)?;
            let dc = 92 + b.get(1)? * 2;
            mvbook = 106 + b.get(1)?;
            mb = 102;
            (97 + choice * 2, 96 + choice * 2, dc)
        }
    } else {
        if second {
            if b.flag()? {
                return None;
            }
        } else {
            if b.get(5)? != 23 {
                return None;
            }
            b.skip(17)?;
        }
        if b.flag()? {
            return None;
        }
        (
            97 + table(&mut b)? * 2,
            96 + table(&mut b)? * 2,
            92 + b.get(1)? * 2,
        )
    };
    let scales = [8 + q.saturating_sub(4) / 2, 8 + q.saturating_sub(3) / 2];
    let empty = scales.map(|scale| Neighbor {
        dc: ((1024 + scale / 2) / scale) as i32,
        coded: false,
    });
    let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
    let stride = 2 * mw + 1;
    let mut neighbors = vec![empty[0]; stride * 3];
    neighbors.resize(stride * 3 + 4 * (mw + 1), empty[1]);
    let mut escape = Escape::default();
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = vec![0; w * h + 2 * cw * ch];
    let mut vectors = vec![[0; 2]; mw + 2];
    for my in 0..mh {
        for mx in 0..mw {
            let skipped = if map.is_empty() {
                skip && b.flag()?
            } else {
                map[my * mw + mx]
            };
            let symbol = if skipped { 0 } else { b.code(mb)? };
            let intra = !inter || symbol >= 64;
            let cbp = symbol & 63;
            let mv = if intra || skipped {
                [0; 2]
            } else {
                motion(&mut b, mvbook, &vectors, mx, my)?
            };
            vectors[mx + 1] = mv;
            let quarter = extended && (mv[0] | mv[1]) & 1 != 0 && b.flag()?;
            if intra && b.flag()? {
                return None;
            }
            for j in 0..6 {
                let color = j >= 4;
                let scale = scales[color as usize];
                let (x, y, width, height, base, row, idx) = if color {
                    (
                        mx,
                        my,
                        cw,
                        ch,
                        w * h + (j - 4) * cw * ch,
                        mw + 1,
                        stride * 3 + (j - 4) * 2 * (mw + 1) + mw + 2 + mx,
                    )
                } else {
                    let x = mx * 2 + j % 2;
                    let y = my * 2 + j / 2;
                    (x, y, w, h, 0, stride, (1 + j / 2) * stride + x + 1)
                };
                let mut coded = cbp & (32 >> j) != 0;
                let d = if intra {
                    let [left, diag, top] =
                        [idx - 1, idx - row - 1, idx - row].map(|i| neighbors[i]);
                    let pred = if (left.dc - diag.dc).abs() < (diag.dc - top.dc).abs() {
                        top.dc
                    } else {
                        left.dc
                    };
                    let mut delta = b.code(dc + color as usize)?;
                    if delta == 119 {
                        delta = b.get(8)?
                    }
                    let d = if delta != 0 && b.flag()? {
                        pred - delta as i32
                    } else {
                        pred + delta as i32
                    };
                    if !color && !inter {
                        coded ^= if left.coded == diag.coded {
                            top.coded
                        } else {
                            left.coded
                        }
                    }
                    d
                } else {
                    0
                };
                neighbors[idx] = if intra {
                    Neighbor { dc: d, coded }
                } else {
                    empty[color as usize]
                };
                let mut a = [0.; 64];
                a[0] = (d * scale as i32) as f64;
                if coded {
                    let mut k = usize::from(intra);
                    loop {
                        let (last, run, v) =
                            escape.read(&mut b, if color || !intra { chroma } else { luma }, q)?;
                        k += run;
                        let scan = if intra { &SCAN } else { &INTER };
                        a[*scan.get(k)?] = v;
                        k += 1;
                        if last {
                            break;
                        }
                    }
                    a = transform(transform(a));
                } else {
                    a.fill((d * scale as i32) as f64 / 8.)
                }
                for r in 0..8.min(height.saturating_sub(y * 8)) {
                    for c in 0..8.min(width.saturating_sub(x * 8)) {
                        let xx = x * 8 + c;
                        let yy = y * 8 + r;
                        let bias = if intra {
                            0
                        } else {
                            let vector = if color {
                                mv.map(|v| (v >> 1) | (v & 1))
                            } else {
                                mv
                            };
                            predict(
                                &previous?[base..],
                                width,
                                height,
                                xx,
                                yy,
                                vector,
                                if extended && !color {
                                    Filter::Extended(quarter)
                                } else {
                                    Filter::Half((distance & 1) as i32)
                                },
                            )
                        };
                        out[base + yy * width + xx] =
                            ((a[r * 8 + c] - if second { 0. } else { 0.000001 }).round() as i32
                                + bias)
                                .clamp(0, 255) as u8;
                    }
                }
            }
        }
        neighbors.copy_within(2 * stride..3 * stride, 0);
        for p in [stride * 3, stride * 3 + 2 * (mw + 1)] {
            neighbors.copy_within(p + mw + 1..p + 2 * (mw + 1), p)
        }
    }
    (b.end - b.pos < 8).then_some(out)
}

// Keep the complete coded macroblock rectangle as the next reference.
// The visible crop is independent of the motion compensation boundary.
#[derive(Default)]
pub(crate) struct Decoder {
    reference: Option<Vec<u8>>,
}
impl Decoder {
    pub(crate) fn decode(
        &mut self,
        data: &[u8],
        second: bool,
        w: usize,
        h: usize,
        distance: usize,
    ) -> Option<Vec<u8>> {
        if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
            return None;
        }
        let width = w.next_multiple_of(16);
        let height = h.next_multiple_of(16);
        let key = distance == 0;
        let prev = if key {
            None
        } else {
            Some(self.reference.as_deref()?)
        };
        let frame = picture(data, second, width, height, prev, distance)?;
        let mut visible = Vec::with_capacity(w * h + 2 * w.div_ceil(2) * h.div_ceil(2));
        let mut start = 0;
        for factor in [1, 2, 2] {
            let stride = width / factor;
            let end = start + stride * (height / factor);
            for row in frame[start..end]
                .chunks_exact(stride)
                .take(h.div_ceil(factor))
            {
                visible.extend_from_slice(&row[..w.div_ceil(factor)]);
            }
            start = end;
        }
        self.reference = Some(frame);
        Some(visible)
    }
}
// A fully skipped WMV1 picture or a WMV2 picture with zero motion and
// no residual can share its reference even when seeking backwards.
pub(crate) fn repeats(data: &[u8], second: bool, w: usize, h: usize) -> Option<()> {
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
        return None;
    }
    let mut b = Bits::new(data);
    let count = w.div_ceil(16) * h.div_ceil(16);
    if second {
        if !b.flag()? || !(1..=10).contains(&b.get(5)?) || b.get(10)? != 0x23 {
            return None;
        }
        for _ in 0..count {
            if b.get(5)? != 4 {
                return None;
            }
        }
    } else {
        if b.get(2)? != 1 || b.get(5)? == 0 || !b.flag()? || b.flag()? {
            return None;
        }
        table(&mut b)?;
        b.skip(2)?;
        for _ in 0..count {
            if !b.flag()? {
                return None;
            }
        }
    }
    let pad = b.end - b.pos;
    (pad < 8 && b.get(pad)? == 0).then_some(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extended_prediction_and_skip_maps() {
        // Three equivalent encodings of a diagonal shift in only the
        // bottom-right macroblock, each with a different CBP table.
        let prev: Vec<_> = (0..2304)
            .map(|i| (2 * (i % 48) + 6 * (i / 48)) as u8)
            .collect();
        let mut expected = None;
        for packet in [
            [0x8d, 0xf9, 0x8c, 0xe8],
            [0x8e, 0xb5, 0x8d, 0xa0],
            [0x8f, 0xd7, 0x8c, 0xd0],
        ] {
            let frame = picture(&packet, true, 48, 32, Some(&prev), 1).unwrap();
            assert_eq!(&frame[..48 * 16], &prev[..48 * 16]);
            assert_eq!(frame[20 * 48 + 31], 182);
            assert_eq!(frame[20 * 48 + 35], 188);
            assert_eq!(&frame, expected.get_or_insert_with(|| frame.clone()));
            assert!(picture(&packet[..2], true, 48, 32, Some(&prev), 1).is_none());
        }
        let p = [0, 0, 255, 255];
        assert_eq!(predict(&p, 4, 1, 1, 0, [1, 0], Filter::Extended(true)), 192);
        assert_eq!(predict(&p, 4, 1, 0, 0, [1, 0], Filter::Extended(false)), 0);
    }
    #[test]
    fn half_sample_edges_and_rounding() {
        let p = [3, 10, 5, 8];
        assert_eq!(predict(&p, 2, 2, 0, 0, [1, 0], Filter::Half(0)), 6);
        assert_eq!(predict(&p, 2, 2, 0, 0, [1, 0], Filter::Half(1)), 7);
        assert_eq!(predict(&p, 2, 2, 1, 1, [-1, -1], Filter::Half(1)), 7);
        assert_eq!(predict(&p, 2, 2, 0, 1, [-31, 31], Filter::Half(0)), 5);
        assert!(
            Decoder::default()
                .decode(&[0x47, 0x7c], false, 16, 16, 1)
                .is_none()
        );
    }
    #[test]
    fn neutral_macroblock_and_truncation() {
        for (second, packet) in [
            (false, &[7, 124, 140, 58, 245, 80, 0][..]),
            (true, &[0, 24, 106, 160][..]),
        ] {
            assert_eq!(
                picture(packet, second, 16, 16, None, 0).unwrap(),
                vec![128; 384]
            );
            for end in 0..packet.len() {
                assert!(picture(&packet[..end], second, 16, 16, None, 0).is_none());
            }
        }
    }
    #[test]
    fn reject_changed_or_incomplete_repeats() {
        for (second, packet) in [(false, &[0x47, 0x7c][..]), (true, &[0x8c, 0x23, 0x20][..])] {
            repeats(packet, second, 16, 16).unwrap();
            let mut changed = packet.to_vec();
            *changed.last_mut().unwrap() ^= if second { 32 } else { 4 };
            assert!(repeats(&changed, second, 16, 16).is_none());
            assert!(repeats(&packet[..packet.len() - 1], second, 16, 16).is_none());
        }
    }
}

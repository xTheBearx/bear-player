// WMV1 and WMV2 intra pictures. Prefix books 91..101 use the shared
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
pub(crate) fn picture(data: &[u8], second: bool, w: usize, h: usize) -> Option<Vec<u8>> {
    let mut b = Bits::new(data);
    if b.get(if second { 1 } else { 2 })? != 0 {
        return None;
    }
    if second {
        b.skip(7)?
    }
    let q = b.get(5)?;
    if q == 0 {
        return None;
    }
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
    let chroma = 97 + table(&mut b)? * 2;
    let luma = 96 + table(&mut b)? * 2;
    let dc = 92 + b.get(1)? * 2;
    let scale = 8 + q.saturating_sub(4) / 2;
    let empty = Neighbor {
        dc: ((1024 + scale / 2) / scale) as i32,
        coded: false,
    };
    let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
    let stride = 2 * mw + 1;
    let mut neighbors = vec![empty; stride * 3 + 2 * (mw + 1) * 2];
    let mut escape = Escape::default();
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = vec![0; w * h + 2 * cw * ch];
    for my in 0..mh {
        for mx in 0..mw {
            let cbp = b.code(91)?;
            if b.flag()? {
                return None;
            }
            for j in 0..6 {
                let color = j >= 4;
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
                let [left, diag, top] = [idx - 1, idx - row - 1, idx - row].map(|i| neighbors[i]);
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
                let mut coded = cbp & (32 >> j) != 0;
                if !color {
                    coded ^= if left.coded == diag.coded {
                        top.coded
                    } else {
                        left.coded
                    }
                }
                neighbors[idx] = Neighbor { dc: d, coded };
                let mut a = [0.; 64];
                a[0] = (d * scale as i32) as f64;
                if coded {
                    let mut k = 0;
                    loop {
                        let (last, run, v) =
                            escape.read(&mut b, if color { chroma } else { luma }, q)?;
                        k += run + 1;
                        a[*SCAN.get(k)?] = v;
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
                        out[base + (y * 8 + r) * width + x * 8 + c] =
                            (a[r * 8 + c] - if second { 0. } else { 0.000001 })
                                .round()
                                .clamp(0., 255.) as u8;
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

// A fully skipped WMV1 picture or a WMV2 picture with zero motion and
// no residual can share its reference even when seeking backwards.
pub(crate) fn repeats(data: &[u8], second: bool, w: usize, h: usize) -> Option<()> {
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
        return None;
    }
    let mut b = Bits::new(data);
    let count = w.div_ceil(16) * h.div_ceil(16);
    if second {
        if !b.flag()? || b.get(5)? == 0 || b.get(10)? != 0x23 {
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
    fn neutral_macroblock_and_truncation() {
        for (second, packet) in [
            (false, &[7, 124, 140, 58, 245, 80, 0][..]),
            (true, &[0, 24, 106, 160][..]),
        ] {
            assert_eq!(picture(packet, second, 16, 16).unwrap(), vec![128; 384]);
            for end in 0..packet.len() {
                assert!(picture(&packet[..end], second, 16, 16).is_none());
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

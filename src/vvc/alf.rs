// Adaptive loop filter with its use of luma for chroma, H.266 8.8.5.
use super::{aps::*, filter::*, picture::*, tables::*};
/// Place of every coefficient after turning a filter.
const TURNS: [[u8; 12]; 4] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
    [9, 4, 10, 8, 1, 5, 11, 7, 3, 0, 2, 6],
    [0, 3, 2, 1, 8, 7, 6, 5, 4, 9, 10, 11],
    [9, 8, 10, 4, 3, 7, 11, 5, 1, 0, 2, 6],
];
/// Samples with enough of their neighbourhood.
struct Source<'a> {
    d: &'a [u16],
    at: usize,
    stride: usize,
}
/// An area of the picture whose filters see the same limits.
#[derive(Clone, Copy)]
struct Area {
    /// First sample and the one after the last.
    x: [usize; 2],
    y: [usize; 2],
    /// Limits across and down that replace samples beyond them.
    closed: [[bool; 2]; 2],
    /// Corners before and behind that belong to other slices.
    corner: [bool; 2],
}
/// Distance of a line from the line above which later rows are not needed,
/// as offsets of the filter's lines and the shift of the result.
fn reach(y: usize, bound: usize) -> (usize, u32) {
    let d = if y >= bound { y - bound } else { bound - 1 - y };
    (d, if d == 0 { 10 } else { 7 })
}
type Rows<const N: usize> = [[i16; 128]; N];
/// Like `clamp`, whose check of the limits would prevent vectors.
#[inline(always)]
fn bound(v: i16, k: i16) -> i16 {
    v.max(-k).min(k)
}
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
    fn chroma_line(
        out: &mut [u16],
        source: (&[u16], usize, usize),
        reach: usize,
        value: &[i16; 6],
        clip: &[i16; 6],
        shift: u32,
        top: i16,
    ) {
        let (d, at, stride) = source;
        let n = out.len().min(128);
        let mut sum = [0i32; 128];
        let line = |k: usize| k.min(reach) * stride;
        let [a, b] = [line(1), line(2)];
        let taps = [b, a.wrapping_add(1), a, a.wrapping_sub(1), 2, 1];
        let now = &d[at..][..n];
        for t in 0..6 {
            let p = &d[at.wrapping_add(taps[t])..][..n];
            let q = &d[at.wrapping_sub(taps[t])..][..n];
            let (f, k) = (value[t] as i32, clip[t]);
            for i in 0..n {
                let v = bound(p[i] as i16 - now[i] as i16, k)
                    + bound(q[i] as i16 - now[i] as i16, k);
                sum[i] += v as i32 * f
            }
        }
        for i in 0..n {
            let v = now[i] as i32 + ((sum[i] + (1 << (shift - 1))) >> shift);
            out[i] = v.clamp(0, top as i32) as u16
        }
    }
}
wide! {
    /// Correct a line of chroma by differences of luma.
    fn cross_line(
        out: &mut [u16],
        d: &[u16],
        at: usize,
        offsets: (usize, usize, usize),
        dx: usize,
        f: &[i16; 7],
        depth: usize,
    ) {
        let (up, low, low2) = offsets;
        let half = 1i32 << (depth - 1);
        let f = f.map(|v| v as i32);
        for (i, v) in out.iter_mut().enumerate() {
            let at = at + (i << dx);
            let now = d[at] as i32;
            let g = |p: usize| d[p] as i32 - now;
            let sum = f[0] * g(at - up)
                + f[1] * g(at - 1)
                + f[2] * g(at + 1)
                + f[3] * g(at + low - 1)
                + f[4] * g(at + low)
                + f[5] * g(at + low + 1)
                + f[6] * g(at + low2);
            let add = ((sum + 64) >> 7).clamp(-half, half - 1);
            *v = (*v as i32 + add).clamp(0, 2 * half - 1) as u16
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
mod region;
use region::source;
#[derive(Clone, Copy)]
struct Region {
    size: (usize, usize),
    from: usize,
    bound: usize,
    depth: usize,
}
struct Band {
    size: usize,
    top: usize,
    last: usize,
}
impl Band {
    fn limit(&self, dy: usize, luma: bool) -> usize {
        let size = self.size;
        let last = self.last;
        if luma {
            if last <= size - 4 {
                usize::MAX / 2
            } else {
                size - 4
            }
        } else if last < size - 4 {
            usize::MAX / 2
        } else {
            (size >> dy) - 2
        }
    }
}
impl Frame<'_> {
    pub fn alf(&mut self, row: usize, strips: &mut Strips) {
        if !self.s.alf {
            return;
        }
        let cols = self.pic.ctbs;
        let list = &self.side.filters[row * cols..][..cols];
        let cross = list.iter().any(|v| v.cross != [0; 2]);
        for c in 0..self.pic.planes.len() {
            let (y0, y1) = self.lines(row, c);
            let used = list.iter().any(|v| v.on[c]) || c == 0 && cross;
            strips.alf[c].load(&self.pic.planes[c], y0, y1, used)
        }
        let slices = std::mem::take(&mut self.pic.slices);
        for x in 0..cols {
            let v = self.side.filters[row * cols + x];
            let slice = self.pic.slice[row * cols + x];
            if slice == Canvas::NONE || v.on == [false; 3] && v.cross == [0; 2] {
                continue;
            }
            for a in self.areas(x, row) {
                self.adapt((&v, &slices[slice as usize]), a, row, strips)
            }
        }
        self.pic.slices = slices
    }
    fn adapt(
        &mut self,
        (v, info): (&Choice, &SliceInfo),
        a: Area,
        row: usize,
        strips: &mut Strips,
    ) {
        let planes = self.pic.planes.len();
        for c in 0..planes {
            let (dx, dy) = if c > 0 { (self.dx, self.dy) } else { (0, 0) };
            let area = Area {
                x: a.x.map(|v| v >> dx),
                y: a.y.map(|v| v >> dy),
                ..a
            };
            let crossing = c > 0 && v.cross[c - 1] != 0;
            if !v.on[c] && !crossing {
                continue;
            }
            if v.on[c] {
                self.adapt_component((v, info), area, (c, row, dy), strips);
            }
            if crossing {
                self.cross_component((v, info), (a, area), (c, row), strips);
            }
        }
    }
    fn band(&self, row: usize, dy: usize) -> Band {
        let size = 1 << self.s.ctb;
        let top = (row * size) >> dy;
        // Rows of tree blocks are separated by a line inside.
        let last = self.pic.planes[0].h - row * size;

        Band { size, top, last }
    }
    fn adapt_component(
        &mut self,
        (v, info): (&Choice, &SliceInfo),
        area: Area,
        (c, row, dy): (usize, usize, usize),
        strips: &mut Strips,
    ) {
        let band = self.band(row, dy);
        let region = Region {
            size: area.size(),
            from: area.y[0] - band.top,
            bound: band.limit(dy, c == 0),
            depth: self.s.depth,
        };
        let src = source(&strips.alf[c], &mut strips.patch, area);
        let p = &mut self.pic.planes[c];
        let start = area.y[0] * p.stride + area.x[0];
        let output = (&mut p.data[start..], p.stride);
        if c == 0 {
            let set = v.set as usize;
            let own = set.checked_sub(16).and_then(|i| info.luma.get(i));
            luma::luma(output, region, &src, (own.map(|f| &**f), set))
        } else if let Some(t) = info
            .chroma
            .as_ref()
            .and_then(|f| f.chroma.get(v.other[c - 1] as usize))
        {
            chroma(output, region, &src, t)
        }
    }
    fn cross_component(
        &mut self,
        (v, info): (&Choice, &SliceInfo),
        (a, area): (Area, Area),
        (c, row): (usize, usize),
        strips: &mut Strips,
    ) {
        let band = self.band(row, self.dy);
        let Some(f) = info.cross[c - 1]
            .as_ref()
            .and_then(|f| f.cross[c - 1].get(v.cross[c - 1] as usize - 1))
        else {
            return;
        };
        let src = source(&strips.alf[0], &mut strips.patch, a);
        let p = &mut self.pic.planes[c];
        let sub = (self.dx, self.dy);
        let region = Cross {
            band,
            sub,
            depth: self.s.depth,
            area,
        };
        region.apply(p, &src, f);
    }
}
fn chroma((out, stride): (&mut [u16], usize), region: Region, src: &Source, t: &Taps<6>) {
    let Region {
        size: (w, h),
        depth,
        bound,
        from,
    } = region;
    let clip = t.clip.map(|i| limit(i, depth));
    for y in 0..h {
        let (d, shift) = reach(y + from, bound);
        chroma_line(
            &mut out[y * stride..][..w],
            (src.d, src.at + y * src.stride, src.stride),
            d,
            &t.value,
            &clip,
            shift,
            ((1i32 << depth) - 1) as i16,
        )
    }
}
struct Cross {
    band: Band,
    sub: (usize, usize),
    depth: usize,
    area: Area,
}
impl Cross {
    fn apply(&self, p: &mut Plane, src: &Source, f: &[i16; 7]) {
        let (dx, dy) = self.sub;
        let (top, size) = (self.band.top, self.band.size);
        let bound = self.band.limit(dy, true);
        let (area, depth) = (self.area, self.depth);
        let (w, h) = area.size();
        for y in 0..h {
            let luma = (y + area.y[0] - top) << dy;
            if dy == 0 && (luma == size - 3 || luma == size - 4) {
                continue;
            }
            let (d, _) = reach(luma, bound);
            let at = (area.y[0] + y) * p.stride + area.x[0];
            let line = |k: usize| k.min(d) * src.stride;
            cross_line(
                &mut p.data[at..][..w],
                src.d,
                src.at + (y << dy) * src.stride,
                (line(1), line(1), line(2)),
                dx,
                f,
                depth,
            )
        }
    }
}
fn limit(i: u8, depth: usize) -> i16 {
    (1i32 << (depth - [0, 3, 5, 7][i as usize & 3])).min(i16::MAX as i32) as i16
}
mod luma;

#[test]
fn last_row_luma_and_chroma_bounds_differ_at_exactly_four_lines() {
    let band = Band {
        top: 0,
        size: 64,
        last: 60,
    };
    assert_eq!(band.limit(1, true), usize::MAX / 2);
    assert_eq!(band.limit(1, false), 30);
    let band = Band { last: 61, ..band };
    assert_eq!(band.limit(1, true), 60);
    assert_eq!(band.limit(0, false), 62);
}

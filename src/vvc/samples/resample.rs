//! Reference resampling and reduced-precision search windows.
use super::*;

impl Reader {
    /// Read from a picture of another size.
    pub(super) fn scaled(
        &self,
        (t, c): (&Target, usize),
        [x, y, w, h]: [usize; 4],
        (v, r): (Vector, Request),
        (long, out): (&mut Vec<i16>, &mut Samples),
    ) {
        let (dx, dy) = if c == 0 { (0, 0) } else { self.sub };
        let bits = if c == 0 { 4 } else { 5 };
        // Whole sample and phase of every column or row.
        let line = |at: usize, v: i32, i: usize, d: usize| {
            let scale = t.scale[i] as i64;
            let v = (v << (bits - 4 - if c == 0 { 0 } else { d })) as i64;
            let origin = (self.origin[i] >> d) as i64;
            let mut start = (((at as i64 - origin) << bits) + v) * scale;
            if c > 0 && !self.collocated[i] {
                start += 8 * (scale - (1 << 14))
            }
            let half = 8 << bits;
            let start = start.signum() * ((start.abs() + half) >> (bits + 4));
            let step = (scale + 8) >> 4;
            let frame = (t.pic.window[i] as i64) << 10 >> d;
            let down = 10 - bits;
            move |n: usize| {
                let v = (start + n as i64 * step + frame + (1 << (down - 1))) >> down;
                let v = v.clamp(-1 << 24, 1 << 24);
                ((v >> bits) as i32, (v & ((1 << bits) - 1)) as usize)
            }
        };
        let (column, row) = (line(x, v.x, 0, dx), line(y, v.y, 1, dy));
        let limits = self.limits(t, c);
        let kind = t.scale.map(|s| (s > 20480) as usize + (s > 28672) as usize);
        let shift = self.depth as u32 - 8;
        let p = &t.pic.planes[c];
        let taps = |i: usize, f: usize| -> &[i16] {
            if c > 0 {
                &CHROMA[kind[i]][f]
            } else if f == 8 && r.half && t.scale[i] == 1 << 14 {
                &HALF
            } else if r.affine {
                &SMALL[kind[i]][f]
            } else {
                &LUMA[kind[i]][f]
            }
        };
        let count = if c == 0 { 8 } else { 4 };
        let before = count as i32 / 2 - 1;
        let first = row(0).0 - before;
        let rows = (row(h - 1).0 - first) as usize + count - before as usize;
        long.clear();
        long.resize(rows * w, 0);
        for (j, o) in long.chunks_exact_mut(w).enumerate() {
            let at = (first + j as i32).clamp(limits[1], limits[3] - 1) as usize;
            let s = &p.data[at * p.stride..][..p.w];
            for (i, o) in o.iter_mut().enumerate() {
                let (at, f) = column(i);
                let mut sum = 0;
                for (k, &t) in taps(0, f).iter().enumerate() {
                    let at = (at + k as i32 - before).clamp(limits[0], limits[2] - 1);
                    sum += t as i32 * s[at as usize] as i32
                }
                *o = ((sum >> shift) - BIAS) as i16
            }
        }
        for (j, o) in out[ONE..].chunks_mut(ROW).take(h).enumerate() {
            let (at, f) = row(j);
            let top = (at - before - first) as usize * w;
            let t = taps(1, f);
            for (i, o) in o[..w].iter_mut().enumerate() {
                let sum = t.iter().enumerate();
                let sum: i32 = sum
                    .map(|(k, &t)| t as i32 * long[top + k * w + i] as i32)
                    .sum();
                *o = (sum >> 6) as i16
            }
        }
    }
    /// Read around a block with simple filters for a search, with ten bits.
    pub fn rough(
        &self,
        t: &Target,
        [x, y, w, h]: [usize; 4],
        v: Vector,
        room: &mut Room,
        out: &mut Rough,
    ) {
        let area = [
            x as i32 + (v.x >> 4) - 2,
            y as i32 + (v.y >> 4) - 2,
            w as i32 + 5,
            h as i32 + 5,
        ];
        let p = &t.pic.planes[0];
        let limits = self.limits(t, 0);
        let (src, stride) = window(p, limits, area, None, self.wrap, &mut room.pad);
        bilinear(src, stride, out, w + 4, h + 4, v, self.depth as u32 - 6)
    }
}
/// Samples around a block of 16x16 for the search of better vectors.
pub const SIDE: usize = 24;
pub type Rough = [i16; SIDE * 20];
wide! {
    fn bilinear(
        src: &[u16], stride: usize, out: &mut Rough, w: usize, h: usize, v: Vector, shift: u32,
    ) {
        if w == 12 {
            blend::<12>(src, stride, out, h, v, shift)
        } else {
            blend::<20>(src, stride, out, h, v, shift)
        }
    }
}
#[inline(always)]
fn blend<const N: usize>(
    src: &[u16],
    stride: usize,
    out: &mut Rough,
    h: usize,
    v: Vector,
    shift: u32,
) {
    let mut temp = [[0u16; N]; 21];
    let (a, b) = ((v.x & 15) as u16, (v.y & 15) as u16);
    for (o, s) in temp.iter_mut().zip(src.chunks(stride)).take(h + 1) {
        let (p, q) = (&s[..N], &s[1..N + 1]);
        for i in 0..N {
            // Half of the sum fits 16 bits, and its last bit has no effect.
            let v = ((16 - a) * p[i] + a * q[i]) >> 1;
            o[i] = (v + (1 << (shift - 2))) >> (shift - 1)
        }
    }
    for (y, o) in out.as_chunks_mut::<SIDE>().0.iter_mut().take(h).enumerate() {
        let (p, q) = (temp[y], temp[y + 1]);
        let mut line = [0i16; N];
        for i in 0..N {
            line[i] = (((16 - b) * p[i] + b * q[i] + 8) >> 4) as i16
        }
        o[..N].copy_from_slice(&line)
    }
}

// RFC 6716 sections 4.1 and 4.2. The range coder works from the high
// end of the interval. The first symbol absorbs integer division errors.
mod celt;
mod model;
mod tables;
use tables::*;
struct Range<'a> {
    data: &'a [u8],
    pos: usize,
    raw_bits: usize,
    range: u32,
    value: u32,
}
impl<'a> Range<'a> {
    fn new(data: &'a [u8]) -> Self {
        let mut s = Self {
            data,
            pos: 0,
            raw_bits: 0,
            range: 128,
            value: 127 - (data.first().copied().unwrap_or(0) >> 1) as u32,
        };
        s.normalize();
        s
    }
    fn normalize(&mut self) {
        // RFC 6716 section 4.1.2.1 requires zero extension at frame boundaries.
        while self.range <= 1 << 23 {
            let byte = |i| self.data.get(i).copied().unwrap_or(0) as u32;
            let next = ((byte(self.pos) << 7) | (byte(self.pos + 1) >> 1)) & 255;
            self.pos += 1;
            self.range <<= 8;
            self.value = (self.value << 8) | (255 - next);
        }
    }
    fn read(&mut self, p: &[i32]) -> usize {
        let step = self.range >> 8;
        let mut high = 256;
        for (i, &mass) in p.iter().enumerate() {
            high -= mass as u32;
            let bottom = high * step;
            if self.value >= bottom {
                self.value -= bottom;
                self.range = if i == 0 {
                    self.range - bottom
                } else {
                    step * mass as u32
                };
                self.normalize();
                return i;
            }
        }
        unreachable!()
    }
    fn bit(&mut self) -> bool {
        self.read(&[128, 128]) != 0
    }
    fn shell(&mut self, x: &mut [i32], n: usize, level: usize) {
        if n == 0 {
            return;
        }
        if x.len() == 1 {
            x[0] = n as i32;
            return;
        }
        let a = self.read(SPLIT[level * 16 + n - 1]);
        let (l, r) = x.split_at_mut(x.len() / 2);
        self.shell(l, a, level + 1);
        self.shell(r, n - a, level + 1)
    }
    fn excitation(&mut self, kind: usize, len: usize) -> Vec<f64> {
        let mut seed = self.read(&[64; 4]) as u32;
        let rate = self.read(RATE[usize::from(kind >= 4)]);
        let mut blocks = Vec::new();
        for _ in 0..len.div_ceil(16) {
            let mut n = self.read(PULSE[rate]);
            let mut bits = 0;
            while n == 17 {
                bits += 1;
                n = self.read(PULSE[if bits == 10 { 10 } else { 9 }]);
            }
            blocks.push((n, bits, [0; 16]));
        }
        for (n, _, x) in &mut blocks {
            self.shell(x, *n, 0)
        }
        for (_, bits, x) in &mut blocks {
            for a in x {
                for _ in 0..*bits {
                    *a = *a * 2 + self.read(&[136, 120]) as i32;
                }
            }
        }
        let mut e = vec![];
        for (n, _, x) in blocks {
            for mut a in x {
                if a != 0 && self.read(SIGN[kind * 7 + n.min(6)]) == 0 {
                    a = -a
                }
                let offset = [25, 60, 25, 60, 8, 25][kind];
                let v = (a * 256 - a.signum() * 20 + offset) as f64 / 8388608.;
                seed = seed.wrapping_mul(196314165).wrapping_add(907633515);
                e.push(if seed >> 31 != 0 { -v } else { v });
                seed = seed.wrapping_add(a as u32);
            }
        }
        e
    }
    fn lsf(&mut self, wb: usize, voiced: bool) -> Vec<i32> {
        let index = wb * 32 + self.read(LSF[2 * wb + voiced as usize]);
        let book = BOOK[index];
        let d = book.len();
        let mut v = vec![];
        for &pdf in SELECT[index] {
            let mut a = self.read(SECOND[pdf as usize]) as i32 - 4;
            if a.abs() == 4 {
                a += a.signum() * self.read(EXT[0]) as i32
            }
            v.push(a);
        }
        let mut res = 0;
        for k in (0..d).rev() {
            let a = v[k];
            let pred = if k + 1 == d {
                0
            } else {
                PRED[WEIGHT[index][k] as usize][k]
            };
            res = ((res * pred) >> 8) + (((a * 1024 - a.signum() * 102) * [11796, 9830][wb]) >> 16);
            let lo = if k == 0 { 0 } else { book[k - 1] };
            let hi = book.get(k + 1).copied().unwrap_or(256);
            let square = (1024 / (book[k] - lo) + 1024 / (hi - book[k])) << 16;
            let i = 32 - square.leading_zeros();
            let f = (square >> (i - 8)) & 127;
            let y = if i & 1 != 0 { 32768 } else { 46214 } >> ((32 - i) / 2);
            let w = y + ((213 * f * y) >> 16);
            v[k] = (book[k] * 128 + res * 16384 / w).clamp(0, 32767);
        }
        let min = MIN[wb];
        for _ in 0..20 {
            let (k, gap) = (0..=d)
                .map(|i| {
                    (
                        i,
                        v.get(i).copied().unwrap_or(32768)
                            - if i == 0 { 0 } else { v[i - 1] }
                            - min[i],
                    )
                })
                .min_by_key(|p| p.1)
                .unwrap();
            if gap >= 0 {
                return v;
            }
            if k == 0 {
                v[0] = min[0]
            } else if k == d {
                v[d - 1] = 32768 - min[d]
            } else {
                let half = min[k] / 2;
                let mid = ((v[k] + v[k - 1] + 1) / 2).clamp(
                    min[..k].iter().sum::<i32>() + half,
                    32768 - min[k + 1..].iter().sum::<i32>() - half,
                );
                v[k - 1] = mid - half;
                v[k] = v[k - 1] + min[k];
            }
        }
        v.sort_unstable();
        let mut a = 0;
        for k in 0..d {
            a = v[k].max(a + min[k]);
            v[k] = a
        }
        a = 32768;
        for k in (0..d).rev() {
            a = v[k].min(a - min[k + 1]);
            v[k] = a
        }
        v
    }
}

fn lpc(v: &[i32]) -> Vec<f64> {
    let d = v.len();
    let mut c = vec![0i64; d];
    for (&n, &k) in v.iter().zip(ORDER[usize::from(d == 16)]) {
        let i = (n >> 8) as usize;
        let f = n & 255;
        c[k as usize] = ((COS[0][i] * (256 - f) + COS[0][i + 1] * f + 4) >> 3) as i64;
    }
    let poly = |start| {
        let mut p = vec![65536i64];
        for &a in c.iter().skip(start).step_by(2) {
            let mut b = vec![0; p.len() + 2];
            for (j, &x) in p.iter().enumerate() {
                b[j] += x;
                b[j + 1] -= (a * x + 32768) >> 16;
                b[j + 2] += x
            }
            p = b;
        }
        p
    };
    let p = poly(0);
    let q = poly(1);
    (0..d)
        .map(|k| ((q[k] - q[k + 1] - p[k] - p[k + 1] + 16) >> 5) as f64 / 4096.)
        .collect()
}
#[derive(Default, Clone)]
struct Silk {
    history: Vec<f64>,
    prev: Vec<i32>,
    log: i32,
    pitch: i32,
}
impl Silk {
    fn frame(
        &mut self,
        r: &mut Range,
        bw: usize,
        active: bool,
        short: bool,
        first: bool,
        scale_coded: bool,
    ) -> Option<Vec<f64>> {
        let khz = 8 + 4 * bw;
        let wb = usize::from(bw == 2);
        let n = khz * 5;
        let count = if short { 2 } else { 4 };
        let kind = if active {
            2 + r.read(&[24, 74, 148, 10])
        } else {
            r.read(&[26, 230])
        };
        let voiced = kind >= 4;
        let mut gains = vec![];
        for i in 0..count {
            if first && i == 0 {
                let g = 8 * r.read(GAIN[kind / 2]) + r.read(&[32; 8]);
                self.log = (g as i32).max(self.log - 16)
            } else {
                let delta = r.read(DELTA[0]) as i32;
                self.log = (self.log + delta - 4).max(2 * delta - 16).clamp(0, 63)
            }
            let log = ((0x1D1C71 * self.log) >> 16) + 2090;
            let f = log & 127;
            let base = 1i64 << (log >> 7);
            gains.push(
                (base + ((((-174 * f * (128 - f)) >> 16) + f) as i64) * (base >> 7)) as f64
                    / 65536.,
            );
        }
        let lsf = r.lsf(wb, voiced);
        let mut w = if short { 4 } else { r.read(INTERP[0]) as i32 };
        if self.prev.len() != lsf.len() {
            w = 4
        }
        let late = lpc(&lsf);
        let early = if w == 4 {
            late.clone()
        } else {
            lpc(&self
                .prev
                .iter()
                .zip(&lsf)
                .map(|(&a, &b)| a + ((w * (b - a)) >> 2))
                .collect::<Vec<_>>())
        };
        self.prev = lsf;
        let mut taps = vec![];
        let mut lag = vec![];
        let mut scale = 15565. / 16384.;
        if voiced {
            let delta = if !first && self.pitch != 0 {
                r.read(CHANGE[0])
            } else {
                0
            };
            self.pitch = if delta != 0 {
                self.pitch + delta as i32 - 9
            } else {
                (khz * 2 + khz / 2 * r.read(HIGH[0]) + r.read(LOW[bw])) as i32
            };
            let idx = 2 * usize::from(bw != 0) + usize::from(!short);
            for &off in LAG[[0, 3, 14, 26][idx] + r.read(CONTOUR[idx])] {
                lag.push((self.pitch + off).clamp(2 * khz as i32, 18 * khz as i32) as usize);
            }
            let period = r.read(PERIOD[0]);
            for _ in 0..count {
                taps.push(TAPS[[0, 8, 24][period] + r.read(FILTER[period])]);
            }
            if scale_coded {
                scale = [15565., 12288., 8192.][r.read(&[128, 64, 64])] / 16384.;
            }
        } else {
            self.pitch = 0
        }
        let excitation = r.excitation(kind, count * n);
        let mut x = std::mem::take(&mut self.history);
        x.resize(320, 0.);
        let mut residual = vec![0.; 320 + n * count];
        for s in 0..count {
            let start = 320 + s * n;
            let a = if s < 2 { &early } else { &late };
            let predict = |x: &[f64], j: usize| {
                a.iter()
                    .enumerate()
                    .map(|(k, t)| t * x[j - k - 1])
                    .sum::<f64>()
            };
            if voiced {
                let boundary = if s >= 2 && w < 4 { 320 + 2 * n } else { 320 };
                for j in start - lag[s] - 2..start {
                    if j < boundary {
                        residual[j] = (x[j] - predict(&x, j)).clamp(-1., 1.)
                            * if boundary == 320 { scale } else { 1. };
                    }
                }
            }
            for j in start..start + n {
                let mut v = excitation[j - 320] * gains[s];
                if voiced {
                    for k in 0..5 {
                        v += residual[j - lag[s] + 2 - k] * taps[s][k] as f64 / 128.;
                    }
                }
                residual[j] = v;
                let out = v + predict(&x, j);
                if !out.is_finite() || out.abs() > 16. {
                    return None;
                }
                x.push(out);
            }
        }
        self.history = x[x.len() - 320..].to_vec();
        Some(x.split_off(320))
    }
}

fn weights(r: &mut Range) -> [f64; 2] {
    let table = [
        -13732, -10050, -8266, -7526, -6500, -5000, -2950, -820, 820, 2950, 5000, 6500, 7526, 8266,
        10050, 13732,
    ];
    let n = r.read(&[
        7, 2, 1, 1, 1, 10, 24, 8, 1, 1, 3, 23, 92, 23, 3, 1, 1, 8, 24, 10, 1, 1, 1, 2, 7,
    ]);
    let mut weight = |group: usize| {
        let i: usize = 3usize * group + r.read(&[85, 86, 85]);
        let f = 2 * r.read(&[51, 51, 52, 51, 51]) as i32 + 1;
        (table[i] + (((table[i + 1] - table[i]) * 6554) >> 16) * f) as f64 / 8192.
    };
    let a = weight(n / 5);
    let b = weight(n % 5);
    [a - b, b]
}
impl Decoder {
    fn decode(&mut self, toc: u8, r: &mut Range) -> Option<Vec<[f64; 2]>> {
        let config = if toc >= 96 {
            8 + ((toc >> 3) & 1) as usize
        } else {
            (toc >> 3) as usize
        };
        let stereo = toc & 4 != 0;
        let count = [1, 1, 2, 3][config % 4];
        let bw = config / 4;
        let short = config % 4 == 0;

        let mut active = [[false; 3]; 2];
        let mut recovery = [0; 2];
        for c in 0..=stereo as usize {
            for a in &mut active[c][..count] {
                *a = r.bit()
            }
            recovery[c] = r.bit() as usize;
        }
        for mask in &mut recovery {
            if *mask != 0 && count > 1 {
                *mask = r.read(if count == 2 {
                    &[0, 53, 53, 150]
                } else {
                    &[0, 41, 20, 29, 41, 15, 28, 82]
                });
            }
        }
        // Redundant frames refer to earlier playback. Consume their symbols without
        // modifying either regular prediction history.
        for i in 0..count {
            let side = recovery[1] >> i & 1 != 0;
            for (c, &mask) in recovery.iter().enumerate() {
                if mask >> i & 1 == 0 {
                    continue;
                }
                if stereo && c == 0 {
                    weights(r);
                    if !side {
                        r.read(&[192, 64]);
                    }
                }
                let independent = i == 0 || mask >> (i - 1) & 1 == 0;
                self.fec[c].frame(r, bw, true, short, independent, independent)?;
            }
        }
        let mut out = vec![];
        for i in 0..count {
            let next = if stereo { weights(r) } else { [0.; 2] };
            let coded = stereo && (active[1][i] || r.read(&[192, 64]) == 0);
            let mid = self
                .silk
                .frame(r, bw, active[0][i], short, i == 0, i == 0)?;
            let side = if coded {
                let reset = i == 0 || self.side.prev.is_empty();
                self.side.frame(r, bw, active[1][i], short, reset, i == 0)?
            } else {
                self.side = Silk::default();
                vec![0.; mid.len()]
            };
            for (j, (&m, &s)) in mid.iter().zip(&side).enumerate() {
                let m = m.clamp(-1., 1.);
                let t = ((j + 1) as f64 / ((8 + bw * 4) * 8) as f64).min(1.);
                let w = |k: usize| self.weights[k] * (1. - t) + next[k] * t;
                let diff = self.last[2]
                    + w(1) * self.last[1]
                    + w(0) * (self.last[0] + 2. * self.last[1] + m) * 0.25;
                out.push([self.last[1] + diff, self.last[1] - diff]);
                self.last = [self.last[1], m, s.clamp(-1., 1.)];
            }
            self.weights = next;
        }
        Some(out)
    }
}
use crate::{Media, Pcm, vorbis::Ogg};
use std::io::{Read, Seek, SeekFrom};

// RFC 6716 section 3.2. Decode the framing before indexing any bytes.
type Frames<'a> = (u8, Vec<&'a [u8]>, usize);

fn length(b: &mut &[u8]) -> Option<usize> {
    let (&first, rest) = b.split_first()?;
    *b = rest;
    if first < 252 {
        return Some(first as usize);
    }
    let (&extra, rest) = b.split_first()?;
    *b = rest;
    Some(first as usize + 4 * extra as usize)
}

fn frame_size(toc: u8) -> usize {
    if toc >= 128 {
        120 << (toc >> 3 & 3)
    } else if toc >= 96 {
        480 << ((toc >> 3) & 1)
    } else {
        [480, 960, 1920, 2880][(toc >> 3 & 3) as usize]
    }
}
// RFC 6716 Appendix B. All but the last stream carry one extra
// length after the ordinary frame lengths and before the payload.
fn frames(packet: &[u8], delimited: bool) -> Option<(Frames<'_>, &[u8])> {
    let mut padding = 0;
    let (&toc, mut b) = packet.split_first()?;
    if packet.len() > 8 * 65536 {
        return None;
    }
    let size = frame_size(toc);
    let (count, vbr) = match toc & 3 {
        0 => (1, false),
        1 => (2, false),
        2 => (2, true),
        _ => {
            let (&control, tail) = b.split_first()?;
            b = tail;
            if control & 64 != 0 {
                loop {
                    let (&p, tail) = b.split_first()?;
                    padding += p.min(254) as usize;
                    b = tail;
                    if p != 255 {
                        break;
                    }
                }
            }
            ((control & 63) as usize, control & 128 != 0)
        }
    };
    if count == 0 || count * size > 5760 {
        return None;
    }
    let mut lengths = vec![];
    if vbr {
        for _ in 1..count {
            lengths.push(length(&mut b)?);
        }
    }
    let last = if delimited {
        length(&mut b)?
    } else {
        let payload = b.len().checked_sub(padding)?;
        if vbr {
            payload.checked_sub(lengths.iter().sum())?
        } else {
            if !payload.is_multiple_of(count) {
                return None;
            }
            payload / count
        }
    };
    lengths.resize(count, last);
    let mut out = vec![];
    for n in lengths {
        if n > 1275 {
            return None;
        }
        let (frame, tail) = b.split_at_checked(n)?;
        b = tail;
        out.push(frame)
    }
    let rest = b.get(padding..)?;
    if packet.len() - rest.len() > 65536 {
        return None;
    }
    Some(((toc & !3, out, count * size), rest))
}

fn streams(mut data: &[u8], count: usize) -> Option<Vec<Frames<'_>>> {
    let mut packets = Vec::with_capacity(count);
    let mut duration = None;
    for i in 0..count {
        let (packet, rest) = frames(data, i + 1 < count)?;
        if duration.replace(packet.2).is_some_and(|n| n != packet.2) {
            return None;
        }
        packets.push(packet);
        data = rest;
    }
    data.is_empty().then_some(packets)
}

// RFC 7845 section 5.1.1.2, in Vorbis speaker order. Fold duplicate
// and silent output mappings into a stereo matrix per coded stream.
type Mix = [[f64; 2]; 10];
fn mapping(b: &[u8]) -> Option<Vec<Mix>> {
    let channels = *b.get(9)? as usize;
    let (count, coupled, map): (_, _, &[u8]) = match (*b.get(18)?, channels) {
        (0, 1) => (1, 0, &[0]),
        (0, 2) => (1, 1, &[0, 1]),
        (1, 1..=8) => (
            *b.get(19)? as usize,
            *b.get(20)? as usize,
            b.get(21..21 + channels)?,
        ),
        _ => return None,
    };
    if count == 0 || coupled > count || count + coupled > 8 {
        return None;
    }
    let weights = crate::mix::weights(crate::mix::vorbis_order(channels));
    let mut mix = vec![Mix::default(); count];
    for (&code, w) in map.iter().zip(weights) {
        let w = w.map(f64::from);
        let k = code as usize;
        if k == 255 {
            continue;
        }
        for c in 0..10 {
            if k < coupled * 2 {
                mix[k / 2][c][k % 2] += w[c];
            } else {
                for a in &mut mix.get_mut(k - coupled)?[c] {
                    *a += w[c] * 0.5;
                }
            }
        }
    }
    Some(mix)
}

#[derive(Clone, Default)]
struct Decoder {
    celt: celt::Celt,
    hybrid: bool,
    primed: bool,
    silk: Silk,
    side: Silk,
    fec: [Silk; 2],
    weights: [f64; 2],
    last: [f64; 3],
    tail: Vec<[f64; 2]>,
    band: Option<usize>,
}
impl Decoder {
    fn packet(&mut self, (toc, parts, n): Frames<'_>) -> Option<Vec<[f64; 2]>> {
        if toc >= 128 {
            if self.band.take().is_some() && !self.primed {
                self.celt = Default::default();
            }
            self.primed = false;
            self.hybrid = false;
            let mut out = Vec::with_capacity(n);
            let each = n / parts.len();
            for part in parts {
                if part.is_empty() {
                    // Discontinuous transmission: nothing to hear.
                    out.resize(out.len() + each, [0.; 2]);
                    continue;
                }
                out.extend(self.celt.frame(toc, part)?);
            }
            return (out.len() == n).then_some(out);
        }
        let hybrid = toc >= 96;
        let bw = ((toc >> 5) as usize).min(2);
        if self.band != Some(bw) {
            *self = Self {
                celt: std::mem::take(&mut self.celt),
                band: Some(bw),
                tail: vec![[0.; 2]; 28],
                ..Default::default()
            }
        }
        let factor = [6, 4, 3][bw];
        // Windowed sinc interpolation with a causal delay in 48 kHz samples.
        let delay = [30., 36., 36.][bw];
        let mut coeff = [[0.; 27]; 6];
        for (p, row) in coeff[..factor].iter_mut().enumerate() {
            let mut sum = 0.;
            for (k, h) in row.iter_mut().enumerate() {
                let t = k as f64 + (p as f64 - delay) / factor as f64;
                let x = t * std::f64::consts::PI;
                if t.abs() < delay / factor as f64 {
                    *h = if x == 0. { 1. } else { x.sin() / x }
                        * (0.5 + 0.5 * (x * factor as f64 / delay).cos());
                    sum += *h
                }
            }
            for h in row {
                *h /= sum;
            }
        }
        let mut out = Vec::with_capacity(n);
        let each = n / parts.len();
        for part in parts {
            if part.is_empty() {
                out.resize(out.len() + each, [0.; 2]);
                self.tail.fill([0.; 2]);
                continue;
            }
            let mut r = Range::new(part);
            let raw = self.decode(toc, &mut r)?;
            // RFC 6716 section 4.5.1. A redundant 5 ms CELT frame occupies
            // the packet tail, outside the shared SILK and CELT bit budget.
            let extra = if r.tell() + if hybrid { 37 } else { 17 } <= part.len() as i32 * 8
                && (!hybrid || r.flag(12))
            {
                let at_start = r.flag(1);
                let len = if hybrid {
                    2 + r.uint(256) as usize
                } else {
                    part.len().checked_sub((r.tell() as usize).div_ceil(8))?
                };
                let split = part.len().checked_sub(len)?;
                if split * 8 < (r.tell() as usize) {
                    return None;
                }
                r.data = &part[..split];
                let mode = if hybrid {
                    if toc & 16 == 0 { 2 } else { 3 }
                } else {
                    usize::from(bw != 0)
                };
                Some((
                    at_start,
                    136 | (mode as u8) << 5 | (toc & 4),
                    &part[split..],
                ))
            } else {
                None
            };
            let mut transition = None;
            if let Some((true, mode, bytes)) = extra {
                transition = Some((true, self.celt.frame(mode, bytes)?));
            }
            let upper = if hybrid {
                if !self.hybrid {
                    self.celt = Default::default();
                }
                Some(self.celt.decode(toc, r)?)
            } else {
                None
            };
            self.hybrid = hybrid;
            self.primed = false;
            if let Some((false, mode, bytes)) = extra {
                self.celt = Default::default();
                transition = Some((false, self.celt.frame(mode, bytes)?));
                self.primed = true;
            }
            let first = out.len();
            let samples = (raw.len() * factor) as usize;
            let mut x = std::mem::take(&mut self.tail);
            x.extend(raw.into_iter().map(|v| v.map(|a| a.clamp(-1., 1.))));
            for i in 28..x.len() {
                for row in &coeff[..factor] {
                    let j = out.len() - first;
                    out.push(std::array::from_fn(|c| {
                        let v = row
                            .iter()
                            .enumerate()
                            .map(|(k, h)| x[i - k][c] * h)
                            .sum::<f64>();
                        let mut y = v + upper.as_ref().map_or(0., |x| x[j][c]);
                        if let Some((front, frame)) = &transition {
                            if *front && j < 120 {
                                y = frame[j][c]
                            } else if *front && j < 240 {
                                let w = celt::window(j - 120).powi(2);
                                y = y * w + frame[j][c] * (1. - w)
                            } else if !*front && j + 120 >= samples {
                                let k = j + 120 - samples;
                                let w = celt::window(k).powi(2);
                                y = y * (1. - w) + frame[120 + k][c] * w
                            }
                        }
                        y
                    }));
                }
            }
            self.tail = x[x.len() - 28..].to_vec();
        }
        (out.len() == n).then_some(out)
    }
}

/// Samples of a packet at 48 kHz, from its first two bytes.
pub(super) fn duration(packet: &[u8]) -> Option<usize> {
    let &toc = packet.first()?;
    let count = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => (packet.get(1)? & 63) as usize,
    };
    let n = count * frame_size(toc);
    (1..=5760).contains(&n).then_some(n)
}
/// Identification header for a channel code of a transport stream.
pub(super) fn head(code: usize) -> Option<Vec<u8>> {
    // Streams, pairs and order of up to eight channels, as in Ogg files.
    const ORDER: [&[u8]; 9] = [
        &[0, 1],
        &[0],
        &[0, 1],
        &[0, 2, 1],
        &[0, 1, 2, 3],
        &[0, 4, 1, 2, 3],
        &[0, 4, 1, 2, 3, 5],
        &[0, 4, 1, 2, 3, 5, 6],
        &[0, 6, 1, 2, 3, 4, 5, 7],
    ];
    let order = ORDER.get(code)?;
    let mut b = b"OpusHead\x01".to_vec();
    b.push(order.len() as u8);
    b.extend([0; 8]);
    if code < 3 && code > 0 {
        b.push(0);
        return Some(b);
    }
    let streams = [2, 1, 1, 2, 2, 3, 4, 4, 5][code];
    b.extend([1, streams, order.len() as u8 - streams]);
    b.extend_from_slice(order);
    Some(b)
}
/// Packet decoder for one stream with any channel mapping.
pub(super) struct Stream {
    mix: Vec<Mix>,
    gain: f64,
    /// Samples to drop at the start of the stream.
    pub(super) skip: usize,
    decoders: Vec<Decoder>,
}
impl Stream {
    /// `head` is the identification header of an Ogg stream, which MKV and
    /// other containers store as well.
    pub(super) fn new(head: &[u8]) -> Option<Self> {
        if !head.starts_with(b"OpusHead") || *head.get(8)? > 15 {
            return None;
        }
        let mix = mapping(head)?;
        Some(Self {
            decoders: vec![Decoder::default(); mix.len()],
            mix,
            gain: 10f64.powf(i16::from_le_bytes([head[16], head[17]]) as f64 / 5120.),
            skip: u16::from_le_bytes([head[10], head[11]]) as usize,
        })
    }
    pub(super) fn reset(&mut self) {
        self.decoders.fill(Decoder::default())
    }
    pub(super) fn packet(&mut self, data: &[u8], out: &mut Pcm) -> Option<()> {
        let packets = streams(data, self.mix.len())?;
        let mut output = vec![[0f64; 10]; packets.first()?.2];
        for ((decoder, matrix), packet) in self.decoders.iter_mut().zip(&self.mix).zip(packets) {
            for (pair, [l, r]) in output.iter_mut().zip(decoder.packet(packet)?) {
                for c in 0..10 {
                    pair[c] += matrix[c][0] * l + matrix[c][1] * r;
                }
            }
        }
        let wide = |m: &Mix| m[2..].iter().any(|w| *w != [0.; 2]);
        out.add(
            self.mix.iter().any(wide),
            output
                .into_iter()
                .map(|v| v.map(|x| (x * self.gain).clamp(-1., 1.) as f32)),
        );
        Some(())
    }
}
/// One logical stream. Files may chain several with different layouts.
struct Link {
    stream: Stream,
    pad: usize,
    packets: Vec<(usize, u64, usize)>,
    splits: std::collections::BTreeMap<usize, Vec<(u64, usize)>>,
    cursor: usize,
    /// Granule position at the start, and the first packet after a gap.
    zero: Option<u64>,
    resumed: Option<usize>,
}
impl Link {
    fn new(b: &[u8]) -> Option<Self> {
        Some(Self {
            stream: Stream::new(b)?,
            pad: 0,
            packets: vec![],
            splits: Default::default(),
            cursor: 0,
            zero: None,
            resumed: None,
        })
    }
    /// Fill a gap with silence once a position after it is known.
    fn place(&mut self, granule: u64) {
        let have = self.packets.last().map_or(0, |p| p.0) as u64;
        let Some(zero) = self.zero else {
            self.zero = Some(granule.saturating_sub(have));
            return;
        };
        let missing = granule.saturating_sub(zero).saturating_sub(have) as usize;
        let Some(at) = self.resumed.take().filter(|_| missing > 0) else {
            return;
        };
        let start = self.packets[..at].last().map_or(0, |p| p.0);
        let Some(steps) = crate::vorbis::silence(missing, start) else {
            return;
        };
        for p in &mut self.packets[at..] {
            p.0 += missing
        }
        let later = self.splits.split_off(&at);
        self.splits
            .extend(later.into_iter().map(|(k, v)| (k + steps.len(), v)));
        self.packets
            .splice(at..at, steps.into_iter().map(|end| (end, 0, 0)));
    }
    fn add(&mut self, packet: &[u8], ranges: &[(u64, usize)], padding: u64) -> Option<()> {
        if self.pad != 0 || self.packets.len() >= 4000000 {
            return None;
        }
        let duration = duration(packet)?;
        let end = self.packets.last().map_or(0, |p| p.0) + duration;
        let &(pos, n) = ranges.first()?;
        if ranges.len() > 1 {
            self.splits.insert(self.packets.len(), ranges[1..].to_vec());
        }
        self.packets.push((end, pos, n));
        self.pad = (padding.checked_mul(48000)?.checked_add(500000000)? / 1000000000) as usize;
        (self.pad <= duration).then_some(())
    }
    fn samples(&self) -> Option<usize> {
        self.packets
            .last()?
            .0
            .checked_sub(self.stream.skip + self.pad)
            .filter(|&v| v > 0)
    }
    /// Apply the final granule position of a complete stream.
    fn finish(&mut self, granule: Option<u64>) {
        let (last, before) = match self.packets[..] {
            [.., a, b] => (b.0, a.0),
            [a] => (a.0, 0),
            _ => return,
        };
        // Ignore a position from a stream which was cut or joined.
        if let Some(n) = granule.and_then(|n| usize::try_from(n).ok())
            && (before..=last).contains(&n)
        {
            self.pad = last - n
        }
    }
    fn load<R: Read + Seek>(
        &mut self,
        r: &mut R,
        m: &mut Media,
        start: usize,
        end: usize,
    ) -> Option<()> {
        if start >= end || end > self.samples()? {
            return None;
        }
        let from = start + self.stream.skip;
        let until = end + self.stream.skip;
        let first = self.packets.partition_point(|v| v.0 <= from);
        if first != self.cursor {
            // Allow at least 240 ms for prediction to settle on random seeks.
            self.cursor = self
                .packets
                .partition_point(|v| v.0 <= from.saturating_sub(11520));
            self.stream.reset();
        }
        m.origin = start;
        m.samples.clear();
        loop {
            crate::index::active()?;
            let &(stop, pos, n) = self.packets.get(self.cursor)?;
            let before = self.cursor.checked_sub(1).map_or(0, |i| self.packets[i].0);
            let mut data = vec![];
            for &(p, len) in std::iter::once(&(pos, n))
                .chain(self.splits.get(&self.cursor).into_iter().flatten())
            {
                r.seek(SeekFrom::Start(p)).ok()?;
                let i = data.len();
                data.resize(i + len, 0);
                r.read_exact(&mut data[i..]).ok()?;
            }
            let mut decoded = Pcm::default();
            if n == 0 {
                // Silence in place of missing packets.
                self.stream.reset();
                decoded.resize(stop - before)
            } else if self.stream.packet(&data, &mut decoded).is_none() {
                if !m.recovery {
                    return None;
                }
                decoded.resize(duration(&data)?);
                m.recovered += 1;
            }
            self.cursor += 1;
            if stop > from {
                let base = stop - decoded.len();
                m.samples.append(&mut decoded.part(
                    from.saturating_sub(base)..stop.min(self.samples()? + self.stream.skip) - base,
                )?);
            }
            if stop >= until {
                break;
            }
        }
        Some(())
    }
}
pub(super) struct Track {
    links: Vec<Link>,
}
impl Track {
    pub(super) fn samples(&self) -> Option<usize> {
        let n = self.links.iter().filter_map(Link::samples).sum();
        (n > 0).then_some(n)
    }
    pub(super) fn ogg<R: Read + Seek>(r: &mut R) -> Option<Self> {
        let mut links: Vec<Link> = vec![];
        crate::vorbis::scan_ogg(r, |event| {
            match event {
                Ogg::Packet(0, b, _) => links.push(Link::new(b)?),
                Ogg::Packet(1, b, _) => {
                    b.strip_prefix(b"OpusTags")?;
                }
                Ogg::Packet(_, b, ranges) => {
                    // Skip a damaged packet, keeping its neighbours.
                    let _ = links.last_mut()?.add(b, ranges, 0);
                }
                Ogg::Gap => {
                    let l = links.last_mut()?;
                    l.resumed = Some(l.packets.len())
                }
                Ogg::Position(n) => links.last_mut()?.place(n),
                Ogg::End(n) => links.last_mut()?.finish(n),
            }
            Some(())
        });
        links.retain(|l| l.samples().is_some());
        let t = Self { links };
        t.samples()?;
        Some(t)
    }
    pub(super) fn load<R: Read + Seek>(
        &mut self,
        r: &mut R,
        m: &mut Media,
        start: usize,
        end: usize,
    ) -> Option<()> {
        if start >= end {
            return None;
        }
        let mut out = Pcm::with_capacity(end - start);
        let mut base = 0;
        for link in &mut self.links {
            let n = link.samples()?;
            let (a, b) = (start.max(base), end.min(base + n));
            if a < b {
                link.load(r, m, a - base, b - base)?;
                out.append(&mut m.samples);
            }
            base += n;
        }
        m.samples = out;
        m.origin = start;
        // Whole packets may reach beyond the end.
        (m.samples.len() >= end - start).then_some(())
    }
}

#[test]
fn packet_framing() {
    for (data, expected) in [
        (&[8, 1, 2][..], vec![2]),
        (&[9, 1, 2][..], vec![1, 1]),
        (&[10, 1, 1, 2, 3][..], vec![1, 2]),
        (&[11, 0xc2, 1, 1, 1, 2, 3, 0][..], vec![1, 2]),
    ] {
        let ((_, v, n), _) = frames(data, false).unwrap();
        assert_eq!(n, 960 * expected.len());
        assert_eq!(v.iter().map(|p| p.len()).collect::<Vec<_>>(), expected);
    }
    for invalid in [
        &[][..],
        &[11, 0],
        &[11, 7],
        &[9, 1],
        &[10, 252],
        &[11, 65, 255],
    ] {
        assert!(frames(invalid, false).is_none());
    }
    // Discontinuous transmission leaves frames empty.
    assert_eq!(frames(&[8], false).unwrap().0, (8, vec![&[][..]], 960));
    assert_eq!(duration(&[11, 3]), Some(2880));
    assert_eq!(duration(&[11, 0]), None);
}
#[test]
fn stream_packets() {
    let head = b"OpusHead\x01\x01\x38\x01\x80\xbb\0\0\0\0\0";
    let mut s = Stream::new(head).unwrap();
    assert_eq!(s.skip, 312);
    let mut out = Pcm::default();
    s.packet(&[8], &mut out).unwrap();
    assert_eq!(out, vec![[0.; 2]; 960]);
    assert!(s.packet(&[], &mut out).is_none());
}

#[test]
fn probability_tables() {
    for table in [
        GAIN, DELTA, LSF, SECOND, EXT, INTERP, HIGH, LOW, CHANGE, CONTOUR, PERIOD, FILTER, RATE,
        PULSE, SPLIT, SIGN,
    ] {
        for row in table {
            assert_eq!(row.iter().sum::<i32>(), 256)
        }
    }
    for (i, row) in BOOK.iter().enumerate() {
        assert!(row.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(row.len(), SELECT[i].len());
        assert_eq!(row.len(), WEIGHT[i].len() + 1);
    }
}

#[test]
fn multistream_framing() {
    // Explicit last frame lengths, with padding only in the first stream.
    for first in [
        &[8, 2, 9, 9][..],
        &[1, 1, 9, 9],
        &[2, 1, 2, 9, 9, 9],
        &[3, 194, 1, 1, 2, 9, 9, 9, 0],
    ] {
        let bytes = [first, &[8, 7]].concat();
        let packets = streams(&bytes, 2).unwrap();
        assert!(packets[0].1.iter().flat_map(|s| s.iter()).all(|&b| b == 9));
        assert_eq!(packets[1].1[0], &[7]);
    }
    let mut long = vec![8, 252, 1];
    long.extend([1; 256]);
    long.extend([8, 7]);
    assert_eq!(streams(&long, 2).unwrap()[0].1[0].len(), 256);
    assert!(streams(&[8, 1, 9, 0, 7], 2).is_none());
    assert!(streams(&[8, 4, 9, 8, 7], 2).is_none());
}

#[test]
fn channel_mapping() {
    let mut b = [0; 23];
    b[9] = 2;
    b[18..].copy_from_slice(&[1, 1, 1, 1, 0]);
    assert_eq!(mapping(&b).unwrap()[0][..2], [[0., 1.], [1., 0.]]);
    b[21..].copy_from_slice(&[255, 1]);
    assert_eq!(mapping(&b).unwrap()[0][..2], [[0., 0.], [0., 1.]]);
    b[21] = 1;
    assert_eq!(mapping(&b).unwrap()[0][..2], [[0., 1.], [0., 1.]]);
    b[21] = 2;
    assert!(mapping(&b).is_none());
    b[20] = 2;
    assert!(mapping(&b).is_none());
    assert!(mapping(&b[..22]).is_none());
}

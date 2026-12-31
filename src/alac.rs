// Apple Lossless. Packets are independent: every one carries its predictors
// and starts the adaptive Rice coder afresh.
use crate::{
    demux::number,
    flac::Bits,
    mix::{self, BC, BL, BR, FC, FL, FLC, FR, FRC, LFE, Speaker},
};
pub(crate) struct Info {
    length: usize,
    depth: usize,
    history: u32,
    start: u32,
    limit: u32,
    pub channels: usize,
    pub rate: usize,
    weights: Vec<mix::Gains>,
}
/// Channels in the order of the elements of a packet.
fn order(channels: usize) -> &'static [Speaker] {
    match channels {
        1 => &[FC],
        2 => &[FL, FR],
        3 => &[FC, FL, FR],
        4 => &[FC, FL, FR, BC],
        5 => &[FC, FL, FR, BL, BR],
        6 => &[FC, FL, FR, BL, BR, LFE],
        7 => &[FC, FL, FR, BL, BR, BC, LFE],
        8 => &[FC, FLC, FRC, FL, FR, BL, BR, LFE],
        _ => &[],
    }
}
/// The decoder record within what containers store with a track, which may
/// have its box or an older wrapping around it.
pub(crate) fn cookie(b: &[u8]) -> Option<&[u8]> {
    let mut b = b;
    while let Some(tag @ (b"frma" | b"alac")) = b.get(4..8) {
        b = b.get(if tag == b"frma" { 12 } else { 12.min(b.len()) }..)?
    }
    let b = if b.len() >= 28 && b[..4] == [0; 4] {
        &b[4..]
    } else {
        b
    };
    b.get(..24)
}
fn skip_fill(b: &mut Bits) -> Option<()> {
    let mut n = b.read(4)?;
    if n == 15 {
        n = (n + b.read(8)?).checked_sub(1)?
    }
    b.skip(8 * n)
}

fn skip_application(b: &mut Bits) -> Option<()> {
    // Data of an application.
    b.read(4)?;
    let align = b.read(1)? == 1;
    let mut n = b.read(8)?;
    if n == 255 {
        n += b.read(8)?
    }
    if align {
        b.skip(b.pos.next_multiple_of(8) - b.pos)?
    }
    b.skip(8 * n)?;
    Some(())
}

struct Filter {
    mode: usize,
    down: usize,
    factor: u32,
    count: usize,
    taps: [i32; 32],
}
impl Filter {
    fn read(b: &mut Bits) -> Option<Self> {
        let mode = b.read(4)?;
        let down = b.read(4)?;
        let factor = b.read(3)? as u32;
        let count = b.read(5)?;
        let mut taps = [0i32; 32];
        for t in &mut taps[..count] {
            *t = b.signed(16)? as i32
        }
        Some(Self {
            mode,
            down,
            factor,
            count,
            taps,
        })
    }
    fn restore(&mut self, v: &mut [i32], width: usize) {
        if self.mode != 0 {
            sum(v, width)
        }
        predict(v, &mut self.taps[..self.count], self.down, width);
    }
}

impl Info {
    pub fn new(private: &[u8]) -> Option<Self> {
        let b = cookie(private)?;
        let channels = b[9] as usize;
        let info = Self {
            length: number(&b[..4]) as usize,
            depth: b[5] as usize,
            history: b[6] as u32,
            start: b[7] as u32,
            limit: b[8] as u32,
            channels,
            rate: number(&b[20..24]) as usize,
            weights: mix::weights(order(channels)),
        };
        let sane = (1..=1 << 16).contains(&info.length)
            && matches!(info.depth, 16 | 20 | 24 | 32)
            && (1..=8).contains(&channels)
            && (1..32).contains(&info.limit)
            && info.rate > 0;
        sane.then_some(info)
    }
    pub fn depth(&self) -> usize {
        self.depth
    }
    /// Sample frames of all packets but the last.
    pub fn length(&self) -> usize {
        self.length
    }
    /// Bytes of the packet that begins here, which only its end mark tells.
    pub fn extent(&self, data: &[u8]) -> Option<usize> {
        let (mut b, planes) = self.planes(data)?;
        (planes.len() == self.channels && b.read(3)? == 7).then_some(b.pos.div_ceil(8))
    }
    fn planes<'a>(&self, data: &'a [u8]) -> Option<(Bits<'a>, Vec<Vec<i32>>)> {
        let mut b = Bits::new(data);
        let mut planes: Vec<Vec<i32>> = vec![];
        loop {
            let wide = match b.read(3)? {
                0 | 3 => 1,
                1 => 2,
                4 => {
                    skip_application(&mut b)?;
                    continue;
                }
                6 => {
                    skip_fill(&mut b)?;
                    continue;
                }
                7 => break,
                _ => return None,
            };
            if planes.len() + wide > self.channels {
                return None;
            }
            planes.extend(self.element(&mut b, wide)?);
            // The end mark is missing in some files.
            if planes.len() == self.channels {
                break;
            }
        }
        Some((b, planes))
    }
    pub fn packet(&self, data: &[u8], out: &mut crate::surround::Pcm) -> Option<()> {
        let planes = self.planes(data)?.1;
        let n = planes.first()?.len();
        if planes.len() != self.channels || planes.iter().any(|p| p.len() != n) {
            return None;
        }
        let scale = 1. / (1u64 << (self.depth - 1)) as f32;
        out.add(
            mix::wide(&self.weights),
            (0..n).map(|i| {
                let mut sum = mix::Gains::default();
                for (p, w) in planes.iter().zip(&self.weights) {
                    let v = p[i] as f32 * scale;
                    for (sum, w) in sum.iter_mut().zip(w) {
                        *sum += v * w
                    }
                }
                sum
            }),
        );
        Some(())
    }
    fn verbatim(&self, b: &mut Bits, wide: usize, n: usize) -> Option<Vec<Vec<i32>>> {
        let mut planes = vec![Vec::with_capacity(n); wide];
        for _ in 0..n {
            for p in &mut planes {
                p.push(b.signed(self.depth)? as i32)
            }
        }
        Some(planes)
    }
    /// One channel, or two that may be stored as sum and difference.
    fn element(&self, b: &mut Bits, wide: usize) -> Option<Vec<Vec<i32>>> {
        b.read(4)?;
        if b.read(12)? != 0 {
            return None;
        }
        let partial = b.read(1)? == 1;
        let low = 8 * b.read(2)?;
        let plain = b.read(1)? == 1;
        let n = if partial { b.read(32)? } else { self.length };
        if n > self.length || low >= self.depth {
            return None;
        }
        if plain {
            return self.verbatim(b, wide, n);
        }
        self.compressed(b, wide, n, low)
    }
    fn compressed(&self, b: &mut Bits, wide: usize, n: usize, low: usize) -> Option<Vec<Vec<i32>>> {
        let shift = b.read(8)?;
        let part = b.signed(8)?;
        let width = self.depth - low + wide - 1;
        if shift > 31 || width > 32 {
            return None;
        }
        let filters = (0..wide)
            .map(|_| Filter::read(b))
            .collect::<Option<Vec<_>>>()?;
        // Low bits of loud 24-bit sound are not worth predicting.
        let mut rest = b.clone();
        b.skip(low * wide * n)?;
        let mut planes = vec![];
        for mut filter in filters {
            let mut v = self.residual(b, n, width, filter.factor)?;
            filter.restore(&mut v, width);
            planes.push(v)
        }
        decorrelate(&mut planes, part, shift);
        if low > 0 {
            for i in 0..n {
                for p in &mut planes {
                    p[i] = p[i] << low | rest.read(low)? as i32
                }
            }
        }
        Some(planes)
    }
    fn zero_run(&self, b: &mut Bits, mean: u32, remaining: usize) -> Option<usize> {
        // A run of zeros.
        let k = mean.leading_zeros() - 24 + ((mean + 16) >> 6);
        let unit = ((1 << k) - 1) & ((1 << self.limit) - 1);
        let run = code(b, k, unit, 16)? as usize;
        if run > remaining {
            return None;
        }
        Some(run)
    }
    fn residual(&self, b: &mut Bits, count: usize, width: usize, factor: u32) -> Option<Vec<i32>> {
        let gain = self.history * factor / 4;
        let mut mean = self.start;
        let mut out = Vec::with_capacity(count);
        let mut offset = 0;
        while out.len() < count {
            let k = ((mean >> 9) + 3).ilog2().min(self.limit);
            let n = code(b, k, (1 << k) - 1, width)?;
            let v = n.wrapping_add(offset);
            out.push((v >> 1) as i32 ^ -((v & 1) as i32));
            mean = if n > 0xffff {
                0xffff
            } else {
                gain.wrapping_mul(v)
                    .wrapping_add(mean)
                    .wrapping_sub(gain.wrapping_mul(mean) >> 9)
            };
            offset = 0;
            if mean < 128 && out.len() < count {
                let run = self.zero_run(b, mean, count - out.len())?;
                out.resize(out.len() + run, 0);
                offset = (run < 65535) as u32;
                mean = 0
            }
        }
        Some(out)
    }
}
fn decorrelate(planes: &mut [Vec<i32>], part: i64, shift: usize) {
    if let [left, right] = planes
        && part != 0
    {
        for (l, r) in left.iter_mut().zip(right) {
            let (u, v) = (*l as i64, *r as i64);
            let a = u + v - ((part * v) >> shift);
            (*l, *r) = (a as i32, (a - v) as i32)
        }
    }
}
// A prefix of nine ones announces a plain number.
fn code(b: &mut Bits, k: u32, unit: u32, width: usize) -> Option<u32> {
    let word = b.peek();
    let ones = word.leading_ones();
    if ones >= 9 {
        b.skip(9)?;
        return Some(b.read(width)? as u32);
    }
    let v = (word << (ones + 1) >> (64 - k)) as u32;
    if k == 1 || v < 2 {
        b.skip((ones + k) as usize)?;
        return Some(ones * unit);
    }
    b.skip((ones + 1 + k) as usize)?;
    Some(ones * unit + v - 1)
}

fn wrap(v: i32, width: usize) -> i32 {
    v << (32 - width) >> (32 - width)
}
fn sum(v: &mut [i32], width: usize) {
    for i in 1..v.len() {
        v[i] = wrap(v[i].wrapping_add(v[i - 1]), width)
    }
}
/// Undo a prediction whose taps follow the sign of its errors.
fn predict(v: &mut [i32], taps: &mut [i32], down: usize, width: usize) {
    let n = taps.len();
    if n == 0 {
        return;
    }
    if n == 31 {
        return sum(v, width);
    }
    let head = v.len().min(n + 1);
    sum(&mut v[..head], width);
    // The first tap belongs to the latest sample.
    taps.reverse();
    let half = if down > 0 { 1 << (down - 1) } else { 0 };
    for i in head..v.len() {
        let (past, rest) = v.split_at_mut(i);
        let history = &past[i - n - 1..];
        let (&base, past) = history.split_first().unwrap();
        let guess = taps.iter().zip(past).fold(0i32, |s, (t, x)| {
            s.wrapping_add(t.wrapping_mul(x.wrapping_sub(base)))
        });
        let error = rest[0];
        rest[0] = wrap(
            error
                .wrapping_add(base)
                .wrapping_add(guess.wrapping_add(half) >> down),
            width,
        );
        adapt(taps, history, error, down);
    }
}
fn adapt(taps: &mut [i32], history: &[i32], mut error: i32, down: usize) {
    let (&base, past) = history.split_first().unwrap();
    let side = error.signum();
    if side == 0 {
        return;
    }
    for (k, (t, x)) in taps.iter_mut().zip(past).enumerate() {
        let d = base.wrapping_sub(*x);
        let sign = d.signum() * side;
        *t = (*t - sign) as i16 as i32;
        error = error.wrapping_sub((sign.wrapping_mul(d) >> down).wrapping_mul(k as i32 + 1));
        if error.signum() != side {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Media, codec_tests::fixture, demux::Input};
    fn track() -> (Vec<u8>, Vec<u8>) {
        let file = fixture(include_str!("../tests/fixtures/short.m4a.b64"));
        let mut input = Input::new(Box::new(std::io::Cursor::new(file))).unwrap();
        let layout = crate::demux::open(&mut input, "a.m4a", false)
            .unwrap()
            .unwrap();
        let t = &layout.tracks[0];
        (
            t.private.clone(),
            t.data(&mut input, &t.packets[0]).unwrap(),
        )
    }
    #[test]
    fn full_scale_residuals_use_the_same_history_arithmetic_in_debug_and_release() {
        let (private, _) = track();
        let mut info = Info::new(&private).unwrap();
        info.history = 255;
        let mut writer = crate::bits::Writer::default();
        for n in [65535, 1, 2] {
            writer.put(9, 511).put(16, n);
        }
        let mut b = Bits::new(&writer.data);
        assert_eq!(info.residual(&mut b, 3, 16, 7), Some(vec![-32768, -1, 1]));
        assert_eq!(b.pos, 75);
    }
    #[test]
    fn samples_are_exact() {
        let file = fixture(include_str!("../tests/fixtures/short.m4a.b64"));
        let m = Media::decode(&file).unwrap();
        assert_eq!((m.rate, m.samples.len()), (8000, 300));
        for (i, s) in m.samples.iter().enumerate() {
            let i = i as i32;
            let want = [(i % 50 - 25).pow(3), i * i / 3 % 3000 - 1500];
            assert_eq!(s.map(|v| (v * 32768.) as i32), want, "{i}");
        }
    }
    #[test]
    fn packets_tell_their_length() {
        let (private, data) = track();
        let info = Info::new(&private).unwrap();
        let mut more = data.clone();
        more.extend([0x55; 40]);
        assert_eq!(info.extent(&more), Some(data.len()));
    }
    #[test]
    fn damage_is_harmless() {
        let (private, data) = track();
        let info = Info::new(&private).unwrap();
        for i in 0..data.len() * 8 {
            let mut b = data.clone();
            b[i / 8] ^= 1 << (i % 8);
            info.packet(&b, &mut crate::surround::Pcm::default());
            info.packet(&b[..i / 8], &mut crate::surround::Pcm::default());
        }
        for i in 0..private.len() * 8 {
            let mut b = private.clone();
            b[i / 8] ^= 1 << (i % 8);
            if let Some(info) = Info::new(&b) {
                info.packet(&data, &mut crate::surround::Pcm::default());
            }
        }
    }
}

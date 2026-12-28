// Experimental WMA Voice independent ten-pole comfort-noise frames.
// The numerical estimates and their derivation live in tests/voice_calibration.py.
use crate::{LIMIT, Media, bits::Bits, le, short};
use std::{
    f64::consts::PI,
    io::{Cursor, Read, Seek, SeekFrom},
};
include!("wmavoice_tables.rs");

struct Group {
    start: usize,
    frames: [u32; 3],
    keep: usize,
}

fn parse(bits: &mut Bits, start: usize) -> Option<Group> {
    if bits.get(1)? != 1 {
        return None;
    }
    let keep = if bits.get(1)? == 1 {
        bits.get(12)?
    } else {
        480
    };
    if !(1..=480).contains(&keep) {
        return None;
    }
    let mut frames = [0; 3];
    for f in &mut frames {
        let index = bits.get(24)?;
        if bits.get(2)? != 0 {
            return None;
        }
        *f = ((index << 8) | bits.get(8)?) as u32;
    }
    Some(Group {
        start,
        frames,
        keep,
    })
}

#[derive(Clone)]
struct Synth {
    previous: [f64; 10],
    history: [f64; 10],
    seed: u64,
    noise: [f64; 64],
}

fn angles(index: usize, alternate: bool) -> [f64; 10] {
    let rows = [
        index >> 16,
        256 + (index >> 10 & 63),
        320 + (index >> 5 & 31),
        352 + (index & 31),
    ];
    let mut floor = PI * 0.0015;
    std::array::from_fn(|i| {
        let raw =
            rows.iter().map(|&r| BOOK[r][i]).sum::<f64>() + if alternate { SHIFT[i] } else { 0. };
        let v = raw.max(floor).min(PI * (0.9985 - (9 - i) as f64 / 80.));
        floor = v + PI / 80.;
        v
    })
}

fn predictor(previous: &[f64; 10], current: &[f64; 10]) -> [f64; 10] {
    // Pair conjugate roots of the symmetric and antisymmetric polynomials.
    let mut polys = [[0.; 12]; 2];
    for (side, p) in polys.iter_mut().enumerate() {
        p[0] = 1.;
        p[1] = if side == 0 { 1. } else { -1. };
        for j in (side..10).step_by(2) {
            let c = -2. * ((previous[j] + current[j]) * 0.5).cos();
            for k in (1..12).rev() {
                p[k] += c * p[k - 1] + if k >= 2 { p[k - 2] } else { 0. };
            }
        }
    }
    std::array::from_fn(|i| (polys[0][i + 1] + polys[1][i + 1]) * 0.5)
}

impl Synth {
    fn render(
        &mut self,
        g: &Group,
        alternate: bool,
        mut out: Option<&mut Vec<[f32; 2]>>,
    ) -> Option<()> {
        for (j, &frame) in g.frames.iter().enumerate() {
            let current = angles((frame >> 8) as usize, alternate);
            let a = predictor(&self.previous, &current);
            self.previous = current;
            let level = GAIN[(frame & 255) as usize];
            for n in 0..160 {
                // xorshift64* scaled to unit variance. Preserve state across trims.
                self.seed ^= self.seed >> 12;
                self.seed ^= self.seed << 25;
                self.seed ^= self.seed >> 27;
                let r = (self.seed.wrapping_mul(2685821657736338717) >> 32) as i32;
                // Match the short-lag autocorrelation of the excitation.
                let white = r as f64 * (3f64.sqrt() / 2147483648.);
                let colored = COLOR[1..]
                    .iter()
                    .zip(&self.noise)
                    .fold(white * COLOR[0], |sum, (a, b)| sum + a * b);
                self.noise.rotate_right(1);
                self.noise[0] = colored;
                let mut x = colored * level;
                for (&c, &y) in a.iter().zip(&self.history) {
                    x -= c * y
                }
                if !x.is_finite() || x.abs() > 1e6 {
                    return None;
                }
                self.history.rotate_right(1);
                self.history[0] = x;
                if j * 160 + n < g.keep
                    && let Some(dst) = out.as_mut()
                {
                    dst.push([x.clamp(-1., 1.) as f32; 2])
                }
            }
        }
        Some(())
    }
}

pub(crate) struct Track {
    groups: Vec<Group>,
    rate: u32,
    alternate: bool,
    count: usize,
    checkpoints: Vec<Synth>,
    tail: Option<(usize, Synth)>,
}
impl Track {
    pub(crate) fn new(
        fmt: &[u8],
        bytes: u64,
        r: &mut (impl Read + Seek),
        base: u64,
    ) -> Option<Self> {
        let rate = le(fmt, 4)? as u32;
        let stride = short(fmt, 12)?;
        let flags = le(fmt, 36)?;
        if short(fmt, 0)? != 10
            || short(fmt, 2)? != 1
            || short(fmt, 16)? != 46
            || fmt.len() < 64
            || !(8000..=22050).contains(&rate)
            || stride < 4
            || bytes % stride as u64 != 0
            || flags & !0x4000 != 0
        {
            return None;
        }
        let mut types = Bits::new(&fmt[40..]);
        for i in 0..17 {
            if types.get(3)? != i / 3 {
                return None;
            }
        }
        r.seek(SeekFrom::Start(base)).ok()?;
        let mut packet = vec![0; stride];
        let width = (stride * 8 - 1).ilog2() as usize + 1;
        let mut groups = Vec::new();
        let mut count = 0usize;
        let mut pending = [0u8; 15];
        let mut used = 0;
        for _ in 0..bytes / stride as u64 {
            crate::index::active()?;
            r.read_exact(&mut packet).ok()?;
            let mut b = Bits::new(&packet);
            b.get(4)?;
            if b.get(1)? != 0 {
                return None;
            }
            let mut starts = 0;
            loop {
                let n = b.get(6)?;
                starts += n;
                if n < 63 {
                    break;
                }
            }
            let carry = b.get(width)?;
            if (carry == 0) != (used == 0) || used + carry > 116 || starts > stride * 8 / 104 + 1 {
                return None;
            }
            if used > 0 {
                for _ in 0..carry {
                    pending[used / 8] |= (b.get(1)? as u8) << (7 - used % 8);
                    used += 1;
                }
                let mut joined = Bits {
                    data: &pending,
                    pos: 0,
                    end: used,
                };
                if used < 104 || (pending[0] & 64 != 0 && used < 116) {
                    if starts != 0 || b.pos != b.end {
                        return None;
                    }
                    continue;
                }
                let g = parse(&mut joined, count)?;
                if joined.pos != used {
                    return None;
                }
                count = count.checked_add(g.keep)?;
                groups.push(g);
                used = 0;
                pending.fill(0);
            }
            if groups.len() + starts > 4_000_000 {
                return None;
            }
            for i in 0..starts {
                let left = b.end - b.pos;
                if left < 104 || (left < 116 && b.clone().get(2)? & 1 != 0) {
                    if i + 1 != starts || left == 0 {
                        return None;
                    }
                    for k in 0..left {
                        pending[k / 8] |= (b.get(1)? as u8) << (7 - k % 8)
                    }
                    used = left;
                    break;
                }
                let g = parse(&mut b, count)?;
                count = count.checked_add(g.keep)?;
                groups.push(g);
            }
        }
        if used != 0 || count == 0 {
            return None;
        }
        let initial = Synth {
            previous: std::array::from_fn(|i| PI * (i + 1) as f64 / 11.),
            history: [0.; 10],
            seed: 0xe6f237c79a0155bd,
            noise: [0.; 64],
        };
        Some(Self {
            groups,
            rate,
            alternate: flags & 16384 != 0,
            count,
            checkpoints: vec![initial],
            tail: None,
        })
    }
    pub(crate) fn count(&self) -> usize {
        self.count
    }
    pub(crate) fn load(&mut self, m: &mut Media, n: usize) -> Option<()> {
        if n >= self.count {
            return None;
        }
        let first = self.groups.partition_point(|g| g.start <= n) - 1;
        self.range(m, first, (first + 16).min(self.groups.len()))
    }
    fn range(&mut self, m: &mut Media, first: usize, end: usize) -> Option<()> {
        let slot = (first / 64).min(self.checkpoints.len() - 1);
        let (start, mut state) = self
            .tail
            .as_ref()
            .filter(|(p, _)| (slot * 64..=first).contains(p))
            .cloned()
            .unwrap_or_else(|| (slot * 64, self.checkpoints[slot].clone()));
        m.samples.clear();
        m.origin = self.groups[first].start;
        m.rate = self.rate;
        for i in start..end {
            if i % 64 == 0 {
                crate::index::active()?
            }
            state.render(
                &self.groups[i],
                self.alternate,
                (i >= first).then_some(&mut m.samples),
            )?;
            if i + 1 == self.checkpoints.len() * 64 {
                self.checkpoints.push(state.clone())
            }
        }
        self.tail = Some((end, state));
        Some(())
    }
}
pub(crate) fn decode(m: &mut Media, fmt: &[u8], audio: &[u8]) -> Option<()> {
    let mut t = Track::new(fmt, audio.len() as u64, &mut Cursor::new(audio), 0)?;
    if t.count > LIMIT / 8 {
        return None;
    }
    t.range(m, 0, t.groups.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bytes(s: &str) -> Vec<u8> {
        s.as_bytes()
            .chunks_exact(8)
            .map(|b| b.iter().fold(0u8, |acc, &x| 2 * acc + (x - b'0')))
            .collect()
    }
    fn format(stride: u16) -> Vec<u8> {
        let mut f = vec![0; 64];
        f[0] = 10;
        f[2] = 1;
        f[4..8].copy_from_slice(&8000u32.to_le_bytes());
        f[12..14].copy_from_slice(&stride.to_le_bytes());
        f[14] = 16;
        f[16] = 46;
        let table = (0..17)
            .map(|i| format!("{:03b}", i / 3))
            .collect::<String>();
        f[40..47].copy_from_slice(&bytes(&format!("{table}00000")));
        f
    }
    fn packet(seq: u8, starts: u8, carry: u8, s: &str) -> Vec<u8> {
        bytes(&format!("{seq:04b}0{starts:06b}{carry:07b}{s:0<110}"))
    }
    #[test]
    fn split_trim_and_continuation() {
        let g = format!(
            "11{:012b}{}",
            345,
            format!("{:024b}00{:08b}", 234, 100).repeat(3)
        );
        let h = format!("10{}", "0".repeat(102));
        let a = packet(0, 1, 0, &g[..110]);
        let b = packet(1, 1, 6, &format!("{}{h}", &g[110..]));
        let mut m = Media::default();
        assert!(decode(&mut m, &format(16), &a).is_none());
        assert!(decode(&mut m, &format(16), &b).is_none());
        decode(&mut m, &format(16), &[a, b].concat()).unwrap();
        assert_eq!(m.samples.len(), 825);
        let mut other = Media::default();
        let joined = bytes(&format!("0000000001000000000{g}{h}0"));
        decode(&mut other, &format(30), &joined).unwrap();
        assert_eq!(m.samples, other.samples);
    }
    #[test]
    fn reject_other_modes() {
        let mut m = Media::default();
        let mut data = packet(0, 1, 0, "10");
        for bit in [4, 18, 44, 45, 78, 112] {
            data[bit / 8] ^= 128 >> (bit % 8);
            assert!(decode(&mut m, &format(16), &data).is_none());
            data[bit / 8] ^= 128 >> (bit % 8);
        }
        for (i, v) in [(36, 1), (37, 16), (40, 32)] {
            let mut f = format(16);
            f[i] = v;
            assert!(decode(&mut m, &f, &data).is_none());
        }
        decode(&mut m, &format(16), &data).unwrap();
    }
}

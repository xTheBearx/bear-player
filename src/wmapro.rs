// WMA Professional, multichannel transforms with vector and run/level coding.
// Measured using synthetic single-bin pulses, stepped scale envelopes and
// independent PCM comparisons. See DECODERS.md for the supported subset.
use crate::{Media, aac, binary::LIMIT, binary::le, binary::short, bits::Bits};
use std::io::{Cursor, Read, Seek, SeekFrom};

mod block;
mod coupling;
mod index;
mod playback;
#[cfg(test)]
mod tests;
use coupling::Coupling;
// Bound packet reassembly even when a saturated length is only a lower bound.
const MAX_GROUP_BITS: usize = 8 * 1024 * 1024;

pub(crate) fn frame_samples(rate: usize, flags: usize) -> Option<usize> {
    let flags = flags & !0x80; // Optional per-frame DRC byte.
    let base = base_samples(rate)?;
    if flags & !0x7e != 0 || flags & 0x38 > 0x20 {
        return None;
    }
    match flags & !0x38 {
        0x40 => Some(base),
        0x42 if base < 8192 => Some(base * 2),
        0x44 => Some(base / 2),
        0x46 => Some(base / 4),
        _ => None,
    }
}

fn base_samples(rate: usize) -> Option<usize> {
    Some(match rate {
        8000..=16000 => 512,
        16001..=22050 => 1024,
        22051..=48000 => 2048,
        48001..=96000 => 4096,
        96001..=192000 => 8192,
        _ => return None,
    })
}

// Round each frequency to the nearest group of four bins, merging
// coincident boundaries. The high-frequency thresholds were measured with
// stepped spectra at rates bracketing each four-bin rounding transition.
fn boundaries(rate: usize, n: usize) -> Vec<usize> {
    let mut edges = Vec::with_capacity(27);
    for hz in [
        100, 200, 300, 400, 510, 630, 770, 920, 1080, 1270, 1480, 1720, 2000, 2320, 2700, 3150,
        3700, 4400, 5300, 6400, 7700, 9500, 12000, 15500, 20675, 28575, 41375,
    ] {
        let edge = 4 * ((n * hz + rate) / (2 * rate));
        if edge >= n {
            break;
        }
        if edge > edges.last().copied().unwrap_or(0) {
            edges.push(edge);
        }
    }
    edges
}

// Both endpoints of the signed six-bit range introduce five-bit
// increments. A full increment signals that another group follows.
fn quantizer(b: &mut Bits<'_>) -> Option<i32> {
    let raw = b.get(6)? as i32;
    let mut value = if raw >= 32 { raw - 64 } else { raw };
    if matches!(value, -32 | 31) {
        loop {
            let delta = b.get(5)? as i32;
            value += value.signum() * delta;
            // Bound pathological gain and extension chains before synthesis.
            if value.abs() > 255 {
                return None;
            }
            if delta < 31 {
                break;
            }
        }
    }
    Some(value)
}

// Vector literals and escaped run/level magnitudes share the same
// byte-count prefix. The vector code adds a separate magnitude bias.
fn literal(b: &mut Bits) -> Option<usize> {
    let mut width = 8;
    while b.flag()? {
        width += 8;
        if width > 24 {
            return None;
        }
    }
    b.get(width)
}

fn coefficient(b: &mut Bits, symbol: usize, n: usize) -> Option<(usize, usize)> {
    if symbol != 65536 {
        return Some((symbol >> 8, symbol & 255));
    }
    let magnitude = literal(b)?;
    let run = if !b.flag()? {
        0
    } else if !b.flag()? {
        1 + b.get(2)?
    } else if !b.flag()? {
        4 + b.get(n.ilog2() as usize)?
    } else {
        return None;
    };
    Some((run, magnitude))
}

// Decode a group before reading its sign bits. A four-bin escape
// splits into two pairs, and each pair can split into literal magnitudes.
fn group(b: &mut Bits) -> Option<[usize; 4]> {
    let mut v = [0; 4];
    let symbol = b.code(126)?;
    if symbol < 65536 {
        return Some(std::array::from_fn(|i| (symbol >> (12 - 4 * i)) & 15));
    }
    for pair in v.as_chunks_mut::<2>().0 {
        let symbol = b.code(127)?;
        if symbol < 256 {
            pair[0] = symbol >> 4;
            pair[1] = symbol & 15;
            continue;
        }
        for x in pair {
            *x = b.code(128)?;
            if *x == 100 {
                *x += literal(b)?;
            }
        }
    }
    Some(v)
}

// Speaker order follows ascending WAVE speaker bits. Fold to the player's
// stereo bus before synthesis. LFE does not feed the main speakers.
fn speakers(channels: usize, mask: usize) -> Option<Vec<[f64; 10]>> {
    let pairs = pairs(channels, mask)?;
    let bits: Vec<_> = (0..11).filter(|i| mask >> i & 1 != 0).collect();
    let spots = crate::mix::weights(&bits);
    let all = pairs.iter().enumerate().map(|(i, pair)| {
        // One or two channels have no places of their own.
        let spots = spots.get(i).copied().unwrap_or_default();
        std::array::from_fn(|k| if k < 2 { pair[k] } else { spots[k] as f64 })
    });
    Some(all.collect())
}
fn pairs(channels: usize, mask: usize) -> Option<Vec<[f64; 2]>> {
    use std::f64::consts::FRAC_1_SQRT_2 as side;
    if channels == 1 && matches!(mask, 0 | 4) {
        return Some(vec![[1.; 2]]);
    }
    let mask = if channels == 2 && mask == 0 { 3 } else { mask };
    if mask.count_ones() as usize != channels || mask & !0x73f != 0 || mask & 3 != 3 {
        return None;
    }
    (0..11)
        .filter(|&i| mask & (1 << i) != 0)
        .map(|i| {
            Some(match i {
                0 => [1., 0.],
                1 => [0., 1.],
                2 | 8 => [side, side],
                3 => [0., 0.],
                4 | 9 => [side, 0.],
                5 | 10 => [0., side],
                _ => return None,
            })
        })
        .collect()
}

// A packet boundary can split any header field. Keep only the leading
// payload bits needed for the window layout, counts and reset flag.
struct Prefix {
    bytes: [u8; 192],
    len: usize,
}
// At most 8 channels x 16 windows x (8 mask + 3 length bits),
// followed by the frame flags and two sample counts.
impl Default for Prefix {
    fn default() -> Self {
        Self {
            bytes: [0; 192],
            len: 0,
        }
    }
}
impl Prefix {
    fn append(&mut self, mut bits: Bits, count: usize) -> Option<()> {
        let take = count.min(self.bytes.len() * 8 - self.len);
        for i in self.len..self.len + take {
            self.bytes[i / 8] |= (bits.get(1)? as u8) << (7 - i % 8);
        }
        self.len += take;
        Some(())
    }
    fn bits(&self) -> Bits<'_> {
        Bits {
            data: &self.bytes,
            pos: 0,
            end: self.len,
        }
    }
}

struct ProFrame {
    planes: Vec<Vec<Vec<f64>>>,
    keep: std::ops::Range<usize>,
}

// The low-rate payload precedes the base coefficients. Its size is
// counted in bits, with a zero two-bit length introducing a biased escape.
fn extension(bits: &mut Bits) -> Option<()> {
    let mut length = bits.get(2)?;
    if length == 0 {
        let width = bits.get(4)?;
        length = bits.get(width)? + 1;
    }
    bits.skip(length)
}

pub(crate) struct Track {
    lossless: bool,
    low_rate: bool,
    unprefixed: bool,
    extended_final: bool,
    packets: u32,
    drc: bool,
    resets: Vec<usize>,
    trims: Vec<(usize, usize)>,
    prediction: std::sync::Mutex<crate::wmalossless::Cache>,
    rate: usize,
    channels: usize,
    mix: Vec<[f64; 10]>,
    n: usize,
    edges: Vec<Vec<usize>>,
    depth: i32,
    stride: usize,
    // Packet number and bit offset of each frame.
    starts: Vec<(u32, u32)>,
    window: Vec<Vec<f64>>,
}
#[derive(Clone, Copy)]
struct Envelope {
    shift: usize,
    step: i32,
    values: [i32; 28],
}

impl Envelope {
    fn update(&mut self, b: &mut Bits, bands: usize) -> Option<()> {
        let mut pos = 0;
        while pos < bands {
            let code = b.code(129)?;
            let (run, magnitude) = match code {
                0 => break,
                0xffff => {
                    let magnitude = b.get(8)?;
                    (b.get(5)?, magnitude)
                }
                _ => (code >> 8, code & 255),
            };
            pos += run;
            let delta = magnitude as i32 * self.step;
            *self.values[..bands].get_mut(pos)? += if b.flag()? { delta } else { -delta };
            pos += 1;
        }
        Some(())
    }
}

mod format;

impl Track {
    pub(crate) fn new(fmt: &[u8], len: u64, r: &mut (impl Read + Seek), base: u64) -> Option<Self> {
        let mut track = Self::configured(fmt, len)?;
        track.index(r, base, false)?;
        Some(track)
    }

    /// Index a zero-based stream whose tail may still be arriving.
    pub(crate) fn known(
        fmt: &[u8],
        len: u64,
        r: &mut (impl Read + Seek),
        open: bool,
    ) -> Option<Self> {
        let mut track = Self::configured(fmt, len)?;
        track.index(r, 0, open)?;
        Some(track)
    }

    pub(crate) fn count(&self) -> usize {
        self.origin(self.starts.len() - usize::from(!self.lossless))
    }
    fn origin(&self, index: usize) -> usize {
        let pos = self.trims.partition_point(|&(frame, _)| frame < index);
        index * self.n - self.trims[..pos].last().map_or(0, |&(_, removed)| removed)
    }
    fn frame_at(&self, sample: usize) -> Option<usize> {
        if sample >= self.count() {
            return None;
        }
        if self.trims.is_empty() {
            return Some(sample / self.n);
        }
        // Find the last frame beginning at or before the requested
        // sample, skipping any completely trimmed frames.
        let mut low = 0;
        let mut high = self.starts.len();
        while low + 1 < high {
            let mid = (low + high) / 2;
            if self.origin(mid) <= sample {
                low = mid;
            } else {
                high = mid;
            }
        }
        Some(low)
    }
}
mod frames;
impl Track {
    // Join each pair of adjacent half-windows once, including the join
    // between packets. The shorter transform determines the taper length.
    fn overlap(
        &self,
        out: &mut [[f64; 10]],
        center: usize,
        (prev, next): (&[f64], &[f64]),
        mix: [f64; 10],
    ) {
        let width = prev.len().min(next.len());
        let taper = &self.window[(self.n / width).ilog2() as usize];
        for (half, reverse) in [(prev, true), (next, false)] {
            let pad = (half.len() - width) / 2;
            let start = center - half.len() / 2;
            for (i, sample) in half.iter().enumerate() {
                let j = if reverse { half.len() - 1 - i } else { i };
                if j < pad {
                    continue;
                }
                let weight = taper.get(j - pad).copied().unwrap_or(1.);
                for side in 0..10 {
                    out[start + i][side] += 2. * sample * weight * mix[side]
                }
            }
        }
    }
    pub(crate) fn load(
        &self,
        r: &mut (impl Read + Seek),
        base: u64,
        m: &mut Media,
        sample: usize,
    ) -> Option<()> {
        let first = self.frame_at(sample)?;
        self.range(r, base, m, first..first + 16.min(65536 / self.n))
    }
}
pub(crate) fn decode(m: &mut Media, fmt: &[u8], audio: &[u8]) -> Option<()> {
    let t = Track::new(fmt, audio.len() as u64, &mut Cursor::new(audio), 0)?;
    if t.count() > LIMIT / 8 {
        return None;
    }
    t.range(&mut Cursor::new(audio), 0, m, 0..t.starts.len())
}

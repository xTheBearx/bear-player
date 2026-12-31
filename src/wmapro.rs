// WMA Professional, multichannel transforms with vector and run/level coding.
// Measured using synthetic single-bin pulses, stepped scale envelopes and
// independent PCM comparisons. See DECODERS.md for the supported subset.
use crate::{LIMIT, Media, aac, bits::Bits, le, short};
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
    let base = match rate {
        8000..=16000 => 512,
        16001..=22050 => 1024,
        22051..=48000 => 2048,
        48001..=96000 => 4096,
        96001..=192000 => 8192,
        _ => return None,
    };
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

// Collect the frames beginning in one packet, including the last
// frame's continuation. Leave the following group's bits for its own read.
fn packet_group<'a>(
    r: &mut (impl Read + Seek),
    base: u64,
    first: u32,
    packets: u32,
    stride: usize,
    data: &'a mut Vec<u8>,
) -> Option<(u32, Bits<'a>)> {
    let width = (stride * 8).ilog2() as usize + 1;
    r.seek(SeekFrom::Start(
        base.checked_add(first as u64 * stride as u64)?,
    ))
    .ok()?;
    data.resize(stride, 0);
    r.read_exact(data).ok()?;
    let mut header = Bits::new(data);
    header.skip(6)?;
    let carry = header.get(width)?;
    let pos = header.pos + carry;
    let mut end = header.end;
    if pos >= end || (first == 0 && carry != 0) {
        return None;
    }
    let mut next = first + 1;
    let mut extra = vec![0; stride];
    while next < packets {
        crate::index::active()?;
        r.read_exact(&mut extra).ok()?;
        let mut tail = Bits::new(&extra);
        tail.skip(6)?;
        let declared = tail.get(width)?;
        let payload = tail.end - tail.pos;
        let mut left = declared.min(payload);
        if declared > stride * 8 || end + left > MAX_GROUP_BITS {
            return None;
        }
        data.resize((end + left).div_ceil(8), 0);
        while left > 0 {
            let room = 8 - end % 8;
            let take = left.min(room);
            data[end / 8] |= (tail.get(take)? << (room - take)) as u8;
            end += take;
            left -= take;
        }
        if declared < payload {
            break;
        }
        next += 1;
    }
    Some((next, Bits { data, pos, end }))
}

impl Track {
    pub(crate) fn new(fmt: &[u8], len: u64, r: &mut (impl Read + Seek), base: u64) -> Option<Self> {
        Self::known(fmt, len, r, base, false)
    }
    /// The stream goes on after what is known of it if it is `open`.
    pub(crate) fn known(
        fmt: &[u8],
        len: u64,
        r: &mut (impl Read + Seek),
        base: u64,
        open: bool,
    ) -> Option<Self> {
        let drc = short(fmt, 32)? & 0x80 != 0;
        let stride = short(fmt, 12)?;
        let rate = le(fmt, 4)?;
        let unprefixed = short(fmt, 0)? == 0x163 && short(fmt, 32)? == 0x1a1;
        let n = frame_samples(rate, if unprefixed { 0x40 } else { short(fmt, 32)? })?;
        let max_shift = (short(fmt, 32)? >> 3) & 7;
        if n >> max_shift < 128 {
            return None;
        }
        let channels = short(fmt, 2)?;
        let depth = short(fmt, 18)? as i32;
        let lossless = short(fmt, 0)? == 0x163;
        if (!lossless && short(fmt, 0)? != 0x162)
            || (lossless && ((drc && !unprefixed) || !matches!(depth, 16 | 24)))
            || !(1..=8).contains(&channels)
            || !(8..=32).contains(&short(fmt, 14)?)
            || short(fmt, 16)? != 18
            || !(8..=32).contains(&depth)
            || fmt.len() < 36
            || stride < 4
            || !len.is_multiple_of(stride as u64)
        {
            return None;
        }
        let packets = u32::try_from(len / stride as u64).ok()?;
        let mix = speakers(channels, le(fmt, 20)?)?;

        let mut track = Self {
            lossless,
            low_rate: !lossless
                && short(fmt, 34)? == 0x20c6
                && (rate, channels, depth) == (32000, 2, 16),
            unprefixed,
            extended_final: false,
            packets,
            drc,
            rate,
            channels,
            mix,
            n,
            edges: (0..=max_shift).map(|k| boundaries(rate, n >> k)).collect(),
            depth,
            stride,
            starts: Vec::new(),
            resets: Vec::new(),
            trims: Vec::new(),
            prediction: Default::default(),
            window: (0..=max_shift)
                .map(|k| aac::window(n >> k, false))
                .collect(),
        };

        track.index(r, base, open)?;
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

    fn layout(
        b: &mut Bits,
        channels: usize,
        size: usize,
        max_shift: usize,
        mut visit: impl FnMut(usize, usize, usize),
    ) -> Option<()> {
        let shared = max_shift == 0 || b.flag()? || channels == 1;
        // The index only needs to advance to the trim flags, without
        // allocating a window plan for every frame in the file.
        let mut slots = [size; 8];
        let remaining = slots.get_mut(..channels)?;
        // Select a nonempty subset at the earliest unfinished time.
        // The final minimum-size window has no length field.
        while let Some(left) = remaining.iter().copied().max().filter(|&v| v > 0) {
            let mut ready = 0u8;
            for (ch, &v) in remaining.iter().enumerate() {
                if v == left {
                    ready |= 1 << ch;
                }
            }
            if !shared && ready.count_ones() > 1 && left > size >> max_shift {
                for ch in 0..channels {
                    if ready & (1 << ch) != 0 && !b.flag()? {
                        ready &= !(1 << ch);
                    }
                }
                if ready == 0 {
                    return None;
                }
            }
            let shift = if left == size >> max_shift {
                max_shift
            } else {
                match max_shift {
                    1 => b.get(1)?,
                    2 | 4 => {
                        if b.flag()? {
                            1 + b.get(max_shift / 2)?
                        } else {
                            0
                        }
                    }
                    3 => b.get(2)?,
                    _ => return None,
                }
            };
            let n = size >> shift;
            for (ch, v) in remaining.iter_mut().enumerate() {
                if ready & (1 << ch) != 0 {
                    *v = left.checked_sub(n)?;
                    visit(ch, size - left, shift);
                }
            }
        }
        Some(())
    }

    fn trim(b: &mut Bits, channels: usize, n: usize, drc: bool) -> Option<std::ops::Range<usize>> {
        if channels > 1 && b.flag()? {
            return None;
        }
        if drc {
            b.skip(8)?;
        }
        if !b.flag()? {
            return Some(0..n);
        }
        let width = n.ilog2() as usize + 1;
        let start = if b.flag()? { b.get(width)? } else { 0 };
        let tail = if b.flag()? { b.get(width)? } else { 0 };
        let end = n.checked_sub(tail)?;
        (start <= end).then_some(start..end)
    }

    fn frame(&self, mut b: Bits<'_>) -> Option<ProFrame> {
        let pos = b.pos;
        let width = (self.stride * 8).ilog2() as usize + 1;
        let length = b.get(width)?;
        let end = pos.checked_add(length)?;
        if end > b.end || end < b.pos + 6 {
            return None;
        }
        // A packet-sized length may be a lower bound. Only the assembled
        // bits are available to the coefficient reader in that case.
        let saturated = length == self.stride * 8;
        if !saturated {
            b.end = end;
        }
        let max_shift = self.window.len() - 1;
        let mut layout = vec![Vec::new(); self.channels];
        Self::layout(
            &mut b,
            self.channels,
            self.n,
            max_shift,
            |ch, start, shift| layout[ch].push((start, shift)),
        )?;
        let keep = Self::trim(&mut b, self.channels, self.n, self.drc)?;
        let mut blocks = vec![Vec::new(); self.channels];
        let mut history = vec![None; self.channels];

        // Subframes with identical start and length share a transform
        // header. Break ties in channel order, not mask transmission order.
        while let Some((_, &(start, shift))) = layout
            .iter()
            .enumerate()
            .filter_map(|(ch, plan)| Some((ch, plan.get(blocks[ch].len())?)))
            .min_by_key(|(_, (start, _))| *start)
        {
            let members = (0..self.channels)
                .filter(|&ch| layout[ch].get(blocks[ch].len()) == Some(&(start, shift)))
                .collect::<Vec<_>>();
            let planes = self.block(&mut b, shift, start == 0, &members, &mut history)?;
            for (ch, plane) in members.into_iter().zip(planes) {
                blocks[ch].push(plane);
            }
        }
        // Padding is not necessarily zero. The final bit links frames.
        b.skip(2)?;
        // Fill may occupy the remainder of the last packet, never a
        // whole extra packet. Ignore byte alignment beyond the last bit.
        if b.pos < end
            || (!saturated && b.pos != end)
            || (saturated && b.end - b.pos >= self.stride * 8 - 6 - width)
        {
            return None;
        }
        Some(ProFrame {
            planes: blocks,
            keep,
        })
    }

    // Join each pair of adjacent half-windows once, including the join
    // between packets. The shorter transform determines the taper length.
    fn overlap(
        &self,
        out: &mut [[f64; 10]],
        center: usize,
        prev: &[f64],
        next: &[f64],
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
        self.range(r, base, m, self.frame_at(sample)?, 16.min(65536 / self.n))
    }
}
pub(crate) fn decode(m: &mut Media, fmt: &[u8], audio: &[u8]) -> Option<()> {
    let t = Track::new(fmt, audio.len() as u64, &mut Cursor::new(audio), 0)?;
    if t.count() > LIMIT / 8 {
        return None;
    }
    t.range(&mut Cursor::new(audio), 0, m, 0, t.starts.len())
}

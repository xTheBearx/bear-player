// WMA Professional, long mono and stereo transforms with vector and run/level coding.
// Measured using synthetic single-bin pulses, stepped scale envelopes and
// independent PCM comparisons. See DECODERS.md for the supported subset.
use crate::{LIMIT, Media, aac, bits::Bits, le, short};
use std::io::{Cursor, Read, Seek, SeekFrom};

pub(crate) fn frame_samples(rate: usize) -> Option<usize> {
    Some(match rate {
        8000 | 11025 | 12000 | 16000 => 512,
        22050 => 1024,
        24000 | 32000 | 44100 | 48000 => 2048,
        64000 | 88200 | 96000 => 4096,
        176400 | 192000 => 8192,
        _ => return None,
    })
}

// Frequency steps shared by transforms with the same bin spacing.
// Only interior boundaries are needed. The last band ends at Nyquist.
fn boundaries(rate: usize, n: usize) -> Option<&'static [usize]> {
    let grid: &[usize] = match rate {
        8000 | 32000 | 64000 => &[
            12, 24, 40, 52, 64, 80, 100, 116, 140, 164, 188, 220, 256, 296, 344, 404, 472, 564,
            680, 820, 984, 1216, 1536, 1984, 2648, 3656,
        ],
        11025 | 22050 | 44100 | 88200 | 176400 => &[
            8, 20, 28, 36, 48, 60, 72, 84, 100, 116, 136, 160, 184, 216, 252, 292, 344, 408, 492,
            596, 716, 884, 1116, 1440, 1920, 2656, 3844,
        ],
        12000 | 48000 | 96000 | 192000 => &[
            8, 16, 24, 36, 44, 52, 64, 80, 92, 108, 128, 148, 172, 196, 232, 268, 316, 376, 452,
            548, 656, 812, 1024, 1324, 1764, 2440, 3532,
        ],
        16000 => &[
            8, 12, 20, 24, 32, 40, 48, 60, 68, 80, 96, 112, 128, 148, 172, 200, 236, 280, 340, 408,
            492,
        ],
        24000 => &[
            16, 36, 52, 68, 88, 108, 132, 156, 184, 216, 252, 292, 340, 396, 460, 536, 632, 752,
            904, 1092, 1316, 1620,
        ],
        _ => return None,
    };
    Some(&grid[..grid.partition_point(|&x| x < n)])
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
    for pair in v.chunks_exact_mut(2) {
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

pub(crate) struct Track {
    rate: usize,
    channels: usize,
    n: usize,
    edges: &'static [usize],
    depth: i32,
    stride: usize,
    // Packet number and bit offset of each length prefix.
    starts: Vec<(u32, u32)>,
    window: Vec<f64>,
}
impl Track {
    pub(crate) fn new(fmt: &[u8], len: u64, r: &mut (impl Read + Seek), base: u64) -> Option<Self> {
        let stride = short(fmt, 12)?;
        let rate = le(fmt, 4)?;
        let n = frame_samples(rate)?;
        let channels = short(fmt, 2)?;
        let depth = short(fmt, 18)? as i32;
        if short(fmt, 0)? != 0x162
            || !matches!(channels, 1 | 2)
            || !(8..=32).contains(&short(fmt, 14)?)
            || short(fmt, 16)? != 18
            || !(8..=32).contains(&depth)
            || !matches!((channels, le(fmt, 20)?), (_, 0) | (1, 4) | (2, 3))
            || short(fmt, 32)? != 0x40
            || fmt.len() < 36
            || stride < 4
            || !len.is_multiple_of(stride as u64)
        {
            return None;
        }
        let packets = u32::try_from(len / stride as u64).ok()?;
        let mut starts = Vec::new();
        let mut data = vec![0; stride];
        let width = (stride * 8).ilog2() as usize + 1;
        let mut pending = None;
        r.seek(SeekFrom::Start(base)).ok()?;
        for packet in 0..packets {
            crate::index::active()?;
            r.read_exact(&mut data).ok()?;
            let mut bits = Bits::new(&data);
            bits.skip(4)?;
            if bits.get(2)? != 0 {
                return None;
            }
            let carry = bits.get(width)?;
            if carry > bits.end - bits.pos {
                return None;
            }
            match pending.take() {
                None if carry != 0 => return None,
                Some((available, prefix)) => {
                    // The packet boundary may even bisect the length prefix.
                    let missing = width.saturating_sub(available);
                    if available + carry < width + 6
                        || carry == 0
                        || carry < missing
                        || (prefix << missing | bits.get(missing)?) != available + carry
                    {
                        return None;
                    }
                    bits.skip(carry - missing)?;
                    // A final packet can consist only of the continuation
                    // followed by zero padding, without another length prefix.
                    if packet + 1 == packets {
                        let mut padding = bits.clone();
                        let mut zero = true;
                        while padding.pos < padding.end {
                            if padding.flag()? {
                                zero = false;
                                break;
                            }
                        }
                        if zero {
                            continue;
                        }
                    }
                }
                _ => {}
            }
            while bits.pos < bits.end {
                let pos = bits.pos;
                let available = bits.end - pos;
                let length = bits.get(width.min(available))?;
                if starts.len() >= 4_000_000 {
                    return None;
                }
                starts.push((packet, pos as u32));
                if available < width || length > available {
                    pending = Some((available, length));
                    break;
                }
                if length < width + 6 {
                    return None;
                }
                bits.pos = pos + length - 1;
                if !bits.flag()? {
                    break;
                }
            }
        }
        if pending.is_some() || starts.len() < 2 || starts.len().checked_mul(n).is_none() {
            return None;
        }
        Some(Self {
            rate,
            channels,
            n,
            edges: boundaries(rate, n)?,
            depth,
            stride,
            starts,
            window: aac::window(n, false),
        })
    }
    pub(crate) fn count(&self) -> usize {
        (self.starts.len() - 1) * self.n
    }

    fn frame(&self, data: &[u8], pos: usize) -> Option<Vec<[f64; 2]>> {
        let mut b = Bits::new(data);
        b.pos = pos;
        let width = (self.stride * 8).ilog2() as usize + 1;
        let length = b.get(width)?;
        let end = pos.checked_add(length)?;
        if end > b.end || end < b.pos + 6 {
            return None;
        }
        b.end = end;
        let stereo = self.channels == 2;
        if b.get(if stereo { 5 } else { 3 })? != 0 {
            return None;
        }
        let bands = self.edges.len() + 1;
        let mut coupled = [false; 28];
        let mut independent = true;
        if stereo {
            match b.get(2)? {
                2 => (),
                1 => {
                    coupled.fill(true);
                    independent = false;
                }
                0 => {
                    independent = false;
                    for flag in &mut coupled[..bands] {
                        *flag = b.flag()?;
                    }
                }
                _ => return None,
            }
        }
        let coded = [b.flag()?, stereo && b.flag()?];
        let mut spectra = [vec![0.; self.n], vec![0.; if stereo { self.n } else { 0 }]];
        let mut gains = [[0.; 28]; 2];
        if coded[0] || coded[1] {
            let explicit = b.flag()?;
            let mut counts = [self.n / 4; 2];
            if explicit {
                for count in &mut counts[..self.channels] {
                    *count = b.get(self.n.ilog2() as usize - 1)?;
                    if *count > self.n / 4 {
                        return None;
                    }
                }
            }
            let quant = quantizer(&mut b)?;
            let mut adjust = [0i32; 2];
            if stereo {
                let width = b.get(3)?;
                for delta in &mut adjust {
                    if b.flag()? {
                        *delta = 1 + b.get(width)? as i32;
                    }
                }
            }
            // The valid bits in the extension control the scale.
            let base_db = 90 * self.depth / 16 + quant;
            let full_scale = (1u64 << (self.depth - 1)) as f64;
            // Both scale envelopes are transmitted even for a silent channel.
            for ch in 0..self.channels {
                let step = b.get(2)? as i32 + 1;
                let mut level = 0;
                let mut scales = [0i32; 28];
                for v in &mut scales[..bands] {
                    level += b.code(125)? as i32 - 60;
                    *v = level;
                }
                let peak = *scales[..bands].iter().max()?;
                for (gain, scale) in gains[ch].iter_mut().zip(&scales[..bands]) {
                    let db = base_db + adjust[ch] + (scale - peak) * step;
                    *gain = 10f64.powf(db as f64 / 20.) / full_scale;
                }
            }
            for ch in 0..self.channels {
                if !coded[ch] {
                    continue;
                }
                let groups = counts[ch];
                let spectrum = &mut spectra[ch];
                let book = 123 + b.get(1)?;
                let mut pos = 0;
                let mut zeros = 0;
                for _ in 0..groups {
                    let mut switch = false;
                    for mag in group(&mut b)? {
                        if mag == 0 {
                            zeros += 1;
                            switch |= zeros > self.n / 256;
                        } else {
                            zeros = 0;
                            let value = mag as f64;
                            spectrum[pos] = if b.flag()? { -value } else { value };
                        }
                        pos += 1;
                    }
                    // In adaptive mode finish the current group, then switch
                    // to the run/level tail after a zero run longer than N/256.
                    if !explicit && switch {
                        break;
                    }
                }
                while pos < self.n {
                    let symbol = b.code(book)?;
                    if symbol == 0 {
                        break;
                    }
                    let (run, magnitude) = coefficient(&mut b, symbol, self.n)?;
                    pos += run;
                    let bin = spectrum.get_mut(pos)?;
                    let mag = magnitude as f64;
                    *bin = if b.flag()? { -mag } else { mag };
                    pos += 1;
                }
            }
        }
        if b.flag()? || b.pos + 1 != end {
            return None;
        }
        let [mut left, mut right] = spectra;
        // Apply the channel transform to quantized coefficients before
        // scaling. Each output has its own gain even in a coupled band.
        let mut start = 0;
        for (band, end) in self.edges.iter().copied().chain([self.n]).enumerate() {
            if !independent {
                for i in start..end {
                    let (x, y) = (left[i], right[i]);
                    if coupled[band] {
                        left[i] = x - y;
                        right[i] = x + y;
                    } else {
                        left[i] = x * 1.4140625;
                        right[i] = y * 1.4140625;
                    }
                }
            }
            for x in &mut left[start..end] {
                *x *= gains[0][band];
            }
            if stereo {
                for x in &mut right[start..end] {
                    *x *= gains[1][band];
                }
            }
            start = end;
        }
        let left = aac::inverse(&left);
        let right = stereo.then(|| aac::inverse(&right));
        let other = right.as_ref().unwrap_or(&left);
        Some(
            left.iter()
                .zip(other)
                .enumerate()
                .map(|(i, (x, y))| {
                    let gain = 2. * self.window[i.min(2 * self.n - 1 - i)];
                    [x * gain, y * gain]
                })
                .collect(),
        )
    }

    pub(crate) fn load(
        &self,
        r: &mut (impl Read + Seek),
        base: u64,
        m: &mut Media,
        sample: usize,
    ) -> Option<()> {
        self.range(r, base, m, sample / self.n, 16.min(65536 / self.n))
    }
    fn range(
        &self,
        r: &mut (impl Read + Seek),
        base: u64,
        m: &mut Media,
        first: usize,
        count: usize,
    ) -> Option<()> {
        if first >= self.starts.len() - 1 {
            return None;
        }
        m.origin = first * self.n;
        m.rate = self.rate as u32;
        m.samples.clear();
        let width = (self.stride * 8).ilog2() as usize + 1;
        let mut data = vec![0; self.stride];
        let mut extra = vec![0; self.stride];
        let mut cached = None;
        let mut previous: Option<Vec<[f64; 2]>> = None;
        for &(packet, offset) in &self.starts[first..=(first + count).min(self.starts.len() - 1)] {
            crate::index::active()?;
            if cached != Some(packet) {
                r.seek(SeekFrom::Start(
                    base.checked_add(packet as u64 * self.stride as u64)?,
                ))
                .ok()?;
                data.truncate(self.stride);
                r.read_exact(&mut data).ok()?;
                cached = Some(packet);
            }
            let pos = offset as usize;
            let mut b = Bits::new(&data);
            b.pos = pos;
            if b.end - pos < width || pos + b.get(width)? > b.end {
                r.read_exact(&mut extra).ok()?;
                let mut tail = Bits::new(&extra);
                tail.skip(6)?;
                let mut left = tail.get(width)?;
                while left > 0 {
                    let take = left.min(8);
                    data.push((tail.get(take)? << (8 - take)) as u8);
                    left -= take;
                }
            }
            let block = self.frame(&data, pos)?;
            if let Some(last) = previous {
                m.samples.extend(
                    last[self.n..]
                        .iter()
                        .zip(&block)
                        .map(|(x, y)| [(x[0] + y[0]) as f32, (x[1] + y[1]) as f32]),
                );
            }
            previous = Some(block);
        }
        Some(())
    }
}
pub(crate) fn decode(m: &mut Media, fmt: &[u8], audio: &[u8]) -> Option<()> {
    let t = Track::new(fmt, audio.len() as u64, &mut Cursor::new(audio), 0)?;
    if t.count() > LIMIT / 8 {
        return None;
    }
    t.range(&mut Cursor::new(audio), 0, m, 0, t.starts.len() - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escaped_run_requires_every_bit() {
        // Width prefix 110, 24-bit value, long-run prefix and 11 bits.
        let word = format!("110{:024b}110{:011b}", 100001, 1000);
        let mut data = [0; 6];
        for (i, bit) in word.bytes().enumerate() {
            data[i / 8] |= (bit - b'0') << (7 - i % 8);
        }
        for end in 0..=word.len() {
            let mut b = Bits::new(&data);
            b.end = end;
            assert_eq!(
                coefficient(&mut b, 65536, 2048),
                (end == word.len()).then_some((1004, 100001))
            );
        }
        assert!(literal(&mut Bits::new(&[255; 8])).is_none());
    }
    #[test]
    fn vector_literals_require_complete_magnitudes() {
        // Split into pairs. First pair is (1,1), second pair is split
        // into single codes for 10 and an extended magnitude of 355.
        let word = "01110001100110110011111111";
        let mut data = [0; 4];
        for (i, bit) in word.bytes().enumerate() {
            data[i / 8] |= (bit - b'0') << (7 - i % 8);
        }
        let mut b = Bits::new(&data);
        for end in 0..word.len() {
            b.pos = 0;
            b.end = end;
            assert_eq!(group(&mut b), None);
        }
        b.pos = 0;
        b.end = word.len();
        assert_eq!(group(&mut b), Some([1, 1, 10, 355]));
        assert_eq!(b.pos, b.end);
    }
    #[test]
    fn extended_quantizer_limits() {
        for (prefix, sign) in [(31u16, 1), (32, -1)] {
            let bytes = ((prefix << 10) | (31 << 5) | 3).to_be_bytes();
            let mut b = Bits::new(&bytes);
            assert_eq!(quantizer(&mut b), Some(sign * (prefix as i32 + 34)));
            assert_eq!(b.pos, 16);
            let mut b = Bits::new(&bytes);
            b.end = 15;
            assert_eq!(quantizer(&mut b), None);
        }
        let mut flood = [255; 8];
        flood[0] = 0x7f;
        assert_eq!(quantizer(&mut Bits::new(&flood)), None);
    }

    fn header() -> Vec<u8> {
        let mut f = vec![0u8; 36];
        for (offset, value) in [
            (0, 0x162u16),
            (2, 1),
            (4, 44100),
            (12, 128),
            (14, 16),
            (16, 18),
            (18, 16),
            (20, 4),
            (32, 64),
        ] {
            f[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }
        f
    }
    fn track(fmt: &[u8], data: &[u8]) -> Option<Track> {
        Track::new(fmt, data.len() as u64, &mut Cursor::new(data), 0)
    }
    fn silence() -> Vec<u8> {
        let mut packet = [0; 128];
        packet[3] = 0x10;
        packet[2] = 1;
        packet.repeat(2)
    }
    #[test]
    fn reject_unsupported_layouts() {
        let fmt = header();
        let data = silence();
        for offset in [2, 12, 14, 16, 18, 20, 32] {
            let mut bad = fmt.clone();
            bad[offset] = 3;
            assert!(track(&bad, &data).is_none());
        }
        assert!(track(&fmt[..35], &data).is_none());
        assert!(track(&fmt, &data[..128]).is_none());
        assert!(track(&fmt, &data[..255]).is_none());
    }
    #[test]
    fn reject_orphaned_or_inconsistent_continuations() {
        let mut data = silence();
        data[2] = 0x40; // 1024 bits, only 1007 available
        data[3] = 0;
        assert!(track(&header(), &data).is_none());
        data[129] = 8;
        data[130] = 0x80; // 17 continuation bits
        let t = track(&header(), &data);
        assert!(t.is_none()); // still only one frame
        data.extend_from_slice(&silence()[..128]);
        // Refuse an empty length prefix between frames.
        assert!(track(&header(), &data).is_none());
        data[133] = 0x88; // 17-bit frame starting 34 bits into packet two
        assert!(track(&header(), &data).is_some());
        data[130] = 0;
        assert!(track(&header(), &data).is_none());
    }
    #[test]
    fn frame_bounds_and_unsupported_tools() {
        let data = silence();
        let check = |d: &[u8]| {
            let t = track(&header(), d)?;
            t.frame(&d[..128], 17)
        };
        assert!(check(&data).unwrap().iter().flatten().all(|x| *x == 0.));
        for bit in [4, 6, 17, 27, 28, 29, 30, 31, 32, 33] {
            let mut bad = data.clone();
            bad[bit / 8] ^= 128 >> (bit % 8);
            assert!(check(&bad).is_none(), "{bit}");
        }
    }
}

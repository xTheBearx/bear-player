// WMA Professional, multichannel transforms with vector and run/level coding.
// Measured using synthetic single-bin pulses, stepped scale envelopes and
// independent PCM comparisons. See DECODERS.md for the supported subset.
use crate::{LIMIT, Media, aac, bits::Bits, le, short};
use std::io::{Cursor, Read, Seek, SeekFrom};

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

struct Coupling {
    members: Vec<usize>,
    matrix: [[f64; 8]; 8],
    active: [bool; 28],
    stereo_sum: bool,
}
impl Coupling {
    fn read(b: &mut Bits, channels: usize, bands: usize, stereo: bool) -> Option<Vec<Self>> {
        let mut remaining = (0..channels).collect::<Vec<_>>();
        let mut groups = Vec::new();
        while remaining.len() > 1 {
            let mut members = Vec::new();
            if remaining.len() == 2 {
                members.append(&mut remaining);
            } else {
                let mut next = Vec::new();
                for ch in remaining {
                    if b.flag()? {
                        members.push(ch)
                    } else {
                        next.push(ch)
                    }
                }
                remaining = next;
            }
            let size = members.len();
            if size == 0 {
                return None;
            }
            if size == 1 {
                continue;
            }
            let mut matrix = [[0.; 8]; 8];
            // US7299190B2, Fig. 25. A pair can use the same signed
            // unitary matrix as a larger group. Only the sum/difference
            // mode uses the extra stereo gain on uncoupled bands.
            let mode = if size == 2 {
                let pair = b.get(2)?;
                if pair == 2 {
                    continue;
                }
                pair
            } else {
                if !b.flag()? {
                    continue;
                }
                2 + b.get(1)?
            };
            let stereo_sum = stereo && size == 2 && mode < 2;
            let all = if size == 2 && mode < 2 {
                let gain = if stereo { 1. } else { 181. / 256. };
                matrix[0][0] = gain;
                matrix[0][1] = -gain;
                matrix[1][0] = gain;
                matrix[1][1] = gain;
                mode == 1
            } else {
                if mode == 3 {
                    // Each coded angle rotates two rows of the signed identity.
                    let mut angles = Vec::new();
                    for _ in 0..size * (size - 1) / 2 {
                        angles.push(b.get(6)?)
                    }
                    for i in 0..size {
                        matrix[i][i] = if b.flag()? { 1. } else { -1. }
                    }
                    let mut angles = angles.into_iter();
                    for i in 1..size {
                        for j in 0..i {
                            let angle = (32. - angles.next()? as f64) * std::f64::consts::PI / 64.;
                            let (sin, cos) = angle.sin_cos();
                            for k in 0..size {
                                let (x, y) = (matrix[j][k], matrix[i][k]);
                                matrix[j][k] = cos * x - sin * y;
                                matrix[i][k] = sin * x + cos * y;
                            }
                        }
                    }
                } else if size == 3 {
                    // Three speakers use a common signal, a difference
                    // between the first two, and a third-channel residual.
                    for (row, values) in matrix.iter_mut().zip([
                        [148., 181., 105.],
                        [148., -181., 105.],
                        [148., 0., -209.],
                    ]) {
                        row[..3].copy_from_slice(&values.map(|v| v / 256.));
                    }
                } else {
                    // The fixed transforms use a cosine basis rounded to
                    // eight fraction bits. No fixed basis above six channels.
                    if size > 6 {
                        return None;
                    }
                    for i in 0..size {
                        for j in 0..size {
                            let beta = if j == 0 { 1. } else { 2. };
                            let angle =
                                std::f64::consts::PI * ((2 * i + 1) * j) as f64 / (2 * size) as f64;
                            matrix[i][j] =
                                (256. * (beta / size as f64).sqrt() * angle.cos()).round() / 256.;
                        }
                    }
                }
                b.flag()?
            };
            let mut active = [all; 28];
            if !all {
                for item in &mut active[..bands] {
                    *item = b.flag()?
                }
            }
            #[cfg(feature = "wma-trace")]
            if stereo && size == 2 && mode == 3 && active[..bands].contains(&true) {
                crate::wma_trace::record("pro-custom-stereo");
            }
            groups.push(Self {
                members,
                matrix,
                active,
                stereo_sum,
            });
        }
        Some(groups)
    }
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
        let mut starts = Vec::new();
        let mut data = vec![0; stride];
        let width = (stride * 8).ilog2() as usize + 1;
        let mut pending = None;
        let mut extended_final = false;
        r.seek(SeekFrom::Start(base)).ok()?;
        let mut resets = Vec::new();
        let mut trims = Vec::new();
        let mut removed = 0usize;
        let mut prefix_bits = Prefix::default();
        let read_header = |mut bits: Bits| -> Option<(bool, usize)> {
            if lossless {
                return crate::wmalossless::header(&mut bits, n, max_shift, channels);
            }
            if max_shift != 0 {
                Self::layout(&mut bits, channels, n, max_shift, |_, _, _| {})?;
            }
            Some((false, Self::trim(&mut bits, channels, n, drc)?.len()))
        };
        let mut record = |index, (reset, kept): (bool, usize)| -> Option<()> {
            if reset && kept != 0 {
                resets.push(index);
            }
            // Pro's first coded frame only primes the overlap. The
            // second coded frame owns output frame zero and its trims.
            if !lossless && index == 0 {
                return Some(());
            }
            let index = index - usize::from(!lossless);
            if kept < n {
                removed = removed.checked_add(n - kept)?;
                trims.push((index, removed));
            }
            Some(())
        };
        let mix = speakers(channels, le(fmt, 20)?)?;
        if unprefixed {
            let mut packet = 0;
            let mut state = Default::default();
            let mut pcm = vec![[0.; 10]; n];
            while packet < packets {
                let (next, mut bits) = packet_group(r, base, packet, packets, stride, &mut data)?;
                loop {
                    crate::index::active()?;
                    if starts.len() >= 4_000_000 || bits.pos >= stride * 8 {
                        return None;
                    }
                    let offset = bits.pos as u32;
                    pcm.fill([0.; 10]);
                    let info = crate::wmalossless::payload(
                        &mut state,
                        &mut bits,
                        max_shift,
                        &mix,
                        depth as usize,
                        &mut pcm,
                        true,
                    )?;
                    record(starts.len(), info)?;
                    starts.push((packet, offset));
                    if !bits.flag()? {
                        break;
                    }
                }
                packet = next;
            }
        } else {
            for packet in 0..packets {
                crate::index::active()?;
                r.read_exact(&mut data).ok()?;
                let mut bits = Bits::new(&data);
                // Packet sequence, sync and splice indicators. The sync flag
                // is set on ordinary packets from the Windows encoder.
                bits.skip(6)?;
                let declared = bits.get(width)?;
                if open && declared == stride * 8 && packet + 1 == packets {
                    // Only the next packet tells what this means.
                    break;
                }
                // The encoder uses the whole packet size as a sentinel
                // for the last continuation, including unused tail space.
                let final_fill = !lossless && declared == stride * 8 && packet + 1 == packets;
                let carry = if final_fill {
                    bits.end - bits.pos
                } else {
                    declared
                };
                if carry > bits.end - bits.pos {
                    return None;
                }
                match pending.take() {
                    None if carry != 0 => return None,
                    Some((_, _, true)) if carry == 0 => {
                        // The trailing zeros were padding, not a split prefix.
                        // No frame header or trim was recorded for this entry.
                        starts.pop()?;
                    }
                    Some((available, prefix, _)) => {
                        // The packet boundary may even bisect the length prefix.
                        let missing = width.saturating_sub(available);
                        let capacity = bits.end - bits.pos;
                        if carry == 0 || carry < missing {
                            return None;
                        }
                        let length = prefix << missing | bits.get(missing)?;
                        let total = available + carry;
                        if length < width + 6 || total + starts.last()?.1 as usize > MAX_GROUP_BITS
                        {
                            return None;
                        }
                        // A packet-sized prefix can be a lower bound. Once we
                        // exceed it, require full continuations all the way to
                        // a final fill marker. At an exact boundary a zero
                        // carry instead starts an independent packet.
                        let extend = !lossless
                            && length == stride * 8
                            && carry == capacity
                            && packet + 1 < packets
                            && (total > length
                                || (total == length && {
                                    let mut header = [0; 4];
                                    r.read_exact(&mut header).ok()?;
                                    r.seek(SeekFrom::Current(-4)).ok()?;
                                    let mut next = Bits::new(&header);
                                    next.skip(6)?;
                                    next.get(width)? != 0
                                }));
                        if total > length && !final_fill && !extend {
                            return None;
                        }
                        extended_final |= extend;
                        prefix_bits.append(bits.clone(), carry - missing)?;
                        if total >= length && !extend {
                            record(starts.len() - 1, read_header(prefix_bits.bits())?)?;
                        } else {
                            // An intermediate packet must be all continuation.
                            // Keep the original frame start as the only index entry.
                            if carry != capacity {
                                return None;
                            }
                            #[cfg(feature = "wma-trace")]
                            if !lossless {
                                crate::wma_trace::record("pro-long-span");
                            }
                            pending = Some((total, length, false));
                            continue;
                        }
                        bits.skip(carry - missing)?;
                    }
                    _ => {}
                }
                let mut after_carry = carry != 0;
                while bits.pos < bits.end {
                    let pos = bits.pos;
                    let available = bits.end - pos;
                    let length = bits.get(width.min(available))?;
                    // A completed continuation can be followed by zero fill
                    // in any packet. Fewer than width zero bits could also
                    // start the next prefix. Let the next carry decide.
                    let possible_padding = after_carry && length == 0;
                    after_carry = false;
                    if possible_padding && (available >= width || packet + 1 == packets) {
                        while bits.pos < bits.end {
                            if bits.get((bits.end - bits.pos).min(32))? != 0 {
                                return None;
                            }
                        }
                        break;
                    }
                    if starts.len() >= 4_000_000 {
                        return None;
                    }
                    if available < width || length > available {
                        prefix_bits = Default::default();
                        prefix_bits.append(bits.clone(), available.saturating_sub(width))?;
                    } else {
                        let mut head = bits.clone();
                        head.end = pos + length;
                        record(starts.len(), read_header(head)?)?;
                    }
                    starts.push((packet, pos as u32));
                    if available < width || length > available {
                        pending = Some((available, length, possible_padding));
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
        }
        if open && pending.take().is_some() {
            starts.pop()?;
        }
        if pending.is_some()
            || starts.len() <= usize::from(!lossless)
            || (starts.len() - usize::from(!lossless)).checked_mul(n)? <= removed
        {
            return None;
        }
        Some(Self {
            lossless,
            low_rate: !lossless
                && short(fmt, 34)? == 0x20c6
                && rate == 32000
                && channels == 2
                && depth == 16,
            unprefixed,
            extended_final,
            packets,
            drc,
            rate,
            channels,
            mix,
            n,
            edges: (0..=max_shift).map(|k| boundaries(rate, n >> k)).collect(),
            depth,
            stride,
            starts,
            resets,
            trims,
            prediction: Default::default(),
            window: (0..=max_shift)
                .map(|k| aac::window(n >> k, false))
                .collect(),
        })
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

    fn block(
        &self,
        b: &mut Bits,
        shift: usize,

        initial: bool,
        members: &[usize],
        history: &mut [Option<Envelope>],
    ) -> Option<Vec<Vec<f64>>> {
        let n = self.n >> shift;
        let edges = &self.edges[shift];
        let channels = members.len();
        if b.flag()? {
            if !self.low_rate {
                return None;
            }
            // Decode the independently coded base band only. The optional
            // high-frequency and channel reconstruction data remain unused.
            extension(b)?;
            #[cfg(feature = "wma-trace")]
            crate::wma_trace::record("pro-base-only");
        }
        if b.get(if self.channels > 1 { 2 } else { 1 })? != 0 {
            return None;
        }
        let bands = edges.len() + 1;
        let groups = Coupling::read(b, channels, bands, self.channels == 2)?;
        let mut coded = vec![false; channels];
        for flag in &mut coded {
            *flag = b.flag()?
        }
        let mut spectra = vec![vec![0.; n]; channels];
        let mut gains = vec![[0.; 28]; channels];
        if coded.contains(&true) {
            let explicit = b.flag()?;
            let mut counts = vec![n / 4; channels];
            if explicit {
                for count in &mut counts {
                    *count = b.get(n.ilog2() as usize - 1)?;
                    if *count > n / 4 {
                        return None;
                    }
                }
            }
            let quant = quantizer(b)?;
            let mut adjust = vec![0i32; channels];
            if channels > 1 {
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
            for ch in 0..channels {
                let update = initial || b.flag()?;
                let mut env = history[members[ch]].unwrap_or(Envelope {
                    shift,
                    step: 1,
                    values: [0; 28],
                });
                if env.shift != shift {
                    // Average the first and last included bins. Using the
                    // exclusive end shifts some short bands one bin too high.
                    let old = env;
                    let mut start = 0;
                    for (band, end) in edges.iter().copied().chain([n]).enumerate() {
                        let middle = (start + end - 1) * (self.n >> old.shift);
                        let source =
                            self.edges[old.shift].partition_point(|&edge| 2 * edge * n < middle);
                        env.values[band] = old.values[source];
                        start = end;
                    }
                    env.shift = shift;
                }
                if update {
                    if history[members[ch]].is_some() {
                        env.update(b, bands)?;
                    } else {
                        env.step = b.get(2)? as i32 + 1;
                        let mut level = 0;
                        for v in &mut env.values[..bands] {
                            level += b.code(125)? as i32 - 60;
                            *v = level * env.step;
                        }
                    }
                    history[members[ch]] = Some(env);
                }
                // Resampling may discard the peak band even on a reuse block.
                let scales = env.values;
                let peak = *scales[..bands].iter().max()?;
                for (gain, scale) in gains[ch].iter_mut().zip(&scales[..bands]) {
                    let db = base_db + adjust[ch] + scale - peak;
                    *gain = 10f64.powf(db as f64 / 20.) / full_scale;
                }
            }
            for ch in 0..channels {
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
                    for mag in group(b)? {
                        if mag == 0 {
                            zeros += 1;
                            switch |= zeros > n / 256;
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
                while pos < n {
                    let symbol = b.code(book)?;
                    if symbol == 0 {
                        break;
                    }
                    let (run, magnitude) = coefficient(b, symbol, n)?;
                    pos += run;
                    let bin = spectrum.get_mut(pos)?;
                    let mag = magnitude as f64;
                    *bin = if b.flag()? { -mag } else { mag };
                    pos += 1;
                }
            }
        }
        let mut start = 0;
        for (band, end) in edges.iter().copied().chain([n]).enumerate() {
            for group in &groups {
                if group.active[band] {
                    for bin in start..end {
                        let mut input = [0.; 8];
                        for (j, &ch) in group.members.iter().enumerate() {
                            input[j] = spectra[ch][bin];
                        }
                        for (j, &ch) in group.members.iter().enumerate() {
                            spectra[ch][bin] =
                                group.matrix[j].iter().zip(input).map(|(a, b)| a * b).sum();
                        }
                    }
                } else if group.stereo_sum {
                    for gain in &mut gains {
                        gain[band] *= 1.4140625;
                    }
                }
            }
            for ch in 0..channels {
                for bin in &mut spectra[ch][start..end] {
                    *bin *= gains[ch][band];
                }
            }
            start = end;
        }
        Some(spectra.iter().map(|v| aac::inverse(v)).collect())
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
    fn range(
        &self,
        r: &mut (impl Read + Seek),
        base: u64,
        m: &mut Media,
        first: usize,
        count: usize,
    ) -> Option<()> {
        if first >= self.starts.len() - usize::from(!self.lossless) {
            return None;
        }
        m.origin = self.origin(first);
        m.rate = self.rate as u32;
        m.samples.clear();
        let width = (self.stride * 8).ilog2() as usize + 1;
        let mut data = vec![0; self.stride];
        let mut extra = vec![0; self.stride];
        let mut cached = None;
        let mut group_end = 0;
        let mut previous = vec![vec![0.; self.n]; self.channels];
        let mut out = vec![[0.; 10]; 2 * self.n];
        let mut primed = false;
        let wide = self.mix.iter().any(|w| w[2..] != [0.; 8]);
        let limit = (first + count + usize::from(!self.lossless)).min(self.starts.len());
        let (start, mut state) = if self.lossless {
            let reset = self.resets[..self.resets.partition_point(|&i| i <= first)]
                .last()
                .copied()
                .unwrap_or(0);
            self.prediction.lock().ok()?.resume(reset, first)
        } else {
            (first, Default::default())
        };
        for index in start..limit {
            // A fully discarded frame contributes neither PCM nor
            // predictor state. Partial frames still update all taps.
            if self.lossless && self.origin(index) == self.origin(index + 1) {
                continue;
            }
            let (packet, offset) = self.starts[index];
            crate::index::active()?;
            let pos = offset as usize;
            let mut end = self.stride * 8;
            if self.unprefixed {
                if cached != Some(packet) {
                    group_end =
                        packet_group(r, base, packet, self.packets, self.stride, &mut data)?
                            .1
                            .end;
                    cached = Some(packet);
                }
            } else {
                if cached != Some(packet) {
                    r.seek(SeekFrom::Start(
                        base.checked_add(packet as u64 * self.stride as u64)?,
                    ))
                    .ok()?;
                    data.truncate(self.stride);
                    r.read_exact(&mut data).ok()?;
                    cached = Some(packet);
                }
                // Reassemble payload bits without inserting byte-alignment
                // gaps. A saturated tail can exceed the length prefix,
                // but must end in the last indexed packet.
                let extended = self.extended_final && index + 1 == self.starts.len();
                let mut current = packet;
                loop {
                    let mut b = Bits::new(&data);
                    b.pos = pos;
                    b.end = end;
                    let length = b.get(width);
                    if length.is_some_and(|n| n <= end - pos)
                        && (!extended || current + 1 == self.packets)
                    {
                        break;
                    }
                    current += 1;
                    if current >= self.packets {
                        return None;
                    }
                    crate::index::active()?;
                    r.read_exact(&mut extra).ok()?;
                    let mut tail = Bits::new(&extra);
                    tail.skip(6)?;
                    let declared = tail.get(width)?;
                    let final_fill = !self.lossless && declared == self.stride * 8;
                    let mut left = if final_fill {
                        tail.end - tail.pos
                    } else {
                        declared
                    };
                    if left == 0
                        || left > tail.end - tail.pos
                        || end + left > MAX_GROUP_BITS
                        || (!final_fill
                            && !extended
                            && end - pos + left > length.unwrap_or((1 << width) - 1))
                    {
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
                }
            }
            if self.lossless {
                let mut frame = Bits::new(&data);
                frame.pos = pos;
                let mut all = vec![[0.; 10]; self.n];
                let kept = if self.unprefixed {
                    frame.end = group_end;
                    crate::wmalossless::payload(
                        &mut state,
                        &mut frame,
                        self.window.len() - 1,
                        &self.mix,
                        self.depth as usize,
                        &mut all,
                        true,
                    )?
                    .1
                } else {
                    crate::wmalossless::decode_frame(
                        &mut state,
                        &mut frame,
                        width,
                        self.window.len() - 1,
                        &self.mix,
                        self.depth as usize,
                        &mut all,
                    )?
                };
                if kept != self.origin(index + 1) - self.origin(index) {
                    return None;
                }
                if index >= first {
                    all.truncate(kept);
                    m.samples.add(wide, all)
                }
                let next = index + 1;
                if next == limit || next.is_multiple_of(128) {
                    self.prediction
                        .lock()
                        .ok()?
                        .save(next, &state, next == limit);
                }
                continue;
            }
            let decoded = self.frame(Bits {
                data: &data,
                pos,
                end,
            })?;
            for (ch, blocks) in decoded.planes.into_iter().enumerate() {
                let mut center = self.n / 2;
                for block in blocks {
                    let (front, back) = block.split_at(block.len() / 2);
                    self.overlap(&mut out, center, &previous[ch], front, self.mix[ch]);
                    previous[ch].clear();
                    previous[ch].extend_from_slice(back);
                    center += front.len();
                }
            }
            if primed {
                if decoded.keep.len() != self.origin(index) - self.origin(index - 1) {
                    return None;
                }
                m.samples
                    .add(wide, out[decoded.keep].iter().map(|v| v.map(|x| x as f32)))
            }
            primed = true;
            out.copy_within(self.n.., 0);
            out[self.n..].fill([0.; 10]);
        }
        Some(())
    }
}
pub(crate) fn decode(m: &mut Media, fmt: &[u8], audio: &[u8]) -> Option<()> {
    let t = Track::new(fmt, audio.len() as u64, &mut Cursor::new(audio), 0)?;
    if t.count() > LIMIT / 8 {
        return None;
    }
    t.range(&mut Cursor::new(audio), 0, m, 0, t.starts.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rate_cutoffs_and_frame_options() {
        for (rate, base) in [
            (8000, 512),
            (16000, 512),
            (16001, 1024),
            (22050, 1024),
            (22051, 2048),
            (48000, 2048),
            (48001, 4096),
            (96000, 4096),
            (96001, 8192),
            (192000, 8192),
        ] {
            assert_eq!(frame_samples(rate, 64), Some(base));
            assert_eq!(frame_samples(rate, 66), (base <= 4096).then_some(2 * base));
            assert_eq!(frame_samples(rate, 68), Some(base / 2));
            assert_eq!(frame_samples(rate, 70), Some(base / 4));
        }
        for rate in [0, 7999, 192001, usize::MAX] {
            assert_eq!(frame_samples(rate, 64), None);
        }
    }

    #[test]
    fn split_variable_layout() {
        // Sixteen one-unit blocks, each explicit mask selects all eight channels.
        let word = format!("0{}11{:014b}1{:014b}1", "111111110000".repeat(15), 19, 8111);
        let mut data = [0; 28];
        for (i, x) in word.bytes().enumerate() {
            data[i / 8] |= (x - b'0') << (7 - i % 8);
        }
        for cut in 0..=word.len() {
            let mut prefix = Prefix::default();
            let mut bits = Bits::new(&data);
            prefix.append(bits.clone(), cut).unwrap();
            if cut < word.len() {
                assert!(crate::wmalossless::header(&mut prefix.bits(), 8192, 4, 8).is_none());
            }
            bits.skip(cut).unwrap();
            prefix.append(bits, word.len() - cut).unwrap();
            assert_eq!(
                crate::wmalossless::header(&mut prefix.bits(), 8192, 4, 8),
                Some((true, 81))
            );
        }
        // One unit then four units are requested in a four-unit frame.
        assert!(crate::wmalossless::header(&mut Bits::new(&[0b10011000]), 512, 2, 1).is_none());
    }

    #[test]
    fn split_trim_headers() {
        for trim in [0, 13, 511, 512, 513] {
            let word = (0b111u32 << 29) | (27 << 19) | (1 << 18) | (trim << 8) | (1 << 7);
            let bytes = word.to_be_bytes();
            for cut in 0..=25 {
                let mut prefix = Prefix::default();
                let mut bits = Bits::new(&bytes);
                prefix.append(bits.clone(), cut).unwrap();
                if cut < 25 {
                    assert!(crate::wmalossless::header(&mut prefix.bits(), 512, 0, 1).is_none());
                }
                bits.skip(cut).unwrap();
                prefix.append(bits, 25 - cut).unwrap();
                assert_eq!(
                    crate::wmalossless::header(&mut prefix.bits(), 512, 0, 1),
                    512usize.checked_sub(trim as usize).map(|n| (true, n))
                );
            }
        }
    }

    #[test]
    fn split_pro_trim_headers() {
        for tail in [0, 1, 500, 501, 502, 512] {
            let word = (0b11u32 << 30) | (11 << 20) | (1 << 19) | (tail << 9);
            let bytes = word.to_be_bytes();
            for cut in 0..=23 {
                let mut prefix = Prefix::default();
                let mut bits = Bits::new(&bytes);
                prefix.append(bits.clone(), cut).unwrap();
                if cut < 23 {
                    assert!(Track::trim(&mut prefix.bits(), 1, 512, false).is_none());
                }
                bits.skip(cut).unwrap();
                prefix.append(bits, 23 - cut).unwrap();
                assert_eq!(
                    Track::trim(&mut prefix.bits(), 1, 512, false),
                    (tail <= 501).then_some(11..512 - tail as usize)
                );
            }
        }
    }

    #[test]
    fn stereo_rotations_are_orthogonal_and_bounded() {
        for angle in 0..64u8 {
            for signs in 0..4u8 {
                let data = [0xc0 | angle, signs << 6 | 0x20];
                let mut b = Bits::new(&data);
                let group = Coupling::read(&mut b, 2, 26, true).unwrap().remove(0);
                assert_eq!(b.pos, 11);
                let [a, c, ..] = group.matrix[0];
                let [d, e, ..] = group.matrix[1];
                assert!((a * a + c * c - 1.).abs() < 1e-12);
                assert!((d * d + e * e - 1.).abs() < 1e-12);
                assert!((a * d + c * e).abs() < 1e-12);
                for end in 0..11 {
                    let mut b = Bits::new(&data);
                    b.end = end;
                    assert!(Coupling::read(&mut b, 2, 26, true).is_none());
                }
            }
        }
    }

    #[test]
    fn sparse_escape_must_fit_the_envelope() {
        // Nine-bit escape, magnitude 3, skip 25 bands, positive sign.
        let bytes = [0x86, 0x01, 0xe6];
        let decode = |end, bands| {
            let mut b = Bits::new(&bytes);
            b.end = end;
            let mut env = Envelope {
                shift: 1,
                step: 4,
                values: [0; 28],
            };
            env.update(&mut b, bands)?;
            Some((b.pos, env.values[25]))
        };
        for end in 0..23 {
            assert_eq!(decode(end, 26), None);
        }
        assert_eq!(decode(23, 25), None);
        assert_eq!(decode(23, 26), Some((23, 12)));
        assert_eq!(decode(23, 27), None); // missing terminator
    }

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
    fn intermediate_packets_must_be_full_and_complete() {
        let mut packets = Vec::new();
        // 11-bit length = 2020. Two full payloads (1007 each)
        // leave six bits before the next frame.
        for (i, carry) in [0, 1007, 6].into_iter().enumerate() {
            let mut bits = format!("{i:04b}00{carry:011b}");
            if i == 0 {
                bits.push_str(&format!("{:011b}", 2020));
            }
            if i == 2 {
                bits.push_str("00000000000010001000000");
            }
            bits.push_str(&"0".repeat(1024 - bits.len()));
            packets.extend(
                bits.as_bytes()
                    .chunks(8)
                    .map(|chunk| chunk.iter().fold(0u8, |v, b| (v << 1) | (b & 1))),
            );
        }
        let t = track(&header(), &packets).unwrap();
        assert_eq!(t.starts, [(0, 17), (2, 23)]);
        assert!(track(&header(), &packets[..256]).is_none());
        packets[130] ^= 0x80; // one-bit hole in the intermediate packet
        assert!(track(&header(), &packets).is_none());
    }
    #[test]
    fn saturated_tail_requires_both_markers_and_full_intermediate_packets() {
        let mut data = silence();
        data[130] = 0x40;
        data[131] = 0;
        let append = |data: &mut Vec<u8>, carry: u32| {
            let mut packet = [0u8; 128];
            packet[..4].copy_from_slice(&(carry << 15).to_be_bytes());
            data.extend_from_slice(&packet);
        };
        append(&mut data, 1007);
        assert!(track(&header(), &data).is_none());
        append(&mut data, 1024);
        let t = track(&header(), &data).unwrap();
        assert_eq!(t.starts, [(0, 17), (1, 17)]);
        assert!(t.extended_final);
        data.truncate(384);
        for _ in 0..8 {
            append(&mut data, 1007);
        }
        assert!(track(&header(), &data).is_none());
        append(&mut data, 1024);
        assert_eq!(track(&header(), &data).unwrap().starts, t.starts);
        for (offset, mask) in [(130, 1), (258, 0x80), (642, 0x80), (1409, 1)] {
            data[offset] ^= mask;
            assert!(track(&header(), &data).is_none());
            data[offset] ^= mask;
        }
    }
    #[test]
    fn saturated_tail_has_a_bounded_assembly_buffer() {
        let mut data = silence();
        data[130] = 0x40;
        data[131] = 0;
        let mut packet = [0u8; 128];
        packet[..4].copy_from_slice(&(1007u32 << 15).to_be_bytes());
        data.extend(packet.repeat(MAX_GROUP_BITS / 1007));
        packet[..4].copy_from_slice(&(1024u32 << 15).to_be_bytes());
        data.extend(packet);
        assert!(track(&header(), &data).is_none());
    }
    #[test]
    fn distinguish_zero_fill_from_a_split_length() {
        // Two 1007-bit payloads leave three zeros after a 2011-bit frame.
        // A positive carry completes a 17-bit frame starting in those
        // three bits. With no carry its prefix starts in packet three.
        for (carry, offset) in [(14, (1, 1021)), (0, (2, 17))] {
            let mut packets = Vec::new();
            for (i, count) in [0, 1004, carry].into_iter().enumerate() {
                let mut bits = format!("{i:04b}00{count:011b}");
                match i {
                    0 => bits.push_str(&format!("{:011b}", 2011)),
                    2 if carry == 0 => bits.push_str(&format!("{:011b}", 17)),
                    2 => bits.push_str(&format!("{:08b}", 17)),
                    _ => {}
                }
                bits.push_str(&"0".repeat(1024 - bits.len()));
                packets.extend(
                    bits.as_bytes()
                        .chunks_exact(8)
                        .map(|chunk| chunk.iter().fold(0u8, |v, b| (v << 1) | (b & 1))),
                );
            }
            let t = track(&header(), &packets).unwrap();
            assert_eq!(t.starts, [(0, 17), offset]);
        }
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
        // All-zero fill between the continuation and a fresh packet.
        assert_eq!(track(&header(), &data).unwrap().starts, [(0, 17), (2, 17)]);
        data[255] = 1;
        assert!(track(&header(), &data).is_none());
        data[255] = 0;
        data[133] = 0x88; // 17-bit frame starting 34 bits into packet two
        assert!(track(&header(), &data).is_some());
        data[130] = 0;
        assert!(track(&header(), &data).is_none());
    }
    #[test]
    fn low_rate_payload_bounds() {
        // Direct lengths 1..3, zero-width escape, then a nine-bit field
        // specifying 394 payload bits. Keep the following marker untouched.
        for (prefix, count) in [
            ("01", 1),
            ("10", 2),
            ("11", 3),
            ("000000", 1),
            ("001001110001001", 394),
        ] {
            let encoded = format!("{prefix}{}1", "0".repeat(count));
            let mut bytes = vec![0u8; encoded.len().div_ceil(8)];
            for (i, v) in encoded.bytes().enumerate() {
                bytes[i / 8] |= (v - b'0') << (7 - i % 8);
            }
            for end in 0..encoded.len() - 1 {
                let mut bits = Bits::new(&bytes);
                bits.end = end;
                assert!(extension(&mut bits).is_none());
            }
            let mut bits = Bits::new(&bytes);
            extension(&mut bits).unwrap();
            assert_eq!(bits.pos, encoded.len() - 1);
            assert_eq!(bits.flag(), Some(true));
        }
    }

    #[test]
    fn frame_bounds_and_unsupported_tools() {
        let data = silence();
        let check = |d: &[u8]| {
            let t = track(&header(), d)?;
            let mut bits = Bits::new(&d[..128]);
            bits.skip(17)?;
            t.frame(bits)
        };
        assert!(
            check(&data)
                .unwrap()
                .planes
                .iter()
                .flatten()
                .flatten()
                .all(|x| *x == 0.)
        );
        for bit in [4, 32] {
            let mut marked = data.clone();
            marked[bit / 8] ^= 128 >> (bit % 8);
            assert!(check(&marked).is_some(), "{bit}");
        }
        for bit in [6, 17, 27, 28, 29, 30, 31, 33] {
            let mut bad = data.clone();
            bad[bit / 8] ^= 128 >> (bit % 8);
            assert!(check(&bad).is_none(), "{bit}");
        }
    }
}

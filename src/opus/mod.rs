//! Decode Opus streams and assemble chained Ogg links for random access.
mod celt;
mod framing;
mod hybrid;
mod model;
mod silk;
mod tables;

use crate::{Media, surround::Pcm, vorbis::Ogg};
use framing::{frame_size, streams};
use silk::Silk;
use std::io::{Read, Seek, SeekFrom};
#[cfg(test)]
use tables::*;

// RFC 6716 section 4.1. The first symbol absorbs integer division errors.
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
            let first = byte(self.pos) << 7;
            let next = (first | (byte(self.pos + 1) >> 1)) & 255;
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
        add_channel(&mut mix, coupled, code as usize, w.map(f64::from))?;
    }
    Some(mix)
}

fn add_channel(
    mix: &mut [Mix],
    coupled: usize,
    channel_index: usize,
    gains: [f64; 10],
) -> Option<()> {
    let k = channel_index;
    if k == 255 {
        return Some(());
    }
    for (c, w) in gains.into_iter().enumerate() {
        if k < coupled * 2 {
            mix[k / 2][c][k % 2] += w;
        } else {
            for a in &mut mix.get_mut(k - coupled)?[c] {
                *a += w * 0.5;
            }
        }
    }
    Some(())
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
        let gain = i16::from_le_bytes([head[16], head[17]]);
        Some(Self {
            decoders: vec![Decoder::default(); mix.len()],
            mix,
            gain: 10f64.powf(gain as f64 / 5120.),
            skip: u16::from_le_bytes([head[10], head[11]]) as usize,
        })
    }
    pub(super) fn reset(&mut self) {
        self.decoders.fill(Decoder::default())
    }
    pub(super) fn packet(&mut self, data: &[u8], out: &mut Pcm) -> Option<()> {
        let packets = streams(data, self.mix.len())?;
        let mut output = vec![[0f64; 10]; packets.first()?.2];
        let decoders = self.decoders.iter_mut().zip(&self.mix);
        for ((decoder, matrix), packet) in decoders.zip(packets) {
            let samples = decoder.packet(packet)?;
            for (pair, [l, r]) in output.iter_mut().zip(samples) {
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
        let position = granule.saturating_sub(zero);
        let missing = position.saturating_sub(have) as usize;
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
    fn add(
        &mut self,
        packet: &[u8],
        ranges: &[(u64, usize)],
        padding_nanoseconds: u64,
    ) -> Option<()> {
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
        let numerator = padding_nanoseconds.checked_mul(48000)?;
        self.pad = (numerator.checked_add(500000000)? / 1000000000) as usize;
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
    fn seek_to(&mut self, from: usize) {
        let first = self.packets.partition_point(|v| v.0 <= from);
        if first != self.cursor {
            // Allow at least 240 ms for prediction to settle on random seeks.
            self.cursor = self
                .packets
                .partition_point(|v| v.0 <= from.saturating_sub(11520));
            self.stream.reset();
        }
    }

    fn packet_data<R: Read + Seek>(
        &self,
        r: &mut R,
        position: u64,
        length: usize,
    ) -> Option<Vec<u8>> {
        let mut data = vec![];
        let splits = self.splits.get(&self.cursor).into_iter().flatten();
        for &(p, len) in std::iter::once(&(position, length)).chain(splits) {
            r.seek(SeekFrom::Start(p)).ok()?;
            let i = data.len();
            data.resize(i + len, 0);
            r.read_exact(&mut data[i..]).ok()?;
        }
        Some(data)
    }

    fn decode_packet<R: Read + Seek>(
        &mut self,
        reader: &mut R,
        m: &mut Media,
    ) -> Option<(usize, Pcm)> {
        let &(stop, pos, n) = self.packets.get(self.cursor)?;
        let prior = self.cursor.checked_sub(1);
        let before = prior.map_or(0, |i| self.packets[i].0);
        let data = self.packet_data(reader, pos, n)?;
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
        Some((stop, decoded))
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
        self.seek_to(from);
        m.origin = start;
        m.samples.clear();
        loop {
            crate::index::active()?;
            let (stop, decoded) = self.decode_packet(r, m)?;
            if stop > from {
                let base = stop - decoded.len();
                let limit = stop.min(self.samples()? + self.stream.skip) - base;
                let range = from.saturating_sub(base)..limit;
                m.samples.append(&mut decoded.part(range)?);
            }
            if stop >= until {
                return Some(());
            }
        }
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
        GAIN, DELTA, LSF, SECOND, EXT, INTERP, // gain and spectrum
        HIGH, LOW, CHANGE, CONTOUR, PERIOD, FILTER, // pitch
        RATE, PULSE, SPLIT, SIGN, // excitation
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

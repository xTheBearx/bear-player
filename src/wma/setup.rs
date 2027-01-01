//! WMA Standard header options and packet index construction.
use super::{
    Bits, History, Read, Seek, SeekFrom, Track, aac, frame_samples, grid, le, short, short_bands,
};

fn options(fmt: &[u8], v1: bool) -> Option<usize> {
    // Some fixed-window LSP streams carry just WAVEFORMAT or
    // WAVEFORMATEX without codec data. A partial extension must
    // still fail instead of being mistaken for the default mode.
    let flags = if fmt.len() == 16 || (fmt.len() == 18 && short(fmt, 16)? == 0) {
        0
    } else {
        let extra = short(fmt, 16)?;
        let options = short(fmt.get(18..18 + extra)?, if v1 { 2 } else { 4 })?;
        // With extended WMA2 codec data, 0x0d signals fixed VLC
        // blocks. The compact six-byte form uses variable blocks.
        if !v1 && extra >= 8 && options == 0x0d {
            1
        } else if options & 4 == 0 {
            options & 3
        } else {
            // Higher bits do not change the format.
            options & 31
        }
    };

    Some(flags)
}

struct Format {
    rate: usize,
    bitrate: u64,
    channels: usize,
    v1: bool,
    n: usize,
    flags: usize,
    stride: usize,
    packets: usize,
}

impl Format {
    fn read(fmt: &[u8], bytes: u64) -> Option<Self> {
        let v1 = short(fmt, 0)? == 0x160;
        let channels = short(fmt, 2)?;
        let rate = le(fmt, 4)?;
        let stride = short(fmt, 12)?;
        let flags = options(fmt, v1)?;
        if !(1..=2).contains(&channels) || stride == 0 || !bytes.is_multiple_of(stride as u64) {
            return None;
        }
        let n = frame_samples(rate, v1)?;
        let bitrate = le(fmt, 8)? as u64 * 8;
        let packets = usize::try_from(bytes / stride as u64).ok()?;
        if bitrate < 8000 || packets < 2 || packets.checked_mul(n).is_none() {
            return None;
        }
        Some(Self {
            rate,
            bitrate,
            channels,
            v1,
            n,
            flags,
            stride,
            packets,
        })
    }

    fn budget(&self) -> u64 {
        // Stereo gets an allowance for mid/side coding.
        self.bitrate * if self.channels == 2 { 80 } else { 100 }
    }

    fn book(&self) -> usize {
        let hz = self.rate as u64;
        if self.rate < 32000 || self.budget() >= 116 * hz {
            89
        } else if self.budget() >= 72 * hz {
            110
        } else {
            108
        }
    }

    fn noise_rate(&self) -> usize {
        if self.v1 {
            return self.rate;
        }
        match self.rate {
            12000 => 11025,
            24000 | 32000 => 22050,
            48000 => 44100,
            rate => rate,
        }
    }

    fn other_noise(&self) -> usize {
        let base = self.rate as u64 * self.channels as u64;
        if self.bitrate * 5 < 3 * base {
            50
        } else if self.bitrate * 5 < 4 * base {
            60
        } else {
            75
        }
    }

    fn noise(&self) -> Option<usize> {
        let hz = self.rate as u64;
        let base = hz * self.channels as u64;
        let budget = self.budget();
        match self.noise_rate() {
            8000 if self.bitrate * 8 <= 5 * base => Some(50),
            8000 if self.bitrate * 4 <= 3 * base => Some(65),
            11025 => Some(70),
            16000 if self.bitrate * 2 <= base => Some(30),
            16000 => Some(50),
            22050 if budget < 116 * hz => Some(if budget >= 72 * hz { 70 } else { 60 }),
            12000 | 24000 | 32000 | 48000 => Some(self.other_noise()),
            44100 if budget < 61 * hz => Some(40),
            _ => None,
        }
    }

    fn index(&self, r: &mut (impl Read + Seek), base: u64) -> Option<PacketIndex> {
        if self.flags & 2 == 0 {
            return Some(PacketIndex {
                starts: Vec::new(),
                header_bits: 0,
                frames: self.packets,
            });
        }
        // Continuation width depends on the nominal frame bit count.
        let units = 8 * (self.rate * self.channels) as u64;
        let average = (self.bitrate * self.n as u64 + units / 2) / units;
        let width = average.ilog2() as usize + 5;
        PacketIndex::read(r, base, self, width)
    }
}

struct PacketIndex {
    starts: Vec<(usize, usize)>,
    header_bits: usize,
    frames: usize,
}

impl PacketIndex {
    fn offset(buf: &[u8], width: usize, stride: usize) -> Option<(usize, usize)> {
        let header_bits = 8 + width;
        let mut b = Bits::new(buf);
        b.skip(4)?;
        let count = b.get(4)?;
        let start = header_bits + b.get(width)?;
        // A first packet with one start may contain only the head of
        // the first frame. The continuation is read from packet two.
        if count == 0 || start > stride * 8 {
            return None;
        }
        Some((count, start))
    }

    fn read(r: &mut (impl Read + Seek), base: u64, format: &Format, width: usize) -> Option<Self> {
        let stride = format.stride;
        let packets = format.packets;
        let mut starts = Vec::new();
        let header_bits = 8 + width;
        if width > 32 || stride * 8 <= header_bits || packets > 4_000_000 {
            return None;
        }
        let mut buf = [0; 5];
        let mut frames = 0;
        for i in 0..packets {
            crate::index::active()?;
            r.seek(SeekFrom::Start(base.checked_add((i * stride) as u64)?))
                .ok()?;
            r.read_exact(&mut buf[..header_bits.div_ceil(8)]).ok()?;
            let (count, start) = Self::offset(&buf, width, stride)?;
            starts.push((frames, start));
            // The last frame starting in each packet is completed in
            // the next packet. The final unfinished tail is discarded.
            frames += count;
        }
        frames -= 1;

        Some(Self {
            starts,
            header_bits,
            frames,
        })
    }
}

fn band_edges(rate: usize, n: usize, shift: usize, v1: bool) -> Vec<usize> {
    let size = n >> shift;
    if shift > 0
        && !v1
        && let Some(edges) = short_bands(rate, size)
    {
        return edges.to_vec();
    }
    grid(rate, size, v1)
}

fn maximum_shift(flags: usize, bitrate: u64, channels: usize, n: usize) -> usize {
    if flags & 4 == 0 {
        0
    } else {
        ((flags >> 3)
            + if bitrate / channels as u64 >= 32000 {
                3
            } else {
                1
            })
        .min(n.ilog2() as usize - 7)
    }
}

impl Track {
    pub(crate) fn new(
        fmt: &[u8],
        bytes: u64,
        r: &mut (impl Read + Seek),
        base: u64,
    ) -> Option<Self> {
        let h = Format::read(fmt, bytes)?;
        let index = h.index(r, base)?;
        if index.frames < 2 || index.frames.checked_mul(h.n).is_none() {
            return None;
        }
        let shift = maximum_shift(h.flags, h.bitrate, h.channels, h.n);
        let mut track = Self::from_header(&h, index, shift);
        if h.v1 && (!track.lsp || track.noise.is_some()) && shift > 0 {
            r.seek(SeekFrom::Start(base)).ok()?;
            track.select_layout(r, 0, &History::default())?;
        }
        Some(track)
    }
    fn from_header(h: &Format, index: PacketIndex, shift: usize) -> Self {
        let bands = (0..=shift)
            .map(|i| band_edges(h.rate, h.n, i, h.v1))
            .collect();
        let windows = (0..=shift).map(|i| aac::window(h.n >> i, false)).collect();
        Self {
            compact_noise: false,
            probe_at: None,
            alternate: Vec::new(),
            book: h.book(),
            noise: h.noise(),
            lsp: h.flags & 1 == 0,
            n: h.n,
            channels: h.channels,
            rate: h.rate,
            stride: h.stride,
            frames: index.frames,
            starts: index.starts,
            header_bits: index.header_bits,
            v1: h.v1,
            bands,
            windows,
            size_bits: shift.checked_ilog2().map_or(0, |n| n as usize + 1),
            checkpoints: Default::default(),
        }
    }
}

#[test]
fn short_blocks_follow_per_channel_bitrate_and_frame_capacity() {
    assert_eq!(maximum_shift(0, 64_000, 2, 2048), 0);
    assert_eq!(maximum_shift(4, 63_999, 2, 2048), 1);
    assert_eq!(maximum_shift(4, 64_000, 2, 2048), 3);
    assert_eq!(maximum_shift(4, 64_000, 2, 512), 2);
}

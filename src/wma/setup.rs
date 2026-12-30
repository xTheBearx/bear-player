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

fn noise_threshold(
    rate: usize,
    bitrate: u64,
    channels: usize,
    budget: u64,
    v1: bool,
) -> Option<usize> {
    let hz = rate as u64;
    // Start of the first replaceable band, as a percentage of Nyquist.
    // WMA2 groups nearby rates. Version 1 uses exact rate matches.
    let noise_rate = if v1 {
        rate
    } else {
        match rate {
            12000 => 11025,
            24000 | 32000 => 22050,
            48000 => 44100,
            _ => rate,
        }
    };
    match noise_rate {
        8000 if bitrate * 8 <= 5 * hz * channels as u64 => Some(50),
        8000 if bitrate * 4 <= 3 * hz * channels as u64 => Some(65),
        11025 => Some(70),
        16000 if bitrate * 2 <= hz * channels as u64 => Some(30),
        16000 => Some(50),
        22050 if budget < 116 * hz => Some(if budget >= 72 * hz { 70 } else { 60 }),
        12000 | 24000 | 32000 | 48000 if bitrate * 5 < 3 * hz * channels as u64 => Some(50),
        12000 | 24000 | 32000 | 48000 if bitrate * 5 < 4 * hz * channels as u64 => Some(60),
        12000 | 24000 | 32000 | 48000 => Some(75),
        44100 if budget < 61 * hz => Some(40),
        _ => None,
    }
}

struct PacketIndex {
    starts: Vec<(usize, usize)>,
    header_bits: usize,
    frames: usize,
}

impl PacketIndex {
    fn read(
        r: &mut (impl Read + Seek),
        base: u64,
        stride: usize,
        packets: usize,
        width: usize,
    ) -> Option<Self> {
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
            let mut b = Bits::new(&buf);
            b.skip(4)?;
            let count = b.get(4)?;
            let start = header_bits + b.get(width)?;
            // A first packet with one start may contain only the head of
            // the first frame. The continuation is read from packet two.
            if count == 0 || start > stride * 8 {
                return None;
            }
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
    if shift > 0 && !v1 {
        if let Some(edges) = short_bands(rate, size) {
            return edges.to_vec();
        }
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
        // WMA selects a pair of run/level tables using the bit budget
        // per channel, with a stereo allowance for mid/side coding.
        let budget = bitrate * if channels == 2 { 80 } else { 100 };
        let hz = rate as u64;
        if bitrate < 8000 {
            return None;
        }
        let book = if rate < 32000 || budget >= 116 * hz {
            89
        } else if budget >= 72 * hz {
            110
        } else {
            108
        };

        let noise = noise_threshold(rate, bitrate, channels, budget, v1);
        let packets = usize::try_from(bytes / stride as u64).ok()?;
        if packets < 2 || packets.checked_mul(n).is_none() {
            return None;
        }

        let PacketIndex {
            starts,
            header_bits,
            frames,
        } = if flags & 2 != 0 {
            // The continuation length is in bits. Its width depends on the
            // nominal frame size, independently of the ASF packet layout.
            let units = 8 * (rate * channels) as u64;
            let average = (bitrate * n as u64 + units / 2) / units;
            let width = average.ilog2() as usize + 5;

            PacketIndex::read(r, base, stride, packets, width)?
        } else {
            PacketIndex {
                starts: Vec::new(),
                header_bits: 0,
                frames: packets,
            }
        };
        if frames < 2 || frames.checked_mul(n).is_none() {
            return None;
        }
        let max_shift = maximum_shift(flags, bitrate, channels, n);
        let mut track = Self {
            compact_noise: false,
            probe_at: None,
            alternate: Vec::new(),
            book,
            noise,
            lsp: flags & 1 == 0,
            n,
            channels,
            rate,
            stride,
            frames,
            starts,
            header_bits,
            v1,
            bands: (0..=max_shift)
                .map(|shift| band_edges(rate, n, shift, v1))
                .collect(),
            windows: (0..=max_shift)
                .map(|s| aac::window(n >> s, false))
                .collect(),
            size_bits: if max_shift == 0 {
                0
            } else {
                max_shift.ilog2() as usize + 1
            },
            checkpoints: Default::default(),
        };
        if v1 && (!track.lsp || noise.is_some()) && max_shift > 0 {
            r.seek(SeekFrom::Start(base)).ok()?;
            track.select_layout(r, 0, &History::default())?;
        }
        Some(track)
    }
}

#[test]
fn short_blocks_follow_per_channel_bitrate_and_frame_capacity() {
    assert_eq!(maximum_shift(0, 64_000, 2, 2048), 0);
    assert_eq!(maximum_shift(4, 63_999, 2, 2048), 1);
    assert_eq!(maximum_shift(4, 64_000, 2, 2048), 3);
    assert_eq!(maximum_shift(4, 64_000, 2, 512), 2);
}

// MPEG-4 AAC: Main, Low Complexity and Long Term Prediction profiles with
// 1024 or 960 coefficients and any channel arrangement.
use super::{
    Media,
    binary::LIMIT,
    bits::Bits,
    coeff::{BAND128, BAND1024},
    mix::{self, Gains, Speaker},
    sbr::{self, Sbr},
    surround::{Mixed, Pcm},
};
use std::{
    f64::consts::PI,
    sync::{LazyLock, Mutex},
};

mod block;
mod channel;
mod layout;
mod synthesis;

use layout::{Place, arrange, places, program, standard};
use synthesis::State;
pub(super) use synthesis::window;
pub const RATES: [usize; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];
pub fn header(b: &[u8]) -> Option<(usize, usize, usize, usize)> {
    let h = b.get(..7)?;
    // Main, LC and LTP. Scalable sampling rate streams are not decoded.
    if h[0] != 255 || h[1] & 246 != 240 || h[2] >> 6 == 2 {
        return None;
    }
    let idx = (h[2] >> 2 & 15) as usize;
    let nc = ((h[2] & 1) * 4 + (h[3] >> 6)) as usize;
    let len = (h[3] & 3) as usize * 2048 + h[4] as usize * 8 + (h[5] >> 5) as usize;
    // With a checksum the positions of additional blocks follow the header.
    let start = if h[1] & 1 == 0 { 7 + 2 * blocks(b) } else { 7 };
    (idx < 13 && len > start).then_some((idx, nc, start, len))
}
/// Raw data blocks in an ADTS frame.
pub(super) fn blocks(b: &[u8]) -> usize {
    (b[6] & 3) as usize + 1
}
const SINGLE: usize = 0;
const PAIR: usize = 1;
const COUPLING: usize = 2;
const LOW: usize = 3;
/// Decoder parameters of a stream besides its rate.
#[derive(Clone, PartialEq, Debug)]
struct Setup {
    object: usize,
    /// Coefficients of a long window.
    frame: usize,
    /// Explicitly signalled band replication, and whether it keeps the rate.
    replicated: Option<bool>,
    half: bool,
    places: Vec<Place>,
}
/// Containers pass a single number along with every packet. Values up to 14
/// are channel configurations of plain LC streams, others select a setup.
static SETUPS: Mutex<Vec<Setup>> = Mutex::new(vec![]);
const REGISTERED: usize = 256;
impl Setup {
    fn plain(config: usize) -> Option<Self> {
        Some(Self {
            object: 2,
            frame: 1024,
            replicated: None,
            half: false,
            places: match config {
                0 => vec![],
                _ => places(standard(config)?, &[]),
            },
        })
    }
    fn of(code: usize) -> Option<Self> {
        match code.checked_sub(REGISTERED) {
            None => Self::plain(code),
            Some(i) => SETUPS.lock().ok()?.get(i).cloned(),
        }
    }
    fn code(self, config: usize) -> Option<usize> {
        if config > 0 && Self::plain(config).as_ref() == Some(&self) {
            return Some(config);
        }
        let mut all = SETUPS.lock().ok()?;
        let i = all.iter().position(|s| *s == self).or_else(|| {
            all.push(self);
            (all.len() < 4096).then_some(all.len() - 1)
        })?;
        Some(REGISTERED + i)
    }
}
#[derive(Clone)]
struct Windows {
    seq: usize,
    kbd: bool,
    max: usize,
    groups: Vec<usize>,
    edges: &'static [usize],
    /// Distance between short windows.
    step: usize,
    /// Main profile prediction flags and the reset group.
    predict: Option<Vec<bool>>,
    reset: usize,
    /// Long term prediction may be present, in either channel of a pair.
    predicted: bool,
    ltp: Option<Ltp>,
}
#[derive(Clone)]
struct Ltp {
    lag: usize,
    gain: f64,
    used: Vec<bool>,
}
impl Ltp {
    fn parse(r: &mut Bits, max: usize) -> Option<Self> {
        let lag = r.get(11)?;
        let gain = [
            0.570829, 0.696616, 0.813004, 0.911304, 0.984900, 1.067894, 1.194601, 1.369533,
        ][r.get(3)?];
        let mut used = vec![];
        for _ in 0..max.min(40) {
            used.push(r.flag()?)
        }
        Some(Self { lag, gain, used })
    }
}
const PREDICTED: [usize; 13] = [33, 33, 38, 40, 40, 40, 41, 41, 37, 37, 37, 34, 34];
/// The shorter transforms use the same bands up to their length.
static BANDS: LazyLock<Vec<[&'static [usize]; 4]>> = LazyLock::new(|| {
    let cut = |edges: &'static [usize], n: usize| -> &'static [usize] {
        let mut v: Vec<_> = edges.iter().copied().filter(|&e| e < n).collect();
        v.push(n);
        Box::leak(v.into_boxed_slice())
    };
    (0..13)
        .map(|i| {
            [
                BAND1024[i],
                BAND128[i],
                cut(BAND1024[i], 960),
                cut(BAND128[i], 120),
            ]
        })
        .collect()
});
#[derive(Clone, Copy)]
struct Context {
    idx: usize,
    object: usize,
    frame: usize,
}
struct Filter {
    start: usize,
    end: usize,
    reverse: bool,
    lpc: Vec<f64>,
}
struct Channel {
    w: Windows,
    books: Vec<usize>,
    gain: Vec<f64>,
    x: [f64; 1024],
    filters: Vec<Filter>,
}
pub(super) use super::mdct::inverse;
#[derive(Default)]
struct Track {
    kind: usize,
    tag: usize,
    ch: [State; 2],
    sbr: Sbr,
}
struct Parsed {
    kind: usize,
    tag: usize,
    ch: Vec<Channel>,
    sbr: Option<Vec<sbr::Data>>,
}
#[derive(Default)]
pub struct Decoder {
    tracks: Vec<Track>,
    setup: Option<(usize, Setup)>,
    /// Output has twice the core rate.
    pub enhanced: bool,
    /// The stream began without band replication.
    basic: bool,
    rng: u32,
    /// Channels in the latest packet, whatever its configuration says.
    pub channels: usize,
}
impl Decoder {
    /// Forget all signal history but not the format of the stream.
    pub(super) fn restart(&mut self) {
        self.tracks.clear()
    }
    /// Every frame may depend on all earlier ones.
    pub(super) fn adaptive(&self) -> bool {
        self.enhanced
            || self
                .setup
                .as_ref()
                .is_some_and(|s| s.1.half || s.1.object != 2)
    }
    fn track(&mut self, kind: usize, tag: usize) -> &mut Track {
        let i = self
            .tracks
            .iter()
            .position(|t| (t.kind, t.tag) == (kind, tag))
            .unwrap_or_else(|| {
                self.tracks.push(Track {
                    kind,
                    tag,
                    ..Default::default()
                });
                self.tracks.len() - 1
            });
        &mut self.tracks[i]
    }
    /// One LATM packet including its LOAS header.
    pub fn latm(&mut self, b: &[u8], last: &mut Option<Latm>, out: &mut Pcm) -> Option<()> {
        let (layout, start) = Latm::read(b, *last)?;
        *last = Some(layout);
        let mut r = Bits::new(b);
        r.pos = start;
        for _ in 0..layout.blocks {
            let mut n = layout.fixed.unwrap_or(0);
            while layout.fixed.is_none() {
                let v = r.get(8)?;
                n += 8 * v;
                if v < 255 {
                    break;
                }
            }
            let data = piece(&mut r, n)?;
            self.packet(&data, layout.idx, layout.channels, out)?
        }
        Some(())
    }
    /// One ADTS frame including its header.
    pub fn adts(&mut self, b: &[u8], out: &mut Pcm) -> Option<()> {
        let (idx, nc, start, _) = header(b)?;
        let mut r = Bits::new(b);
        r.skip(start * 8)?;
        if self.setup.is_none() {
            let mut setup = Setup::plain(nc)?;
            setup.object = (b[2] >> 6) as usize + 1;
            self.setup = Some((nc, setup))
        }
        let n = blocks(b);
        for _ in 0..n {
            self.block(&mut r, idx, nc, out)?;
            r.pos = r.pos.next_multiple_of(8);
            if n > 1 && b[1] & 1 == 0 {
                r.skip(16)?
            }
        }
        Some(())
    }
    pub fn packet(&mut self, data: &[u8], idx: usize, nc: usize, out: &mut Pcm) -> Option<()> {
        self.block(&mut Bits::new(data), idx, nc, out)
    }
    /// Bytes of the packet that begins here, which only its end mark tells.
    pub fn extent(&mut self, data: &[u8], (idx, nc): (usize, usize)) -> Option<usize> {
        let mut r = Bits::new(data);
        self.block(&mut r, idx, nc, &mut Pcm::default())?;
        let mut end = r.clone();
        end.pos = r.pos.checked_sub(3)?;
        let rest = r.pos.next_multiple_of(8) - r.pos;
        (end.get(3)? == 7 && r.get(rest)? == 0).then_some(r.pos / 8)
    }
}
pub fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    super::packets::decode(m, b)
}
// Escape values are allowed for the usual rates only.
fn rate_index(r: &mut Bits) -> Option<usize> {
    match r.get(4)? {
        15 => {
            let rate = r.get(24)?;
            RATES.iter().position(|&v| v == rate)
        }
        i => (i < 13).then_some(i),
    }
}
/// Size of a LATM packet with its LOAS header.
pub fn loas(b: &[u8]) -> Option<usize> {
    let h = b.get(..3)?;
    let n = (h[1] as usize & 31) << 8 | h[2] as usize;
    (h[0] == 0x56 && h[1] >> 5 == 7 && n > 1).then_some(n + 3)
}
/// Layout of LATM packets, ISO 14496-3 section 1.7. It is repeated now and
/// then, and the packets in between refer to it.
#[derive(Clone, Copy, PartialEq)]
pub struct Latm {
    pub idx: usize,
    pub channels: usize,
    /// Raw data blocks for each packet.
    pub blocks: usize,
    /// Size in bits if all blocks have the same.
    fixed: Option<usize>,
}
impl Latm {
    /// The layout in a packet, or `last` if the packet refers to it. Also
    /// returns the position of the first block.
    pub fn read(b: &[u8], last: Option<Self>) -> Option<(Self, usize)> {
        let mut r = Bits::new(b);
        r.skip(24)?;
        if r.flag()? {
            return Some((last?, r.pos));
        }
        let version = r.flag()?;
        if version {
            if r.flag()? {
                return None;
            }
            Self::value(&mut r)?;
        }
        // One program with one layer.
        r.skip(1)?;
        let blocks = r.get(6)? + 1;
        if r.get(7)? != 0 {
            return None;
        }

        let (idx, channels) = Self::audio_config(&mut r, version)?;
        let fixed = Self::length(&mut r, version)?;
        let layout = Self {
            idx,
            channels,
            blocks,
            fixed,
        };
        Some((layout, r.pos))
    }
    fn value(r: &mut Bits) -> Option<usize> {
        let n = r.get(2)?;
        r.get(8 * (n + 1))
    }
    fn audio_config(r: &mut Bits, version: bool) -> Option<(usize, usize)> {
        if version {
            let n = Self::value(r)?;
            return config(&piece(r, n)?);
        }
        let start = r.pos;
        let n = (r.end - start).min(8 * 256);
        let data = piece(r, n)?;
        let mut c = Bits::new(&data);

        let info = parse(&mut c, false)?;
        r.pos = start + c.pos;
        Some(info)
    }
    fn length(r: &mut Bits, version: bool) -> Option<Option<usize>> {
        let fixed = match r.get(3)? {
            0 => {
                r.skip(8)?;
                None
            }
            1 => Some((r.get(9)? + 20) * 8),
            _ => return None,
        };
        // Other data follows the blocks and is not needed.
        if r.flag()? {
            if version {
                Self::value(r)?;
            } else {
                while r.get(9)? > 255 {}
            }
        }
        if r.flag()? {
            r.skip(8)?
        }

        Some(fixed)
    }
}
/// Copy bits to the start of a byte.
fn piece(r: &mut Bits, mut n: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(n / 8 + 1);
    while n >= 8 {
        out.push(r.get(8)? as u8);
        n -= 8
    }
    if n > 0 {
        out.push((r.get(n)? << (8 - n)) as u8)
    }
    Some(out)
}
/// Speakers of a stream with these parameters.
pub fn speakers(channels: usize) -> usize {
    match channels & 15 {
        7 => 8,
        n => n,
    }
}
/// Rate index and stream parameters of an AudioSpecificConfig.
pub fn config(b: &[u8]) -> Option<(usize, usize)> {
    parse(&mut Bits::new(b), true)
}
fn object(r: &mut Bits) -> Option<usize> {
    match r.get(5)? {
        31 => Some(32 + r.get(6)?),
        v => Some(v),
    }
}
fn parse(r: &mut Bits, extended: bool) -> Option<(usize, usize)> {
    let mut kind = object(r)?;
    let idx = rate_index(r)?;
    let nc = r.get(4)?;
    let mut extension = None;
    let mut replicated = None;
    if matches!(kind, 5 | 29) {
        extension = Some(rate_index(r)?);
        replicated = Some(true);
        kind = object(r)?;
    }
    if !matches!(kind, 1 | 2 | 4) {
        return None;
    }
    let mut setup = core_setup(r, nc, kind)?;
    if extended && replicated.is_none() && r.get(11) == Some(0x2b7) && object(r) == Some(5) {
        replicated = r.flag();
        if replicated == Some(true) {
            extension = Some(rate_index(r)?)
        }
    }
    setup.replication(idx, replicated, extension);
    Some((idx, setup.code(nc)?))
}
fn core_setup(r: &mut Bits, nc: usize, kind: usize) -> Option<Setup> {
    let mut setup = Setup::plain(nc)?;
    setup.object = kind;
    if r.flag()? {
        setup.frame = 960
    }
    if r.flag()? {
        r.skip(14)?
    }
    r.skip(1)?;
    if nc == 0 {
        setup.places = program(r)?
    }

    Some(setup)
}
impl Setup {
    fn replication(&mut self, idx: usize, mut replicated: Option<bool>, extension: Option<usize>) {
        if self.frame == 960 {
            replicated = None
        }
        self.replicated = replicated;
        if replicated == Some(true) {
            self.half = extension == Some(idx)
        }
    }
}
#[test]
fn configurations() {
    assert_eq!(config(&[0x12, 0x10]), Some((4, 2)));
    assert_eq!(config(&[0x11, 0xb0]), Some((3, 6)));
    // Explicit band replication over a 22050 Hz core.
    let (idx, code) = config(&[0x2b, 0x8a, 0x08, 0x00]).unwrap();
    assert_eq!((idx, code >= REGISTERED), (7, true));
    assert_eq!(Setup::of(code).unwrap().replicated, Some(true));
    assert_eq!(config(&[0x2b, 0x8a, 0x08, 0x00]), Some((idx, code)));
    // Scalable sampling rate.
    assert_eq!(config(&[0x1a, 0x10]), None);
    assert_eq!(config(&[0x12]), None);
}

#[cfg(test)]
mod tests;

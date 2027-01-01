// DTS and DTS-HD, ETSI TS 102 114. A frame has a core, extensions of it and
// perhaps a lossless part that refines or replaces the core.
mod bits;
mod core;
mod express;
mod lossless;
mod substream;
mod synth;
mod tables;
use crate::{
    bits::Bits,
    mix::{self, Speaker},
    surround::Pcm,
};
use std::borrow::Cow;
/// Speakers of the WAVE order for each bit of a DTS mask.
const SPEAKERS: [Speaker; 28] = [
    2, 0, 1, 9, 10, 3, 8, 4, 5, 9, 10, 6, 7, 12, 13, 14, 3, 6, 7, 11, 12, 14, 16, 15, 17, 8, 4, 5,
];
/// Speakers of the masks for front channels at the sides, where the usual
/// surround channels are behind the listener.
const WIDE: [Speaker; 28] = {
    let mut v = SPEAKERS;
    (v[3], v[4], v[17], v[18]) = (4, 5, 9, 10);
    v
};
fn speakers(s: &core::Sound) -> &'static [Speaker; 28] {
    let mask = s.channels.iter().fold(0u32, |m, c| m | 1 << c.0);
    if mask & !(1 << 5) == 0x6001f {
        &WIDE
    } else {
        &SPEAKERS
    }
}
/// A frame as far as its headers describe it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Info {
    /// Rate of the core, or of a lossless stream without one.
    pub rate: usize,
    /// Bytes in the stream.
    pub size: usize,
    pub samples: usize,
}
/// The four ways to store the sync word of the core.
fn order(b: &[u8]) -> Option<Order> {
    Some(match *b.get(..6)? {
        [0x7f, 0xfe, 0x80, 0x01, ..] => Order::Big,
        [0xfe, 0x7f, 0x01, 0x80, ..] => Order::Little,
        [0x1f, 0xff, 0xe8, 0x00, 0x07, x] if x >= 0xf0 => Order::Big14,
        [0xff, 0x1f, 0x00, 0xe8, x, 0x07] if x >= 0xf0 => Order::Little14,
        _ => return None,
    })
}
#[derive(Clone, Copy, PartialEq)]
enum Order {
    Big,
    Little,
    /// Fourteen bits in each word of sixteen.
    Big14,
    Little14,
}
/// The same data in 16 bit words, highest byte first.
fn convert(b: &[u8]) -> Cow<'_, [u8]> {
    let order = match order(b) {
        None | Some(Order::Big) => return Cow::Borrowed(b),
        Some(o) => o,
    };
    let words = b.as_chunks::<2>().0.iter().map(|w| match order {
        Order::Big14 => u16::from_be_bytes([w[0], w[1]]),
        _ => u16::from_le_bytes([w[0], w[1]]),
    });
    if order == Order::Little {
        return words.flat_map(u16::to_be_bytes).collect();
    }
    let mut out = Vec::with_capacity(b.len());
    let (mut held, mut n) = (0u32, 0);
    for w in words {
        held = held << 14 | w as u32 & 0x3fff;
        n += 14;
        while n >= 8 {
            n -= 8;
            out.push((held >> n) as u8)
        }
    }
    if n > 0 {
        out.push((held << (8 - n)) as u8)
    }
    Cow::Owned(out)
}
/// Bytes behind a frame that show whether it goes on.
pub(crate) const HEAD: usize = 28;
/// The frame of a core that begins here.
pub(crate) fn header(b: &[u8]) -> Option<Info> {
    let order = order(b)?;
    let head = convert(&b[..b.len().min(HEAD)]);
    let h = core::Header::read(&mut Bits::new(&head))?;
    let size = match order {
        Order::Big => h.size,
        Order::Little => h.size.next_multiple_of(2),
        _ => (h.size * 8).div_ceil(14) * 2,
    };
    Some(Info {
        rate: h.rate as usize,
        size,
        samples: h.samples(),
    })
}
/// The frame of a stream without a core. Not all of them describe the stream,
/// so that rate and samples may be zero.
fn coreless(b: &[u8]) -> Option<Info> {
    let (size, _) = substream::size(b)?;
    let mut fixed = substream::Fixed::default();
    let length = substream::duration(b).unwrap_or(0.);
    // The description is within the header, which may be all there is.
    let rate = match substream::read(b, &mut fixed) {
        _ if length == 0. => 0,
        Some(_) if fixed.rate > 0 => fixed.rate as usize,
        _ => 48000,
    };
    Some(Info {
        rate,
        size,
        samples: (length * rate as f64).round() as usize,
    })
}
/// Whether a frame with a core begins here.
pub(crate) fn cored(b: &[u8]) -> bool {
    order(b).is_some()
}
/// The frame at this position, of either kind.
pub(crate) fn sync(b: &[u8]) -> Option<Info> {
    header(b).or_else(|| coreless(b))
}
/// What a frame tells about its stream.
pub(crate) struct About {
    pub name: &'static str,
    pub rate: usize,
    /// All channels, and whether one of them is for low frequencies.
    pub channels: usize,
    pub low: bool,
    /// Bits of the source or zero.
    pub depth: usize,
}
/// Describes a frame, of which only the beginning may be there.
pub(crate) fn about(b: &[u8]) -> Option<About> {
    let b = convert(b);
    let head = order(&b).and_then(|_| core::Header::read(&mut Bits::new(&b)));
    let rest = match &head {
        Some(h) => b.get(h.size.next_multiple_of(4)..).unwrap_or_default(),
        None => &b,
    };
    let mut fixed = substream::Fixed::default();
    let asset = substream::read(rest, &mut fixed).unwrap_or_default();
    if asset.lossless.is_some() {
        return Some(master_info(fixed, head));
    }
    let mut d = Decoder::default();
    let s = d.decode(&b)?;
    let name = profile(head.is_some(), &asset, d.core.extensions());
    Some(About {
        name,
        rate: s.rate as usize,
        channels: s.channels.len(),
        low: s.get(core::LFE).is_some(),
        depth: match head {
            Some(h) if fixed.depth == 0 => h.depth,
            _ => fixed.depth,
        },
    })
}
fn master_info(fixed: substream::Fixed, head: Option<core::Header>) -> About {
    About {
        name: "DTS-HD Master Audio",
        rate: fixed.rate as usize,
        channels: fixed.channels,
        low: fixed.low || head.is_some_and(|h| h.mask() >> core::LFE & 1 > 0),
        depth: fixed.depth,
    }
}

fn profile(cored: bool, asset: &substream::Asset, (more, wide): (bool, bool)) -> &'static str {
    if !cored {
        "DTS Express"
    } else if asset.bits.is_some() || asset.more.is_some() || asset.bands.is_some() {
        "DTS-HD High Resolution Audio"
    } else if wide {
        "DTS 96/24"
    } else if more {
        "DTS-ES"
    } else {
        "DTS"
    }
}

#[derive(PartialEq)]
enum Refinement {
    Missing,
    Full,
    Delayed,
}

#[derive(Default)]
pub(crate) struct Decoder {
    core: core::Core,
    fixed: substream::Fixed,
    lossless: lossless::Lossless,
    express: express::Express,
    /// The previous frame had a core whose filters now have their history.
    warm: bool,
    /// The previous frame was lossless.
    exact: bool,
    /// The frame has only what refines a core.
    lone: bool,
    /// Rate of the output, set by the first frame.
    rate: usize,
}
impl Decoder {
    /// The output rate, once a frame has been decoded.
    pub fn rate(&self) -> Option<usize> {
        Some(self.rate).filter(|&r| r > 0)
    }
    /// Finds the highest rate among some packets.
    pub fn start(first: &[Vec<u8>]) -> Option<Self> {
        let mut d = Self::default();
        let mut rate = None;
        for b in first {
            d.rate = 0;
            let _ = d.frame(b, &mut Pcm::default());
            rate = rate.max(d.rate())
        }
        d.rate = rate?;
        d.reset();
        Some(d)
    }
    /// Samples of a packet at the output rate, as far as its header tells.
    pub fn length(&self, b: &[u8]) -> Option<usize> {
        let info = sync(b).filter(|i| i.rate > 0)?;
        Some(info.samples * self.rate / info.rate)
    }
    /// Forget the past but not the output rate.
    pub fn reset(&mut self) {
        *self = Self {
            rate: self.rate,
            ..Self::default()
        }
    }
    pub fn frame(&mut self, data: &[u8], out: &mut Pcm) -> Option<()> {
        let data = convert(data);
        let mut b = &data[..];
        let from = out.len();
        // Most packets hold one frame, perhaps with padding.
        while let Some(n) = whole(b) {
            let n = n.min(b.len());
            match self.decode(&b[..n]) {
                Some(s) => self.mix(&s, out),
                // A stream may be cut between the core of a frame and the
                // rest, which means nothing on its own.
                None if self.lone => {
                    let n = self.length(b).filter(|&n| n > 0)?;
                    out.resize(out.len() + n)
                }
                None => return None,
            }
            b = &b[n..];
            while b.first() == Some(&0) {
                b = &b[1..]
            }
        }
        (out.len() > from).then_some(())
    }
    /// The parts of one frame.
    fn decode(&mut self, data: &[u8]) -> Option<core::Sound> {
        self.lone = false;
        let warm = std::mem::take(&mut self.warm);
        let exact = std::mem::take(&mut self.exact);
        let (has_core, rest) = self.read_core(data)?;
        let asset = substream::read(rest, &mut self.fixed);
        let part = |r: &Option<std::ops::Range<usize>>| rest.get(r.clone()?);
        // Only the first substream belongs to this program.
        let asset = asset.unwrap_or_default();
        let refined = [&asset.lossless, &asset.bands, &asset.more, &asset.bits];
        self.lone = !has_core && refined.iter().any(|r| r.is_some());
        let refinement = self.refinement(part(&asset.lossless), &asset, has_core, exact);
        if has_core {
            let bands = (refinement == Refinement::Missing).then(|| part(&asset.bands));
            self.core
                .extend(data, part(&asset.more), part(&asset.bits), bands)
        }
        if refinement != Refinement::Missing {
            return self.finish_lossless(has_core, warm, refinement == Refinement::Delayed);
        }
        if !has_core {
            return self.express.read(part(&asset.express)?);
        }
        let mut sound = self.core.filter(false, asset.lossless.is_some())?;
        self.warm = true;
        self.core.separate(&mut sound)?;
        Some(sound)
    }
    fn read_core<'a>(&mut self, data: &'a [u8]) -> Option<(bool, &'a [u8])> {
        if order(data).is_none() {
            return Some((false, data));
        }
        if self.core.read(data).is_none() {
            self.core.clear();
            self.lossless.clear();
            return None;
        }
        let n = self.core.header.as_ref()?.size.next_multiple_of(4);
        Some((true, data.get(n..).unwrap_or_default()))
    }

    fn refinement(
        &mut self,
        data: Option<&[u8]>,
        asset: &substream::Asset,
        has_core: bool,
        exact: bool,
    ) -> Refinement {
        let Some(data) = data else {
            return Refinement::Missing;
        };
        let source = lossless::Source {
            data,
            sync: asset.sync,
            stream: asset.stream,
            placed: self.fixed.placed,
        };
        match self.lossless.read(&source) {
            Ok(()) => Refinement::Full,
            Err(lossless::Failure::Late) if exact && has_core && self.lossless.layers() > 0 => {
                Refinement::Delayed
            }
            Err(e) => {
                self.lone &= matches!(e, lossless::Failure::Late);
                Refinement::Missing
            }
        }
    }

    fn finish_lossless(
        &mut self,
        has_core: bool,
        warm: bool,
        mut skip: bool,
    ) -> Option<core::Sound> {
        let core = if has_core {
            let double = self.lossless.rate() == 96000
                && self.core.header.as_ref().is_some_and(|h| h.rate == 48000);
            skip |= !warm && self.lossless.dependent() && self.lossless.layers() > 1;
            self.warm = true;
            Some(self.core.filter(double, true)?)
        } else {
            None
        };
        if let Some(sound) = self.lossless.finish(core.as_ref(), skip) {
            self.exact = true;
            return Some(sound);
        }
        let mut sound = core?;
        self.core.separate(&mut sound)?;
        Some(sound)
    }
    fn weights(s: &core::Sound) -> Vec<mix::Gains> {
        let list = &s.channels;
        let table = speakers(s);
        let speakers: Vec<_> = list
            .iter()
            .map(|c| table.get(c.0 as usize).copied().unwrap_or(mix::NONE))
            .collect();
        mix::weights(&speakers)
    }

    fn mix(&mut self, s: &core::Sound, out: &mut Pcm) {
        let weights = Self::weights(s);
        let list = &s.channels;
        let scale = 1. / (1 << 23) as f32;
        let n = list.first().map_or(0, |c| c.1.len());
        let mut all = vec![mix::Gains::default(); n];
        for ((_, x), w) in list.iter().zip(&weights) {
            let w = w.map(|w| w * scale);
            if w == [0.; 10] {
                continue;
            }
            for (out, &v) in all.iter_mut().zip(x) {
                for (out, w) in out.iter_mut().zip(w) {
                    *out += v as f32 * w
                }
            }
        }
        let rate = s.rate as usize;
        if self.rate == 0 {
            self.rate = rate
        }
        if self.rate != rate {
            all = fit(&all, rate, self.rate)
        }
        out.add(mix::wide(&weights), all)
    }
}
/// Bytes of the frame that begins here with all its extensions, as far as
/// they show in the data.
pub(crate) fn whole(b: &[u8]) -> Option<usize> {
    let mut last = None;
    let mut n = match order(b) {
        Some(_) => {
            let n = header(b)?.size;
            // Extensions begin at a multiple of four bytes.
            let next = n.next_multiple_of(4);
            match b.get(next..).and_then(substream::size) {
                Some(_) => next,
                None => return Some(n),
            }
        }
        None => 0,
    };
    // Further substreams of the same frame have higher numbers.
    while let Some((more, _)) = b.get(n..).and_then(substream::size)
        && last.is_none_or(|i| substream::index(&b[n..]) > i)
    {
        last = Some(substream::index(&b[n..]));
        n += more
    }
    Some(n).filter(|&n| n > 0)
}
/// Frames without an extension that others have run at a fraction of the rate.
fn fit(x: &[mix::Gains], from: usize, to: usize) -> Vec<mix::Gains> {
    let n = x.len() * to / from.max(1);
    (0..n)
        .map(|i| {
            let at = i as f64 * from as f64 / to as f64;
            let k = at as usize;
            let part = (at - k as f64) as f32;
            let (a, b) = (x[k], x[(k + 1).min(x.len() - 1)]);
            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part)
        })
        .collect()
}
#[cfg(test)]
mod tests;

// The extension substream of DTS-HD: which components a frame has and where.
use crate::bits::Bits;
use std::ops::Range;
/// Properties that only some frames repeat.
#[derive(Default)]
pub struct Fixed {
    /// Every channel has a loudspeaker of its own.
    pub placed: bool,
    pub depth: usize,
    pub rate: u32,
    pub channels: usize,
    /// One of them is for low frequencies.
    pub low: bool,
    /// Downmixes to two and six channels are part of the asset.
    stereo: bool,
    six: bool,
    /// Channels of each output of an external mixer.
    outputs: Option<Vec<usize>>,
}
#[derive(Default)]
pub struct Asset {
    pub core: Option<Range<usize>>,
    pub bits: Option<Range<usize>>,
    pub more: Option<Range<usize>>,
    pub bands: Option<Range<usize>>,
    pub express: Option<Range<usize>>,
    pub lossless: Option<Range<usize>>,
    /// Offset of the next lossless frame that begins here, and the frames to
    /// wait before it may be used.
    pub sync: Option<(usize, usize)>,
    pub stream: usize,
}
pub const SYNC: usize = 0x64582025;
pub const RATES: [u32; 16] = [
    8000, 16000, 32000, 64000, 128000, 22050, 44100, 88200, 176400, 352800, 12000, 24000, 48000,
    96000, 192000, 384000,
];
/// Number of the substream that begins here, from zero for each frame.
pub fn index(b: &[u8]) -> usize {
    b.get(5).map_or(0, |v| v >> 6) as usize
}
/// Bytes of the substream that begins here, and those of its header.
pub fn size(b: &[u8]) -> Option<(usize, usize)> {
    let mut b = Bits::new(b);
    if b.get(32)? != SYNC {
        return None;
    }
    b.skip(10)?;
    let wide = b.get(1)? * 4;
    let head = b.get(8 + wide)? + 1;
    let size = b.get(16 + wide)? + 1;
    (head >= 12 && size >= head).then_some((size, head))
}
/// Seconds of a frame, if this one describes the stream.
pub fn duration(b: &[u8]) -> Option<f64> {
    let mut b = Bits::new(b);
    b.skip(42)?;
    let wide = b.get(1)? * 4;
    b.skip(24 + 2 * wide)?;
    if !b.flag()? {
        return None;
    }
    let clock = [32000., 44100., 48000., 0.][b.get(2)?];
    let samples = 512 * (b.get(3)? + 1);
    (clock > 0.).then_some(samples as f64 / clock)
}
/// Loudspeakers of a mask in which some bits stand for pairs.
fn speakers(mask: usize) -> usize {
    (mask.count_ones() + (mask & 0xae66).count_ones()) as usize
}
/// The first asset of a substream.
pub fn read(data: &[u8], fixed: &mut Fixed) -> Option<Asset> {
    let (size, head) = size(data)?;
    let mut b = Bits::new(data.get(..head)?);
    b.intact(40, 8 * head)?;
    b.skip(40)?;
    let index = b.get(2)?;
    let width = 16 + 4 * b.get(1)?;
    b.skip(2 * width - 8)?;
    let renewed = b.flag()?;
    let assets = if renewed {
        fixed.programs(&mut b, index)?
    } else {
        1
    };
    let first = b.get(width)? + 1;
    b.skip((assets - 1) * width)?;
    let range = head..head.checked_add(first).filter(|&n| n <= size)?;
    fixed.asset(&mut b, range, renewed, width)
}
impl Fixed {
    fn programs(&mut self, b: &mut Bits, index: usize) -> Option<usize> {
        b.skip(5)?;
        if b.flag()? {
            b.skip(36)?
        }
        let programs = b.get(3)? + 1;
        let assets = b.get(3)? + 1;
        let masks: Vec<_> = (0..programs)
            .map(|_| b.get(index + 1))
            .collect::<Option<_>>()?;
        for m in masks {
            b.skip(8 * m.count_ones() as usize)?
        }
        self.outputs = None;
        if b.flag()? {
            b.skip(2)?;
            let width = (b.get(2)? + 1) * 4;
            let count = b.get(2)? + 1;
            let outputs = (0..count).map(|_| b.get(width).map(speakers));
            self.outputs = Some(outputs.collect::<Option<_>>()?)
        }
        Some(assets)
    }

    fn asset(
        &mut self,
        b: &mut Bits,
        range: Range<usize>,
        renewed: bool,
        width: usize,
    ) -> Option<Asset> {
        let start = b.pos;
        let end = start + 8 * (b.get(9)? + 1);
        b.skip(3)?;
        if renewed {
            self.renew(b)?;
        }
        self.controls(b)?;
        let a = components(b, range, width)?;
        b.seek(end)?;
        Some(a)
    }

    fn renew(&mut self, b: &mut Bits) -> Option<()> {
        if b.flag()? {
            b.skip(4)?
        }
        if b.flag()? {
            b.skip(24)?
        }
        if b.flag()? {
            let n = b.get(10)? + 1;
            b.skip(8 * n)?
        }
        self.depth = b.get(5)? + 1;
        self.rate = RATES[b.get(4)?];
        self.channels = b.get(8)? + 1;
        self.placed = b.flag()?;
        if self.placed {
            self.placement(b)?;
        } else {
            (self.stereo, self.six) = (false, false);
            b.skip(3)?
        }
        Some(())
    }
    fn placement(&mut self, b: &mut Bits) -> Option<()> {
        self.stereo = self.channels > 2 && b.flag()?;
        self.six = self.channels > 6 && b.flag()?;
        let mut bits = 0;
        if b.flag()? {
            bits = (b.get(2)? + 1) * 4;
            self.low = b.get(bits)? & 8 != 0
        }
        let sets = b.get(3)?;
        if sets > 0 && bits == 0 {
            return None;
        }
        let sets: Vec<_> = (0..sets)
            .map(|_| b.get(bits).map(speakers))
            .collect::<Option<_>>()?;
        for n in sets {
            let bits = b.get(5)? + 1;
            for _ in 0..n {
                let m = b.get(bits)?;
                b.skip(5 * m.count_ones() as usize)?
            }
        }
        Some(())
    }
    fn controls(&self, b: &mut Bits) -> Option<()> {
        let range_control = b.flag()?;
        if range_control {
            b.skip(8)?
        }
        if b.flag()? {
            b.skip(5)?
        }
        if range_control && self.stereo {
            b.skip(8)?
        }
        if let Some(outputs) = &self.outputs
            && b.flag()?
        {
            self.mixing(b, outputs)?;
        }
        Some(())
    }
    fn mixing(&self, b: &mut Bits, outputs: &[usize]) -> Option<()> {
        b.skip(7)?;
        let n = if b.get(2)? == 3 { 8 } else { 3 };
        b.skip(n)?;
        let n = if b.flag()? {
            outputs.iter().sum()
        } else {
            outputs.len()
        };
        b.skip(6 * n)?;
        let inputs = self.channels + 6 * self.six as usize + 2 * self.stereo as usize;
        for &n in outputs {
            for _ in 0..inputs {
                let m = b.get(n)?;
                b.skip(6 * m.count_ones() as usize)?
            }
        }
        Some(())
    }
}
/// Components follow each other in the order of their bits.
fn components(b: &mut Bits, range: Range<usize>, width: usize) -> Option<Asset> {
    let mut a = Asset::default();
    let mut at = range.start;
    let mut take = |n: usize| {
        let r = at..at + n;
        at = r.end;
        (at <= range.end).then_some(r)
    };
    let mask = match b.get(2)? {
        0 => b.get(12)?,
        1 => 0x200,
        2 => 0x100,
        _ => 0,
    };
    a.extensions(b, mask, &mut take)?;
    if mask & 0x200 != 0 {
        a.lossless = Some(take(b.get(width)? + 1)?);
        a.lossless_info(b, mask, width)?;
    }
    Some(a)
}

impl Asset {
    fn extensions(
        &mut self,
        b: &mut Bits,
        mask: usize,
        mut take: impl FnMut(usize) -> Option<Range<usize>>,
    ) -> Option<()> {
        if mask & 0x10 != 0 {
            self.core = Some(take(b.get(14)? + 1)?);
            if b.flag()? {
                b.skip(2)?
            }
        }
        if mask & 0x20 != 0 {
            self.bits = Some(take(b.get(14)? + 1)?)
        }
        if mask & 0x40 != 0 {
            self.more = Some(take(b.get(14)? + 1)?)
        }
        if mask & 0x80 != 0 {
            self.bands = Some(take(b.get(12)? + 1)?)
        }
        if mask & 0x100 != 0 {
            self.express = Some(take(b.get(14)? + 1)?);
            if b.flag()? {
                b.skip(2)?
            }
        }
        Some(())
    }

    fn lossless_info(&mut self, b: &mut Bits, mask: usize, width: usize) -> Option<()> {
        if b.flag()? {
            b.skip(4)?;
            let bits = b.get(5)? + 1;
            let wait = b.get(bits)?;
            self.sync = Some((b.get(width)?, wait))
        }
        for bit in [0x400, 0x800] {
            if mask & bit != 0 {
                b.skip(16)?
            }
        }
        self.stream = b.get(3)?;
        Some(())
    }
}

#[test]
fn renewed_asset_restricts_component_to_transmitted_range() {
    let mut fixed = Fixed::default();
    let mut b = Bits::new(&[0x3, 0x0, 0xfc, 0x1, 0x2, 0x0, 0x8]);
    let a = fixed.asset(&mut b, 20..23, true, 16).unwrap();
    assert_eq!(a.express, Some(20..23));
    assert_eq!(b.pos, 56);
    assert_eq!((fixed.depth, fixed.channels), (16, 2));
    b.pos = 0;
    assert!(fixed.asset(&mut b, 20..22, true, 16).is_none());
}

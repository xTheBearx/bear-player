//! Validate WAVE format fields before allocating transform and packet data.
use super::*;

struct Format {
    stride: usize,
    packets: u32,
    channels: usize,
    depth: i32,
    rate: usize,
    lossless: bool,
    unprefixed: bool,
    drc: bool,
    max_shift: usize,
    n: usize,
}

impl Format {
    fn read(fmt: &[u8], len: u64) -> Option<Self> {
        let flags = short(fmt, 32)?;
        let lossless = short(fmt, 0)? == 0x163;
        let unprefixed = lossless && flags == 0x1a1;
        let stride = short(fmt, 12)?;
        let rate = le(fmt, 4)?;
        let max_shift = (flags >> 3) & 7;
        let n = frame_samples(rate, if unprefixed { 0x40 } else { flags })?;
        if n >> max_shift < 128 || stride < 4 || !len.is_multiple_of(stride as u64) {
            return None;
        }
        let header = Self {
            stride,
            packets: u32::try_from(len / stride as u64).ok()?,
            channels: short(fmt, 2)?,
            depth: short(fmt, 18)? as i32,
            rate,
            lossless,
            unprefixed,
            drc: flags & 0x80 != 0,
            max_shift,
            n,
        };
        header.validate(fmt)?;
        Some(header)
    }

    fn validate(&self, fmt: &[u8]) -> Option<()> {
        if !(1..=8).contains(&self.channels)
            || !(8..=32).contains(&short(fmt, 14)?)
            || short(fmt, 16)? != 18
            || !(8..=32).contains(&self.depth)
            || fmt.len() < 36
        {
            return None;
        }
        if self.lossless {
            ((!self.drc || self.unprefixed) && matches!(self.depth, 16 | 24)).then_some(())
        } else {
            (short(fmt, 0)? == 0x162).then_some(())
        }
    }

    fn low_rate(&self, fmt: &[u8]) -> Option<bool> {
        Some(
            !self.lossless
                && short(fmt, 34)? == 0x20c6
                && (self.rate, self.channels, self.depth) == (32000, 2, 16),
        )
    }
}

impl Track {
    pub(super) fn configured(fmt: &[u8], len: u64) -> Option<Self> {
        let h = Format::read(fmt, len)?;
        let n = h.n;
        let transforms = 0..=h.max_shift;
        Some(Self {
            lossless: h.lossless,
            low_rate: h.low_rate(fmt)?,
            unprefixed: h.unprefixed,
            extended_final: false,
            packets: h.packets,
            drc: h.drc,
            rate: h.rate,
            channels: h.channels,
            mix: speakers(h.channels, le(fmt, 20)?)?,
            n,
            edges: transforms
                .clone()
                .map(|k| boundaries(h.rate, n >> k))
                .collect(),
            depth: h.depth,
            stride: h.stride,
            starts: Vec::new(),
            resets: Vec::new(),
            trims: Vec::new(),
            prediction: Default::default(),
            window: transforms.map(|k| aac::window(n >> k, false)).collect(),
        })
    }
}

//! E-AC-3 syncframe metadata, exponent strategies and optional block controls.
use super::{Bits, Decoder, Enhanced, Frame, Mixed};

// Table E.1.9 specifies the six-block exponent patterns.
const STRATEGY: [[usize; 6]; 32] = [
    [1, 0, 0, 0, 0, 0],
    [1, 0, 0, 0, 0, 3],
    [1, 0, 0, 0, 2, 0],
    [1, 0, 0, 0, 3, 3],
    [2, 0, 0, 2, 0, 0],
    [2, 0, 0, 2, 0, 3],
    [2, 0, 0, 3, 2, 0],
    [2, 0, 0, 3, 3, 3],
    [2, 0, 1, 0, 0, 0],
    [2, 0, 2, 0, 0, 3],
    [2, 0, 2, 0, 2, 0],
    [2, 0, 2, 0, 3, 3],
    [2, 0, 3, 2, 0, 0],
    [2, 0, 3, 2, 0, 3],
    [2, 0, 3, 3, 2, 0],
    [2, 0, 3, 3, 3, 3],
    [3, 1, 0, 0, 0, 0],
    [3, 1, 0, 0, 0, 3],
    [3, 2, 0, 0, 2, 0],
    [3, 2, 0, 0, 3, 3],
    [3, 2, 0, 2, 0, 0],
    [3, 2, 0, 2, 0, 3],
    [3, 2, 0, 3, 2, 0],
    [3, 2, 0, 3, 3, 3],
    [3, 3, 1, 0, 0, 0],
    [3, 3, 2, 0, 0, 3],
    [3, 3, 2, 0, 2, 0],
    [3, 3, 2, 0, 3, 3],
    [3, 3, 3, 2, 0, 0],
    [3, 3, 3, 2, 0, 3],
    [3, 3, 3, 3, 2, 0],
    [3, 3, 3, 3, 3, 3],
];

struct Features {
    explicit: bool,
    aht: bool,
    transient: bool,
    atten: bool,
}
impl Enhanced {
    fn features(&mut self, b: &mut Bits, count: usize) -> Option<Features> {
        let explicit = count != 6 || b.flag()?;
        let aht = count == 6 && b.flag()?;
        self.active = true;
        for k in [9, 11, 13, 15, 16, 17, 19, 20, 21] {
            self.ecpl_joined[k] = true
        }
        self.snr = b.get(2)?;
        let transient = b.flag()?;
        if self.snr == 3 {
            return None;
        }
        self.short = b.flag()?;
        self.dither = b.flag()?;
        self.allocation = b.flag()?;
        self.gains = b.flag()?;
        self.delta = b.flag()?;
        self.skip = b.flag()?;
        let atten = b.flag()?;
        Some(Features {
            explicit,
            aht,
            transient,
            atten,
        })
    }

    fn coupling_flags(&mut self, b: &mut Bits, count: usize) -> Option<()> {
        for i in 0..count {
            self.change[i] = i == 0 || b.flag()?;
            self.coupled[i] = if self.change[i] {
                b.flag()?
            } else {
                self.coupled[i - 1]
            };
        }
        Some(())
    }
    fn exponent_modes(
        &mut self,
        b: &mut Bits,
        n: usize,
        count: usize,
        explicit: bool,
    ) -> Option<()> {
        if explicit {
            for i in 0..count {
                for j in usize::from(!self.coupled[i])..=n {
                    self.exponents[i][j] = b.get(2)?
                }
            }
        } else {
            for j in usize::from(!self.coupled.contains(&true))..=n {
                let row = STRATEGY[b.get(5)?];

                for (strategy, value) in self.exponents.iter_mut().take(count).zip(row) {
                    strategy[j] = value;
                }
            }
        }
        Some(())
    }
}

impl Frame {
    fn dialogue(&mut self, b: &mut Bits, d: &mut Decoder, stream_type: usize) -> Option<()> {
        let mode = self.mode;
        b.skip(5)?;
        for _ in 0..if mode == 0 { 2 } else { 1 } {
            b.skip(5)?;
            if b.flag()? {
                b.skip(8)?
            }
        }
        let map = if stream_type == 1 && b.flag()? {
            Some(b.get(16)? as u16)
        } else {
            None
        };
        self.route(map, d)?;
        self.e.stream_type = stream_type;
        Some(())
    }
    fn metadata(&self, b: &mut Bits, count: usize) -> Option<()> {
        let stream_type = self.e.stream_type;
        if b.flag()? {
            self.mixing(b, count)?;
        }
        if b.flag()? {
            self.info(b)?;
        }
        if stream_type == 0 && count != 6 {
            b.skip(1)?
        }
        if stream_type == 2 && (count == 6 || b.flag()?) {
            b.skip(6)?
        }
        if b.flag()? {
            let len = 1 + b.get(6)?;
            b.skip(8 * len)?
        }
        Some(())
    }
    // E.1.2.2 mixing metadata is variable length. Consume it
    // independently of the player's fixed stereo mix policy.
    fn mixing(&self, b: &mut Bits, count: usize) -> Option<()> {
        let (mode, lfe) = (self.mode, self.lfe);
        if mode > 2 {
            b.skip(2)?
        }
        if mode > 2 && mode & 1 != 0 {
            b.skip(6)?
        }
        if mode & 4 != 0 {
            b.skip(6)?
        }
        if lfe && b.flag()? {
            b.skip(5)?
        }
        if self.e.stream_type == 0 {
            self.independent_mix(b, count)?;
        }
        Some(())
    }
    fn independent_mix(&self, b: &mut Bits, count: usize) -> Option<()> {
        let mode = self.mode;
        for _ in 0..2 + usize::from(mode == 0) {
            if b.flag()? {
                b.skip(6)?
            }
        }
        match b.get(2)? {
            1 => b.skip(5)?,
            2 => b.skip(12)?,
            3 => {
                let bytes = b.get(5)? + 2;
                b.skip(bytes * 8)?
            }
            _ => {}
        }
        if mode < 2 {
            for _ in 0..2 - mode {
                if b.flag()? {
                    b.skip(14)?
                }
            }
        }
        if b.flag()? {
            Self::mix_config(b, count)?;
        }
        Some(())
    }
    fn mix_config(b: &mut Bits, count: usize) -> Option<()> {
        for _ in 0..count {
            if count == 1 || b.flag()? {
                b.skip(5)?
            }
        }
        Some(())
    }
    fn info(&self, b: &mut Bits) -> Option<()> {
        let mode = self.mode;
        b.skip(5)?;
        if mode == 2 {
            b.skip(4)?
        }
        if mode >= 6 {
            b.skip(2)?
        }
        for _ in 0..if mode == 0 { 2 } else { 1 } {
            if b.flag()? {
                b.skip(8)?
            }
        }
        b.skip(1)?;
        Some(())
    }

    fn strategies(&mut self, b: &mut Bits, count: usize, features: &Features) -> Option<()> {
        let n = self.n;
        let e = &mut self.e;
        if self.mode > 1 {
            e.coupling_flags(b, count)?;
        }
        e.exponent_modes(b, n, count, features.explicit)?;
        if self.lfe {
            for row in e.exponents.iter_mut().take(count) {
                row[n + 1] = b.get(1)?;
            }
        }
        if e.stream_type == 0 && (count == 6 || b.flag()?) {
            b.skip(n * 5)?;
        }
        if features.aht {
            self.hybrid_channels(b)?;
        }
        Some(())
    }
    fn hybrid_channels(&mut self, b: &mut Bits) -> Option<()> {
        let e = &self.e;
        for j in 0..=self.n + usize::from(self.lfe) {
            if j == 0 && (!e.coupled.iter().all(|v| *v) || e.change[1..].contains(&true)) {
                continue;
            }
            if e.exponents[1..].iter().all(|row| row[j] == 0) && b.flag()? {
                self.ch[j].hybrid = Some(Vec::new())
            }
        }
        Some(())
    }
    fn controls(
        &mut self,
        b: &mut Bits,
        d: &mut Decoder,
        features: &Features,
        count: usize,
    ) -> Option<()> {
        let n = self.n;
        let e = &mut self.e;
        if e.snr == 0 {
            self.a.snr = (b.get(6)? as i32 - 15) * 64;
            let fine = b.get(4)? as i32 * 4;
            for c in &mut self.ch {
                c.fine = fine
            }
        }
        if features.transient {
            for state in &mut d.transients[..n] {
                if b.flag()? {
                    state.schedule(b.get(10)? * 4, b.get(8)?);
                }
            }
        }
        if features.atten {
            e.spectral.attenuations(b, n)?
        }
        Self::offsets(b, count)
    }
    fn offsets(b: &mut Bits, count: usize) -> Option<()> {
        if count != 1 && b.flag()? {
            // ETSI TS 102 366 E.1.3.2.27. Sequential decoding already
            // locates each block. Skip the optional bit offsets, whose
            // width changes at powers of two in 16-bit words.
            let words = b.data.len() / 2;
            let width = 4 + (usize::BITS - words.checked_sub(1)?.leading_zeros()) as usize;
            b.skip((count - 1) * width)?;
        }
        Some(())
    }
    fn blocks(
        &mut self,
        b: &mut Bits,
        d: &mut Decoder,
        count: usize,
        out: &mut Vec<Mixed>,
    ) -> Option<()> {
        let n = self.n;
        for state in &mut d.transients[n..] {
            *state = Default::default()
        }
        self.a.slow = 19;
        self.a.fast = 83;
        self.a.sgain = 1240;
        self.a.knee = 2304;
        self.a.floor = -2048;
        for i in 0..count {
            self.e.block = i;
            self.block(b, d, out)?
        }
        for state in &mut d.transients[..n] {
            state.finish_frame()
        }
        Some(())
    }
}

impl Decoder {
    pub(super) fn enhanced(&mut self, b: &mut Bits, out: &mut Vec<Mixed>) -> Option<()> {
        let stream_type = (b.data[2] >> 6) as usize;
        b.skip(32)?;
        let rate = b.get(2)?;
        if rate == 3 {
            return None;
        }
        let count = [1, 2, 3, 6][b.get(2)?];
        let mode = b.get(3)?;
        let lfe = b.flag()?;
        let mut f = Frame::new(mode, lfe, rate);
        f.seed ^= u16::from_be_bytes(b.data.get(b.data.len() - 2..)?.try_into().ok()?) as u32;
        f.dialogue(b, self, stream_type)?;
        f.metadata(b, count)?;
        let features = f.e.features(b, count)?;
        f.strategies(b, count, &features)?;
        f.controls(b, self, &features, count)?;
        f.blocks(b, self, count, out)
    }
}

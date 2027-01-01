//! Decode the core and its embedded channel extensions.

use super::*;

impl Core {
    /// Forget what a damaged frame has left.
    pub fn clear(&mut self) {
        *self = Self::default()
    }
    /// Read the core itself. The extensions follow by `extend`.
    pub fn read(&mut self, data: &[u8]) -> Option<()> {
        let mut b = Bits::new(data);
        let header = Header::read(&mut b)?;
        self.begin_frame(header);
        self.frame(&mut b, Part::Core)?;
        self.own = self.channels.len();
        let h = self.header.as_ref()?;
        if h.time {
            b.skip(32)?
        }
        // Only the end of the core is certain when the rest is damaged.
        if h.aux {
            let _ = auxiliary(&mut b);
        }
        if let Some(kind) = h.extension {
            self.found = search(kind, data, h.size, b.pos / 32)
        }
        Some(())
    }
    fn begin_frame(&mut self, header: Header) {
        self.more = None;
        self.rear = false;
        self.xbr = false;
        self.found = None;
        self.active = 0;
        if !header.history {
            self.field.forget();
            if let Some(f) = &mut self.high {
                f.forget()
            }
        }
        self.header = Some(header);
        self.channels.clear();
    }
    /// Speaker of a coded channel.
    fn speaker(&self, i: usize) -> Option<u8> {
        let mode = self.header.as_ref()?.mode;
        if let Some(&s) = LAYOUTS[mode].get(i) {
            return Some(match (&self.more, s) {
                (Some(m), LS) if m.core >> LS & 1 == 0 => LSS,
                (Some(m), RS) if m.core >> RS & 1 == 0 => RSS,
                _ => s,
            });
        }
        match &self.more {
            Some(m) => (0..32).filter(|&s| m.mask >> s & 1 != 0).nth(i - self.own),
            None => Some(CS),
        }
    }
    /// Run the filter banks. With `double` the output has twice the rate even
    /// without the extension for it. `bounded` keeps to 24 bits.
    pub fn filter(&mut self, double: bool, bounded: bool) -> Option<Sound> {
        let h = self.header.as_ref()?;
        let wide = double || self.active > 0;
        if wide != self.doubled {
            self.synthesis.fill(Synthesis::default());
            self.last = 0;
            self.doubled = wide
        }
        let mut channels = vec![];
        let rate = h.rate << wide as u32;
        for i in 0..self.channels.len() {
            let out = self.filter_channel(i, double, bounded)?;
            channels.push((self.speaker(i)?, out))
        }
        let h = self.header.as_ref()?;
        if h.low > 0 {
            let mut out = vec![0; h.blocks * 32];
            synth::low(&self.low, h.low == 1, &mut out);
            if wide {
                let mut more = vec![0; h.blocks * 64];
                synth::double(&out, &mut self.last, &mut more);
                out = more
            }
            let n = h.blocks * h.low / 4;
            self.low.copy_within(n..n + 8, 0);
            channels.push((LFE, out))
        }
        Some(Sound { rate, channels })
    }

    fn filter_channel(&mut self, i: usize, double: bool, bounded: bool) -> Option<Vec<i32>> {
        let h = self.header.as_ref()?;
        let wide = self.doubled;
        let unit = if wide { 64 } else { 32 };
        let t = &*TABLES;
        let mut out = vec![0; h.blocks * unit];
        for (n, out) in out.chunks_exact_mut(unit).enumerate() {
            let core = |k| self.field.value(i, k, n);
            let state = &mut self.synthesis[i];
            if !wide {
                let x: [i32; 32] = std::array::from_fn(core);
                let window = if h.perfect { &t.exact } else { &t.smooth };
                state.step(window, &x, out, bounded);
                continue;
            }
            let high = self.high.as_ref().filter(|_| i < self.active && !double);
            let x: [i32; 64] = std::array::from_fn(|k| {
                let v = if k < 32 { core(k) } else { 0 };
                v + high.map_or(0, |f| f.value(i, k, n))
            });
            state.step(&t.wide, &x, out, bounded)
        }
        Some(out)
    }

    /// Take the channels of the extensions out of those of the core.
    pub fn separate(&self, sound: &mut Sound) -> Option<()> {
        let h = self.header.as_ref()?;
        if self.rear && h.es && h.mode >= 8 {
            for side in [LS, RS] {
                sound.pair(side, CS, |v, c| *v = v.wrapping_sub(mul(*c, 5931520, 23)))
            }
        }
        if let Some(m) = self.more.as_ref().filter(|m| m.gain != 0) {
            self.unmix(sound, m)?;
        }
        if !self.rear && self.more.is_none() {
            sound.differences(h)
        }
        Some(())
    }
    fn unmix(&self, sound: &mut Sound, m: &More) -> Option<()> {
        for (_, out) in sound.channels.iter_mut().filter(|c| m.core >> c.0 & 1 != 0) {
            for v in out {
                *v = mul(*v, m.gain, 16)
            }
        }
        for &(channel, speaker, c) in &m.mix {
            let from = self.speaker(self.own + channel)?;
            let c = mul(c, m.gain, 16);
            sound.pair(speaker, from, |v, x| *v = v.wrapping_sub(mul(*x, c, 15)))
        }
        Some(())
    }

    /// Names of the extensions in use.
    pub fn extensions(&self) -> (bool, bool) {
        (self.rear || self.more.is_some(), self.active > 0)
    }
}

impl Sound {
    fn differences(&mut self, h: &Header) {
        let swap = |a: &mut i32, b: &mut i32| {
            (*a, *b) = (a.wrapping_add(*b), a.wrapping_sub(*b));
        };
        if h.mode == 3 || h.differences[0] && h.mode > 0 {
            self.pair(L, R, swap)
        }
        if h.differences[1] && h.mode >= 8 {
            self.pair(LS, RS, swap)
        }
    }
}
impl More {
    fn speaker_masks(&self, b: &mut Bits, channels: usize) -> Option<[u32; CHANNELS]> {
        let mut masks = [0; CHANNELS];
        for m in &mut masks[..channels] {
            *m = b.get(self.width)? as u32;
            if *m & !self.core != 0 {
                return None;
            }
        }
        Some(masks)
    }

    pub(super) fn read(&mut self, b: &mut Bits, channels: usize) -> Option<()> {
        self.gain = 0;
        self.mask = (b.get(self.width - CS as usize)? as u32) << CS;
        if self.mask.count_ones() as usize != channels || self.mask & self.core != 0 {
            return None;
        }
        if !b.flag()? {
            return Some(());
        }
        let embedded = b.flag()?;
        // Steps of two decibels start at -60 dB.
        let gain = *UNMIX.get((b.get(6)? * 4).checked_sub(44)?)?;
        let masks = self.speaker_masks(b, channels)?;
        for (i, m) in masks[..channels].iter().enumerate() {
            for s in (0..32).filter(|s| m >> s & 1 != 0) {
                let code = b.get(7)?;
                let v = match code & 63 {
                    0 => 0,
                    n => *MIX.get(n * 4 - 3)?,
                };
                self.mix.push((i, s, if code >> 6 != 0 { v } else { -v }))
            }
        }
        if embedded {
            self.gain = gain
        }
        Some(())
    }
}
/// Pass over the block with a downmix, which nothing here asks for.
fn auxiliary(b: &mut Bits) -> Option<()> {
    let start = b.pos;
    let mut run = || {
        b.skip(6)?;
        b.align(32)?;
        (b.get(32)? == 0x9a1105a0).then_some(())?;
        if b.flag()? {
            b.skip(47)?
        }
        Some(())
    };
    let good = run();
    if good.is_none() {
        b.pos = start
    }
    good
}
/// An extension within the core begins with a mark and tells its size. The
/// search starts at the end because samples may look like a mark.
fn search(kind: usize, data: &[u8], size: usize, from: usize) -> Option<(usize, usize)> {
    let word = |i: usize| data.get(4 * i..4 * i + 4).map(|b| number(b) as usize);
    let end = size.min(data.len()) / 4;
    (from..end).rev().find_map(|i| {
        let next = word(i + 1)?;
        let left = size - 4 * i;
        let at = match (kind, word(i)?) {
            (0, 0x5a5a5a5a) => {
                let n = (next >> 22) + 1;
                let sane = n >= 96 && (n == left || n == left + 1) && next >> 15 & 0x7f == 8;
                sane.then_some(49)?
            }
            (2, 0x1d95f262) => {
                let n = (next >> 20) + 1;
                (n >= 96 && n == left).then_some(44)?
            }
            (6, 0x47004a03) => {
                let n = (next >> 26) + 1;
                let head = data.get(4 * i + 4..4 * i + n)?;
                (n >= 11 && crc(head) == 0).then_some(0)?
            }
            _ => return None,
        };
        Some((kind, 32 * i + at))
    })
}

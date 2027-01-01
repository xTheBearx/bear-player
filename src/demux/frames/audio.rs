//! Split self-contained sound frames and recover their timing and channel counts.
use super::*;
/// Duration in seconds of a sound packet of `n` bytes from its first bytes.
/// Codecs whose packets all have one length are left to the decoder.
pub fn length(t: &Track, b: &[u8]) -> Option<f64> {
    match t.codec {
        Codec::Opus => opus_length(b),
        Codec::Alac => {
            // Short packets tell their length in bits 23 to 54.
            let short = b.get(2)? & 16 != 0;
            let n = if short {
                (number(b.get(2..7)?) >> 1) as u32 as usize
            } else {
                number(alac::cookie(&t.private)?.get(..4)?) as usize
            };
            Some(n as f64 / t.rate.max(1) as f64)
        }
        Codec::Dts => {
            let i = dts::sync(b).filter(|i| i.rate > 0)?;
            Some(i.samples as f64 / i.rate as f64)
        }
        Codec::Flac => flac_length(b, t.rate),
        _ => None,
    }
}
/// Header and packet size of Opus in a transport stream, and the samples to
/// drop at the start.
fn opus(b: &[u8]) -> Option<(usize, usize, usize)> {
    if b.len() < 4 || b[0] != 0x7f || b[1] & 0xe0 != 0xe0 {
        return None;
    }
    let mut at = 2;
    let mut size = 0;
    loop {
        let v = *b.get(at)?;
        at += 1;
        size += v as usize;
        if v < 255 {
            break;
        }
    }
    let mut trim = 0;
    if b[1] & 16 != 0 {
        trim = number(b.get(at..at + 2)?) as usize & 0x1fff;
        at += 2
    }
    if b[1] & 8 != 0 {
        at += 2
    }
    if b[1] & 4 != 0 {
        at += 1 + *b.get(at)? as usize
    }
    (size > 0).then_some((at, size, trim))
}

fn mpeg_sound(b: &[u8]) -> Option<(usize, usize, usize)> {
    if let Some((rate, len, table)) = mp2::header(b) {
        return Some((rate, len, if table == 5 { 384 } else { 1152 }));
    }
    let (rate, len) = mp3::header(b)?;
    Some((rate, len, if rate >= 32000 { 1152 } else { 576 }))
}
/// Rate, bytes and samples of a self-contained sound frame.
pub fn sync(
    codec: &Codec,
    latm: &mut Option<aac::Latm>,
    b: &[u8],
) -> Option<(usize, usize, usize)> {
    match codec {
        Codec::Aac if aac::loas(b).is_some() => loas(b, latm),
        Codec::Opus => {
            let (head, size, _) = opus(b)?;
            let unit = opus::duration(b.get(head..)?)?;
            Some((48000, head + size, unit))
        }
        Codec::Aac => {
            let (i, _, _, len) = aac::header(b)?;
            Some((aac::RATES[i], len, 1024 * aac::blocks(b)))
        }

        Codec::Mpa => mpeg_sound(b),
        Codec::Dolby => {
            let (rate, len) = ac3::header(b)?;
            Some((rate, len, ac3::unit(b)?))
        }
        Codec::Dts => dts::sync(b).map(|i| (i.rate, i.size, i.samples)),
        _ => None,
    }
}
/// Splits joined sound data into frames while it passes by. Positions refer
/// to the joined stream.
#[derive(Clone)]
pub struct Splitter {
    codec: Codec,
    /// In a stream of constant rate only the first time counts.
    constant: bool,
    buffer: Vec<u8>,
    base: u64,
    marks: std::collections::VecDeque<(u64, f64, bool)>,
    packets: Vec<Packet>,
    format: Option<(usize, usize)>,
    channels: usize,
    latm: Option<aac::Latm>,
    /// Samples to drop at the start.
    trim: usize,
    broken: bool,
    /// Frames since the last gap.
    run: usize,
    /// Bytes that belong to no frame since the last one.
    stray: usize,
}
impl Splitter {
    pub fn new(codec: &Codec, constant: bool) -> Self {
        Self {
            codec: codec.clone(),
            constant,
            buffer: vec![],
            base: 0,
            marks: Default::default(),
            packets: vec![],
            format: None,
            channels: 0,
            latm: None,
            trim: 0,
            broken: false,
            run: 0,
            stray: 0,
        }
    }
    /// Applies to the first frame that starts in the data after it.
    pub fn mark(&mut self, time: f64, broken: bool) {
        let end = self.base + self.buffer.len() as u64;
        if broken {
            // What is left of a frame cannot be continued.
            self.split(true);
            self.buffer.clear();
            self.base = end;
            self.broken = true;
            self.run = 0
        }
        self.marks.push_back((end, time, broken))
    }
    pub fn push(&mut self, data: &[u8]) -> Option<()> {
        self.buffer.extend_from_slice(data);
        self.split(false);
        (self.packets.len() <= COUNT).then_some(())
    }
    fn split(&mut self, last: bool) {
        let mut at = 0;
        let look = if self.codec == Codec::Dts {
            dts::HEAD
        } else {
            8
        };
        while self.buffer.len().saturating_sub(at) >= if last { 8 } else { look } {
            let Some(n) = self.read_frame(at, look, last) else {
                break;
            };
            at += n;
        }
        let at = at.min(self.buffer.len());
        self.buffer.drain(..at);
        self.base += at as u64;
    }

    /// One byte after a failed sync, the frame size on success, or wait for more bytes.
    fn read_frame(&mut self, at: usize, look: usize, last: bool) -> Option<usize> {
        let b = &self.buffer[at..];
        let frame = sync(&self.codec, &mut self.latm, b).filter(|f| f.1 > 0);
        if let Some((_, n, _)) = frame
            && b.len() < n + look
            && !last
        {
            return None;
        }
        let frame = frame.filter(|&f| self.confirm(at, look, f));
        // Not every frame of DTS without a core describes the stream.
        let frame = frame.and_then(|f| match f.0 {
            0 => self.format.map(|(rate, unit)| (rate, f.1, unit)),
            _ => Some(f),
        });
        let Some((rate, size, unit)) = frame else {
            self.stray += usize::from(self.buffer[at] != 0);
            self.broken |= !self.padded() || self.stray > 8;
            return Some(1);
        };
        self.stray = 0;
        let b = &self.buffer[at..];
        if self.codec == Codec::Dts && !dts::cored(b) && b.get(size..).is_some_and(dts::cored) {
            self.broken = true;
            return Some(size);
        }
        let size = self.whole(b, (rate, size, unit), look, last)?;
        self.packet(at, (rate, size, unit));
        Some(size)
    }

    fn padded(&self) -> bool {
        matches!(self.codec, Codec::Dts | Codec::Dolby)
    }

    fn confirm(&mut self, at: usize, look: usize, f: (usize, usize, usize)) -> bool {
        let b = &self.buffer[at..];
        let padded = self.padded();
        let same = self.format == Some((f.0, f.2));
        let sure = self.run > 4 && same;
        let mut next = |at: usize| {
            b.get(at..)
                .is_none_or(|n| n.len() < look || sync(&self.codec, &mut self.latm, n).is_some())
        };
        // Extensions of DTS are aligned. Padding follows both kinds in
        // the place of samples.
        sure || next(f.1)
            || self.codec == Codec::Dts && next(f.1.next_multiple_of(4))
            || padded && b[f.1..f.1 + 8] == [0; 8]
    }

    fn dolby_frame(b: &[u8], mut size: usize, rate: usize, unit: usize) -> usize {
        let mut id = 0;
        while let Some(n) = b
            .get(size..size + 8)
            .and_then(|b| ac3::extension_size(b, id, rate, unit))
        {
            size += n;
            id += 1
        }

        size
    }
    fn whole(
        &self,
        b: &[u8],
        (rate, mut size, unit): (usize, usize, usize),
        look: usize,
        last: bool,
    ) -> Option<usize> {
        if self.codec == Codec::Dts {
            let core = size;
            size = dts::whole(b).unwrap_or(core);
            if last && b.len() < size {
                size = core
            } else if b.len() < size + look && !last {
                return None;
            }
        }
        if self.codec == Codec::Dolby {
            size = Self::dolby_frame(b, size, rate, unit);
            if b.len() < size + 8 && !last {
                return None;
            }
        }
        if b.len() < size {
            return None;
        }

        Some(size)
    }

    fn packet(&mut self, at: usize, (rate, size, unit): (usize, usize, usize)) {
        let b = &self.buffer[at..];
        if self.format.is_none() {
            self.channels = match self.latm {
                Some(l) => aac::speakers(l.channels),
                None => channels(&self.codec, b),
            };
            self.trim = opus(b)
                .filter(|_| self.codec == Codec::Opus)
                .map_or(0, |o| o.2)
        }
        self.format = Some((rate, unit));
        let start = self.base + at as u64;
        let mut p = Packet::new(start, size, f64::NAN);
        if self.codec == Codec::Opus {
            let (head, size, _) = opus(b).unwrap_or_default();
            p = Packet::new(start + head as u64, size, f64::NAN)
        }
        p.key = true;
        p.length = unit as f32 / rate as f32;
        p.broken = self.broken && !self.packets.is_empty();

        self.stamp(start, p);
    }
    fn stamp(&mut self, start: u64, mut p: Packet) {
        while let Some(&(pos, time, gap)) = self.marks.front()
            && pos <= start
        {
            if !self.constant || self.packets.is_empty() || gap || p.broken {
                p.time = time
            }
            p.broken |= gap;
            self.marks.pop_front();
        }
        self.broken = false;
        self.run += 1;
        self.packets.push(p);
    }
    /// Nothing follows.
    pub fn flush(&mut self) {
        self.split(true)
    }
    pub fn finish(mut self, t: &mut Track) -> Option<()> {
        self.split(true);
        let (rate, _) = self.format?;
        t.rate = rate;
        if t.codec != Codec::Opus {
            t.channels = self.channels
        }
        if self.trim > 0 {
            t.skip = self.trim as f64 / rate as f64
        }
        t.packets = self.packets;
        Some(())
    }
}
fn channels(codec: &Codec, b: &[u8]) -> usize {
    match codec {
        Codec::Dts => dts::about(b).map_or(0, |a| a.channels),
        Codec::Mpa if b[3] >> 6 == 3 => 1,
        Codec::Mpa => 2,
        Codec::Aac => match (b[2] & 1) << 2 | b[3] >> 6 {
            7 => 8,
            n => n as usize,
        },
        _ => dolby_channels(b),
    }
}
/// Frames of sound in the chunks of an AVI file.
pub fn sound(
    input: &mut Input,
    t: &mut Track,
    times: &[(f64, bool)],
    constant: bool,
) -> Option<()> {
    let joined = t.joined.take()?;
    let mut splitter = Splitter::new(&t.codec, constant);
    for (i, &(_, pos, size)) in joined.entries().iter().enumerate() {
        if i % 256 == 0 {
            index::active()?
        }
        let (time, broken) = times.get(i).copied().unwrap_or((f64::NAN, false));
        splitter.mark(time, broken);
        splitter.push(input.peek(pos, size as usize))?
    }
    if splitter.finish(t).is_none() {
        t.packets.clear()
    }
    t.joined = Some(joined);
    Some(())
}

fn opus_length(b: &[u8]) -> Option<f64> {
    let toc = *b.first()? as usize;
    let frame = match toc >> 3 {
        c @ 0..12 => [480, 960, 1920, 2880][c & 3],
        c @ 12..16 => 480 << (c & 1),
        c => 120 << (c & 3),
    };
    let n = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => *b.get(1)? as usize & 63,
    };
    Some((frame * n) as f64 / 48000.)
}
fn flac_length(b: &[u8], rate: usize) -> Option<f64> {
    let code = *b.get(2)? >> 4;
    // The coded number before the block size has variable length.
    let extra = b.get(4)?.leading_ones().max(1) as usize;
    let n = match code {
        1 => 192,
        2..=5 => 576 << (code - 2),
        6 => *b.get(4 + extra)? as usize + 1,
        7 => number(b.get(4 + extra..6 + extra)?) as usize + 1,
        8.. => 256 << (code - 8),
        _ => return None,
    };
    Some(n as f64 / rate.max(1) as f64)
}
fn loas(b: &[u8], latm: &mut Option<aac::Latm>) -> Option<(usize, usize, usize)> {
    let n = aac::loas(b)?;
    // Not every packet describes the stream.
    if let Some((l, _)) = b.get(..n).and_then(|b| aac::Latm::read(b, *latm)) {
        *latm = Some(l)
    }
    if latm.is_none() && b.len() < n {
        // The description may follow when all of it has been read.
        return Some((48000, n, 1024));
    }
    let l = (*latm)?;
    Some((aac::RATES[l.idx], n, 1024 * l.blocks))
}
fn dolby_channels(b: &[u8]) -> usize {
    // Mode and low frequency channel follow different fields.
    let (mode, low) = if b[5] >> 3 > 10 {
        (b[4] >> 1 & 7, b[4] & 1)
    } else {
        let mode = b[6] >> 5;
        let mut skip = 3;
        if mode & 1 != 0 && mode != 1 {
            skip += 2
        }
        if mode & 4 != 0 {
            skip += 2
        }
        if mode == 2 {
            skip += 2
        }
        (mode, b[6] >> (7 - skip) & 1)
    };
    [2, 1, 2, 3, 3, 4, 4, 5][mode as usize] + low as usize
}

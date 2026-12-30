//! Place audio packets on the movie clock and decode sample ranges.

use super::*;

impl Ear {
    pub(super) fn new(
        input: &mut Input,
        t: &Track,
        track: usize,
        open: bool,
    ) -> Option<(Self, usize)> {
        let some = t.packets.iter().take(8);
        let first: Vec<Vec<u8>> = some.filter_map(|p| t.data(input, p)).collect();
        let (mut decoder, rate) = Sound::new(t, &first)?;
        // Most codecs have packets of one length.
        let unit = first.iter().find_map(|b| {
            decoder.length(b).or_else(|| {
                let mut out = Pcm::default();
                decoder.packet(b, &mut out)?;
                Some(out.len()).filter(|&n| n > 0)
            })
        });
        decoder.reset();
        let unit = unit.unwrap_or(1024);
        let mut before = 0;
        let mut counts = vec![];
        for (i, p) in t.packets.iter().enumerate() {
            let length = (p.length as f64 * rate as f64).round() as usize;
            let n = match (&t.codec, &t.pcm) {
                (Codec::Vorbis, _) => {
                    let Sound::Vorbis(d) = &decoder else {
                        return None;
                    };
                    let now = d.block(p.first).unwrap_or(before);
                    let n = if before > 0 { (before + now) / 4 } else { 0 };
                    before = now;
                    n
                }
                (Codec::Pcm, Some(f)) => p.size as usize / f.stride.max(1) * f.unit,
                (Codec::Opus | Codec::Flac | Codec::Alac | Codec::DvSound, _) if length > 0 => {
                    length
                }
                (Codec::Mpa | Codec::Dolby | Codec::Dts, _) if t.joined.is_some() && length > 0 => {
                    length
                }
                // The end of the last packet may be padding.
                _ if i + 1 == t.packets.len() && length > 0 && !open => length.min(unit),
                _ => unit,
            };
            counts.push(n.min(1 << 20) as u32)
        }
        let ear = Self {
            track,
            decoder,
            starts: vec![],
            counts,
            cursor: 0,
            total: 0,
        };
        Some((ear, rate))
    }
    /// Give every packet its place on the time line.
    pub(super) fn place(&mut self, t: &Track, origin: f64, rate: usize) {
        // Rounded times and small gaps do not interrupt the sound.
        let slack = (rate as i64 * 60 / 1000).max(1);
        let mut pos = 0i64;
        // The first packet of some codecs only prepares the second one.
        let mut silent = true;
        for (i, p) in t.packets.iter().enumerate() {
            if p.time.is_finite() {
                let want = ((p.time - origin) * rate as f64).round() as i64;
                if silent {
                    pos = want
                } else if want - pos > slack || p.broken && want > pos {
                    pos = want
                }
            }
            self.starts.push(pos);
            pos += self.counts[i] as i64;
            silent &= self.counts[i] == 0
        }
        if t.end.is_finite() {
            pos = pos.min(((t.end - origin) * rate as f64).round() as i64)
        }
        self.total = pos.max(0) as usize
    }
    /// Decode a window that begins at `n` and ends with a packet.
    pub(super) fn load(
        &mut self,
        m: &mut Media,
        input: &mut Input,
        t: &Track,
        n: usize,
        count: usize,
    ) -> Option<()> {
        let n = n as i64;
        let end = n + count as i64;
        // Ends of packets never decrease, unlike those of empty ones.
        let first = self.starts.partition_point(|&s| s <= n);
        let first = (0..first)
            .rev()
            .take_while(|&i| self.starts[i] + self.counts[i] as i64 > n)
            .last()
            .unwrap_or(first);
        if first != self.cursor {
            let unit = self.counts.get(first).copied().unwrap_or(1024) as usize;
            let mut from = first.saturating_sub(self.decoder.preroll(unit));
            // Nothing before a gap helps.
            if let Some(gap) = (from + 1..=first)
                .rev()
                .find(|&i| t.packets.get(i).is_some_and(|p| p.broken))
            {
                from = gap
            }
            self.decoder.reset();
            self.cursor = from
        }
        m.samples.clear();
        m.origin = n as usize;
        let mut out = Pcm::default();
        while self.cursor < t.packets.len() {
            let i = self.cursor;
            let start = self.starts[i];
            if i >= first && start >= end {
                break;
            }
            let p = &t.packets[i];
            if p.broken {
                self.decoder.reset()
            }
            out.clear();
            let data = t.data(input, p);
            let done = data.and_then(|d| self.decoder.packet(&d, &mut out));
            self.cursor += 1;
            if done.is_none() {
                if !m.recovery {
                    self.cursor = usize::MAX;
                    return None;
                }
                m.recovered += u64::from(i >= first);
                out.clear();
                self.decoder.stumble()
            }
            if i < first {
                continue;
            }
            let count = self.counts[i] as usize;
            if out.len() < count && matches!(self.decoder, Sound::Vorbis(_)) {
                // Without its predecessor a block has no first half.
                let k = count - out.len();
                out.delay(k);
            }
            out.resize(count);
            let at = start - n;
            if at > m.samples.len() as i64 {
                m.samples.resize(at as usize)
            }
            let skip = (-at).clamp(0, count as i64) as usize;
            m.samples.append(&mut out.part(skip..count)?)
        }
        let left = self.total - n as usize;
        if m.samples.is_empty() {
            m.samples.resize(count)
        }
        m.samples.truncate(left);
        Some(())
    }
}

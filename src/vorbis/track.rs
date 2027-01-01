//! Index chained Vorbis streams and reconstruct packet ranges on demand.

use super::{Decoder, Media, Ogg, scan_ogg, silence};
use std::io::{Read, Seek, SeekFrom};

pub(crate) struct Track {
    // A chained file holds several logical streams, each with its own setup
    // and the index of its first packet.
    links: Vec<(usize, Decoder)>,
    offsets: Vec<(u64, usize)>,
    // Only packets straddling Ogg page boundaries need secondary ranges.
    splits: std::collections::BTreeMap<usize, Vec<(u64, usize)>>,
    ends: Vec<usize>,
    last: usize,
    base: usize,
    pub(crate) samples: usize,
    /// Granule position at the start, and the first packet after a gap.
    zero: Option<u64>,
    resumed: Option<usize>,
}
impl Track {
    fn new(decoder: Decoder) -> Self {
        Self {
            links: vec![(0, decoder)],
            offsets: vec![],
            splits: Default::default(),
            ends: vec![],
            last: 0,
            base: 0,
            samples: 0,
            zero: None,
            resumed: None,
        }
    }
    pub(crate) fn add(&mut self, offset: (u64, usize), first: u8) -> Option<()> {
        if self.offsets.len() >= 4_000_000 || offset.1 > 16 << 20 {
            return None;
        }
        let n = self.links.last()?.1.block(first)?;
        if self.last != 0 {
            self.samples += (self.last + n) / 4
        }
        self.ends.push(self.samples);
        self.last = n;
        self.offsets.push(offset);
        Some(())
    }
    /// Fill a gap with silence once a position after it is known.
    fn place(&mut self, granule: u64) {
        let have = (self.samples - self.base) as u64;
        let Some(zero) = self.zero else {
            self.zero = Some(granule.saturating_sub(have));
            return;
        };
        let missing = granule.saturating_sub(zero).saturating_sub(have) as usize;
        let Some(at) = self.resumed.take().filter(|_| missing > 0) else {
            return;
        };
        let start = self.ends[..at].last().copied().unwrap_or(0);
        let Some(steps) = silence(missing, start) else {
            return;
        };
        for end in &mut self.ends[at..] {
            *end += missing
        }
        self.samples += missing;
        let later = self.splits.split_off(&at);
        self.splits
            .extend(later.into_iter().map(|(k, v)| (k + steps.len(), v)));
        self.offsets.splice(at..at, steps.iter().map(|_| (0, 0)));
        self.ends.splice(at..at, steps);
    }
    // The final granule position of a complete stream trims its last packet.
    fn finish(&mut self, granule: Option<u64>) {
        let first = self.links.last().map_or(0, |l| l.0);
        if let Some(n) = granule.and_then(|n| usize::try_from(n).ok()) {
            self.samples = self.samples.min(self.base.saturating_add(n));
            for end in &mut self.ends[first..] {
                *end = self.samples.min(*end)
            }
        }
        self.base = self.samples;
        self.last = 0;
        self.zero = None;
        self.resumed = None;
    }
    pub(crate) fn load<R: Read + Seek>(
        &mut self,
        r: &mut R,
        m: &mut Media,
        start: usize,
        end: usize,
    ) -> Option<()> {
        if start >= end || end > self.samples {
            return None;
        }
        let i = self.ends.partition_point(|&x| x <= start).checked_sub(1)?;
        for link in &mut self.links {
            link.1.reset();
        }
        m.samples.clear();
        m.origin = start;
        self.packets(r, m, i, end)?;
        m.samples.remove_front(start - self.ends[i]);
        m.samples.truncate(end - start);
        (m.samples.len() == end - start).then_some(())
    }

    fn packets<R: Read + Seek>(
        &mut self,
        r: &mut R,
        m: &mut Media,
        i: usize,
        end: usize,
    ) -> Option<()> {
        let mut packet = vec![];
        for j in i..self.offsets.len() {
            crate::index::active()?;
            if self.offsets[j].1 == 0 {
                // Silence in place of missing packets.
                for link in &mut self.links {
                    link.1.reset()
                }
            } else {
                self.read(r, j, &mut packet)?;
                self.decode(j, &packet, m)?;
            }
            // Silence replaces a damaged packet and its missing overlap.
            m.samples.resize(self.ends[j] - self.ends[i]);
            if self.ends[j] >= end {
                break;
            }
        }
        Some(())
    }
    fn read<R: Read + Seek>(&self, r: &mut R, j: usize, packet: &mut Vec<u8>) -> Option<()> {
        packet.clear();
        for &(pos, n) in
            std::iter::once(&self.offsets[j]).chain(self.splits.get(&j).into_iter().flatten())
        {
            r.seek(SeekFrom::Start(pos)).ok()?;
            let p = packet.len();
            packet.resize(p + n, 0);
            r.read_exact(&mut packet[p..]).ok()?;
        }
        Some(())
    }
    fn decode(&mut self, j: usize, packet: &[u8], m: &mut Media) -> Option<()> {
        let k = self.links.partition_point(|l| l.0 <= j) - 1;
        if self.links[k].1.packet(packet, &mut m.samples).is_none() {
            if !m.recovery {
                return None;
            }
            m.recovered += 1;
        }
        Some(())
    }

    pub(crate) fn ogg<R: Read + Seek>(m: &mut Media, r: &mut R) -> Option<Self> {
        let mut chain = Chain::default();
        // Keep packets already indexed if a partial stream stops yielding events.
        scan_ogg(r, |event| chain.event(event, m));
        chain.track.filter(|t| t.samples > 0)
    }
}

#[derive(Default)]
struct Chain {
    ident: Vec<u8>,
    track: Option<Track>,
    scratch: Media,
}

impl Chain {
    fn event(&mut self, event: Ogg, m: &mut Media) -> Option<()> {
        match event {
            Ogg::Packet(0, packet, _) => {
                if !packet.starts_with(b"\x01vorbis") {
                    return None;
                }
                self.ident = packet.to_vec()
            }
            Ogg::Packet(1, packet, _) => {
                if !packet.starts_with(b"\x03vorbis") {
                    return None;
                }
            }
            Ogg::Packet(2, packet, _) => self.setup(packet, m)?,
            Ogg::Packet(_, packet, ranges) => self.audio(packet, ranges)?,
            rest => self.position(rest),
        }
        Some(())
    }
    fn setup(&mut self, packet: &[u8], m: &mut Media) -> Option<()> {
        match &mut self.track {
            None => self.track = Some(Track::new(Decoder::new(&self.ident, packet, m)?)),
            Some(t) => {
                let next = Decoder::new(&self.ident, packet, &mut self.scratch)?;
                if self.scratch.rate != m.rate {
                    return None;
                }
                t.links.push((t.offsets.len(), next));
            }
        }
        Some(())
    }
    fn audio(&mut self, packet: &[u8], ranges: &[(u64, usize)]) -> Option<()> {
        let t = self.track.as_mut()?;
        let Some(&first) = packet.first() else {
            return Some(());
        };
        let at = t.offsets.len();
        if t.add(*ranges.first()?, first).is_some() && ranges.len() > 1 {
            t.splits.insert(at, ranges[1..].to_vec());
        }
        Some(())
    }
    fn position(&mut self, event: Ogg) {
        if let Some(t) = &mut self.track {
            match event {
                Ogg::Gap => {
                    t.resumed = Some(t.offsets.len());
                    t.last = 0
                }
                Ogg::Position(n) => t.place(n),
                Ogg::End(granule) => t.finish(granule),
                Ogg::Packet(..) => {}
            }
        }
    }
}

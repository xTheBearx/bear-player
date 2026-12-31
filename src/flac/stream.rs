//! Read indexed FLAC files, including length discovery and seeking.

use super::*;

const LONGEST: u64 = 1 << 21;
impl Stream {
    pub fn open<R: Read + Seek>(r: &mut R) -> Option<Self> {
        let end = r.seek(SeekFrom::End(0)).ok()?;
        let head = read(r, 0, end, 10)?;
        let mut pos = crate::mp3::offset(&head)? as u64;
        if read(r, pos, end, 4)? != b"fLaC" {
            return None;
        }
        pos += 4;
        let (info, pos) = Self::metadata(r, pos, end)?;
        let mut s = Self {
            info,
            first: pos,
            end,
            count: 0,
            pos,
            sample: 0,
        };
        s.count = s.length(r)?;
        (s.count > 0).then_some(s)
    }
    fn metadata(r: &mut (impl Read + Seek), mut pos: u64, end: u64) -> Option<(Info, u64)> {
        let mut info: Option<Info> = None;
        loop {
            let key = be(&read(r, pos, end, 4)?, 0)?;
            let n = (key & 0xffffff) as u64;
            match key >> 24 & 127 {
                0 => info = Some(Info::new(&read(r, pos + 4, end, n)?)?),
                4 if n <= 1 << 20 => {
                    if let Some(i) = &mut info {
                        i.comment(&read(r, pos + 4, end, n)?)
                    }
                }
                _ => (),
            }
            pos += 4 + n;
            if key >> 31 != 0 {
                break;
            }
        }
        Some((info?, pos))
    }
    // The last complete frame decides, because the header may lack a length
    // and the file may be incomplete.
    fn length<R: Read + Seek>(&self, r: &mut R) -> Option<u64> {
        let mut scratch = Pcm::default();
        for size in [1 << 16, LONGEST] {
            let from = self.end.saturating_sub(size).max(self.first);
            let data = read(r, from, self.end, size)?;
            if let Some(n) = self.last_frame(&data, &mut scratch) {
                return Some(n);
            }
            if from == self.first {
                break;
            }
        }
        // Keep a large picture or unknown tag at the end from hiding it.
        (self.info.total > 0).then_some(self.info.total)
    }
    fn last_frame(&self, data: &[u8], scratch: &mut Pcm) -> Option<u64> {
        let mut at = data.len();
        while let Some(i) = data[..at].iter().rposition(|&b| b == 0xff) {
            at = i;
            if let Some(h) = self.info.header(&data[i..])
                && self.info.frame(&data[i..], scratch).is_some()
            {
                let n = h.start + h.count as u64;
                return Some(if self.info.total == 0 {
                    n
                } else {
                    n.min(self.info.total)
                });
            }
            scratch.clear();
        }
        None
    }
    // Bisect the file for the frame holding sample `n`.
    fn seek<R: Read + Seek>(&mut self, r: &mut R, n: u64) -> Option<()> {
        let (mut lo, mut hi) = (self.first, self.end);
        self.sample = 0;
        self.pos = lo;
        while hi - lo > 1 << 16 {
            crate::index::active()?;
            let mid = lo + (hi - lo) / 2;
            let found = self.probe(r, mid, hi)?;
            match found {
                Some((i, h)) if h.start <= n => {
                    lo = mid + i as u64;
                    self.pos = lo;
                    self.sample = h.start;
                    if h.start + h.count as u64 > n {
                        break;
                    }
                }
                _ => hi = mid,
            }
        }
        Some(())
    }
    fn probe(
        &self,
        r: &mut (impl Read + Seek),
        mid: u64,
        hi: u64,
    ) -> Option<Option<(usize, Header)>> {
        let mut size = 1 << 16;
        let found = loop {
            let data = read(r, mid, hi, size)?;
            let hit = self.info.find(&data, 0).filter(|(_, h)| {
                h.start >= self.sample && h.start < self.count.max(self.sample + 1)
            });
            if hit.is_some() || size >= LONGEST || mid + size >= hi {
                break hit;
            }
            size *= 4;
        };
        Some(found)
    }
    fn recover(&mut self, data: &[u8], m: &mut Media, n: u64) -> Option<bool> {
        m.samples.clear();
        // Replace what is missing up to the next good frame.
        let next = self.info.find(data, 1).filter(|v| v.1.start > self.sample);
        if !m.recovery || self.sample >= self.count {
            return None;
        }
        m.recovered += 1;
        let (skip, until) = match next {
            Some((i, h)) => (i as u64, h.start.min(self.count)),
            None => (data.len() as u64, self.count),
        };
        self.pos += skip;
        if n < until {
            let gap = (until - self.sample).min(1 << 16);
            let from = if n < self.sample + gap {
                self.sample
            } else {
                n
            };
            m.origin = from as usize;
            m.samples.resize((until - from).min(1 << 16) as usize);
            self.sample = until;
            return Some(true);
        }
        self.sample = until;
        Some(false)
    }
    fn accept(&mut self, m: &mut Media, n: u64, used: usize) -> Option<bool> {
        m.origin = self.sample as usize;
        self.pos += used as u64;
        self.sample += m.samples.len() as u64;
        if n < self.sample || self.sample >= self.count {
            m.samples
                .truncate(self.count.saturating_sub(m.origin as u64) as usize);
            return (!m.samples.is_empty()).then_some(true);
        }
        Some(false)
    }
    pub fn load<R: Read + Seek>(&mut self, r: &mut R, m: &mut Media, n: usize) -> Option<()> {
        let n = n as u64;
        m.rate = self.info.rate as u32;
        if n < self.sample || n - self.sample > 1 << 17 {
            self.seek(r, n)?
        }
        let mut size = 1 << 16;
        loop {
            crate::index::active()?;
            m.samples.clear();
            let data = read(r, self.pos, self.end, size)?;
            let Some(used) = self.info.frame(&data, &mut m.samples) else {
                if self.pos + size < self.end && size < LONGEST {
                    size *= 4;
                    continue;
                }
                if self.recover(&data, m, n)? {
                    return Some(());
                }
                continue;
            };
            if self.accept(m, n, used)? {
                return Some(());
            }
            size = 1 << 16;
        }
    }
}

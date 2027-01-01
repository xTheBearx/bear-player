//! Load speech packets, retain checkpoints and seek between groups.

use super::*;

fn parameters(fmt: &[u8], bytes: u64) -> Option<(u32, usize, usize)> {
    let rate = le(fmt, 4)? as u32;
    let stride = short(fmt, 12)?;
    // The Windows encoder also stores a format serial and preset
    // metadata here. Only the synthesis fields below select tools.
    let flags = le(fmt, 36)?;
    if short(fmt, 0)? != 10
        || short(fmt, 2)? != 1
        || short(fmt, 16)? != 46
        || fmt.len() < 64
        || !(8000..=22050).contains(&rate)
        || stride < 4
        || !bytes.is_multiple_of(stride as u64)
        || (flags >> 2) & 15 > 11
    {
        return None;
    }
    Some((rate, stride, flags))
}

impl Synth {
    fn new(flags: usize, rate: u32, order: usize) -> Self {
        Self {
            post: post::Post::new(flags, rate as usize),
            previous: std::array::from_fn(|i| PI * (i + 1) as f64 / (order + 1) as f64),
            order,
            second: flags & 8192 != 0,
            history: [0.; 16],
            frame_counter: 0,
            gains: [0.; 6],
            excitation: [0.; HISTORY],
            last_pitch: 0,
        }
    }
}

impl Track {
    pub(crate) fn new(
        fmt: &[u8],
        bytes: u64,
        r: &mut (impl Read + Seek),
        base: u64,
    ) -> Option<Self> {
        let (rate, stride, flags) = parameters(fmt, bytes)?;
        r.seek(SeekFrom::Start(base)).ok()?;
        let wide = flags & 4096 != 0;
        let order = if wide { 16 } else { 10 };

        let format = packet::Format::read(fmt, wide, rate as usize)?;
        let (groups, count) = packet::groups(r, &format, bytes, stride)?;
        let initial = Synth::new(flags, rate, order);
        Some(Self {
            groups,
            rate,
            alternate: flags & 16384 != 0,
            count,
            checkpoints: vec![initial],
            tail: None,
        })
    }
    pub(crate) fn count(&self) -> usize {
        self.count
    }
    pub(crate) fn load(&mut self, m: &mut Media, n: usize) -> Option<()> {
        if n >= self.count {
            return None;
        }
        let first = self.groups.partition_point(|g| g.start <= n) - 1;
        self.range(m, first, (first + 16).min(self.groups.len()))
    }
    pub(super) fn range(&mut self, m: &mut Media, first: usize, end: usize) -> Option<()> {
        let slot = (first / 64).min(self.checkpoints.len() - 1);
        let (start, mut state) = self
            .tail
            .as_ref()
            .filter(|(p, _)| (slot * 64..=first).contains(p))
            .cloned()
            .unwrap_or_else(|| (slot * 64, self.checkpoints[slot].clone()));
        m.samples.clear();
        m.origin = self.groups[first].start;
        m.rate = self.rate;
        for i in start..end {
            if i % 64 == 0 {
                crate::index::active()?
            }
            state.render(
                &self.groups[i],
                self.alternate,
                (i >= first).then_some(&mut m.samples),
            )?;
            if i + 1 == self.checkpoints.len() * 64 {
                self.checkpoints.push(state.clone())
            }
        }
        self.tail = Some((end, state));
        Some(())
    }
}

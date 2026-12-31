//! Open an indexed ASF video, schedule frames and align its audio.

use super::*;

impl Video {
    pub(super) fn new(
        path: &Path,
        mut p: Parser,
        mut audio: Option<(Reader, u64)>,
        start: Start,
    ) -> Option<Self> {
        let Start { origin, inside } = start;
        let heard = audio.as_ref().map(|a| a.0.first_ms);
        let seen = p.first_ms?;
        let origin = origin.unwrap_or(heard.map_or(seen, |t| t.min(seen)));
        if let Some((a, count)) = &mut audio {
            a.delay = silent_samples(a.first_ms, origin, a.rate)?;
            *count = count.checked_add(a.delay as u64)?;
        }
        let pictures = Pictures::new(&mut p, heard.filter(|_| !inside), origin)?;
        let input = BufReader::new(Elementary::open(path, p.track)?);
        let codec = pictures.codec.clone();
        Some(Self {
            pictures,
            input,
            audio,
            current: None,
            decoded_from: 0,
            codec,
            quick: None,
        })
    }
    pub(crate) fn count(&self) -> usize {
        self.pictures.offsets.len()
    }
    pub(crate) fn duration(&self, m: &Media) -> f64 {
        let known = self.pictures.timeline.duration(0, self.pictures.fps).max(
            self.audio
                .as_ref()
                .map_or(0., |a| a.1 as f64 / m.rate as f64),
        );
        self.quick.as_ref().map_or(known, |q| q.duration(known))
    }
    pub(crate) fn sample(&mut self, m: &mut Media, n: usize) -> Option<()> {
        if let Some((audio, count)) = &mut self.audio
            && (n as u64) < *count
            && (n < m.origin || n - m.origin >= m.samples.len())
        {
            if n < audio.delay {
                m.rate = audio.rate;
                m.origin = n;
                m.samples.clear();
                m.samples.resize(32768.min(audio.delay - n));
            } else {
                audio.load(m, n - audio.delay)?;
                m.origin = m.origin.checked_add(audio.delay)?;
            }
        }
        Some(())
    }
    pub(crate) fn load(&mut self, m: &mut Media, n: usize) -> Option<()> {
        let n = n.min(self.count() - 1);
        let target = *self.pictures.offsets.get(*self.pictures.display.get(n)?)?;
        if self.current == Some(target.source) {
            return Some(());
        }
        // The just-displayed B picture already required this anchor.
        // Present it directly without decoding the entire GOP again.
        if self.current.and_then(|i| self.pictures.offsets[i].future) == Some(target.source) {
            m.frames.clear();
            match &self.codec {
                Codec::Vc1(d) => d.present_reference(m)?,
                Codec::Wmv(..) => return None,
            }
            self.current = Some(target.source);
            return Some(());
        }
        if self.current.is_none() {
            self.sample(m, 0)?
        }
        let first = self.resume_from(target);
        self.decode_until(m, first, target)
    }
    fn resume_from(&mut self, target: Picture) -> usize {
        self.current
            .take()
            .filter(|&i| {
                self.decoded_from <= target.anchor && i >= target.anchor && i < target.source
            })
            .map_or_else(
                || {
                    self.decoded_from = target.anchor;
                    self.codec.reset();
                    target.anchor
                },
                |i| i + 1,
            )
    }
    fn decode_until(&mut self, m: &mut Media, first: usize, target: Picture) -> Option<()> {
        let mut data = Vec::new();
        for i in first..=target.source {
            index::active()?;
            let pic = self.pictures.offsets[i];
            if pic.source != i || (i != target.source && pic.future.is_some()) {
                continue;
            }
            let len = usize::try_from(pic.end - pic.start).ok()?;
            if len > 32 * 1024 * 1024 {
                return None;
            }
            self.input.seek(SeekFrom::Start(pic.start)).ok()?;
            data.resize(len, 0);
            self.input.read_exact(&mut data).ok()?;
            m.frames.clear();
            self.pictures.show(m, &data, &mut self.codec)?;
        }
        self.current = Some(target.source);
        Some(())
    }
}

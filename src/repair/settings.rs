// Choose matching track descriptions before collecting movie packets.
use super::*;
use guess::Video;

type VideoResult = Result<Option<Video>, String>;

impl Job<'_> {
    pub(super) fn settings(
        &mut self,
        codec: Option<&Codec>,
        samples: &[Sample],
        ranges: &[Range<u64>],
    ) -> Result<Source, String> {
        (self.report)("Looking for settings that fit…".into());
        if let Some(s) = self.index(codec, samples) {
            return Ok(s);
        }
        let sound = guess::sound(&mut self.input, codec, samples, ranges);
        index::active().ok_or(STOP)?;
        let video = codec.and_then(|c| guess::own(c, samples, &self.map));
        if let (Some(c), None) = (codec, &video) {
            return self.missing(c, samples, sound);
        }
        self.source(video, sound)
    }

    fn missing(
        &mut self,
        c: &Codec,
        samples: &[Sample],
        sound: Option<sound::Sound>,
    ) -> Result<Source, String> {
        let codec = Some(c);
        let hevc = *c == Codec::Hevc;
        let use_hints = hevc && self.depth.local(samples, &self.map);
        if !use_hints && let Some(s) = self.neighbour(codec, samples, &sound)? {
            return Ok(s);
        }
        let inferred = self.infer(c, samples)?;
        if inferred.is_none() && use_hints && self.depth.automatic() {
            let near = self.neighbour(codec, samples, &sound)?;
            return near.ok_or(NOTHING.into());
        }
        self.source(Some(inferred.ok_or(NOTHING)?), sound)
    }

    fn source(
        &mut self,
        video: Option<Video>,
        sound: Option<sound::Sound>,
    ) -> Result<Source, String> {
        index::active().ok_or(STOP)?;
        let found = guess::source(&mut self.input, video, sound, &self.map);
        found.ok_or(NOTHING.into())
    }

    fn infer(&mut self, c: &Codec, list: &[Sample]) -> VideoResult {
        let notes = &self.map.notes;
        let found = guess::video(c, list, notes, self.report);
        index::active().ok_or(STOP)?;
        let Some(mut video) = found else {
            return Ok(None);
        };
        if let Some(plan) = video.inferred.take() {
            (self.report)("Checking HEVC bit depth…".into());
            let track = video.track().ok_or(NOTHING)?;
            let sample = match list {
                [one] => Some(one),
                _ => list.iter().find(|s| s.fits(&track)),
            };
            if let Some(s) = sample.or_else(|| list.first()) {
                video.sets = self.depth.select(*plan, s, &self.map)?;
            }
        }
        Ok(Some(video))
    }

    fn neighbour(
        &self,
        codec: Option<&Codec>,
        samples: &[Sample],
        sound: &Option<sound::Sound>,
    ) -> Result<Option<Source>, String> {
        let mut backup = None;
        for path in near::list(self.path, near::MOVIES) {
            index::active().ok_or(STOP)?;
            let source = open(&path).and_then(|mut i| learn(&mut i));
            let Ok(mut s) = source else { continue };
            if !fits(&s, codec, samples, sound.is_some()) {
                continue;
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            s.origin = format!("using the settings of {name}");
            let own = s.parts.iter().find(|p| p.track.codec.audio());
            if guess::alike(own, sound.as_ref()) {
                return Ok(Some(s));
            }
            backup.get_or_insert(s);
        }
        if let Some(s) = &mut backup {
            s.parts.retain(|p| !p.track.codec.audio());
            s.parts.extend(sound.clone().map(|v| v.part()));
        }
        Ok(backup)
    }

    fn index(&mut self, c: Option<&Codec>, list: &[Sample]) -> Option<Source> {
        for &pos in &self.map.indexes {
            let n = be(self.input.get(pos, 4)?, 0)? as u64;
            let Some(data) = self.input.get(pos, n as usize) else {
                continue;
            };
            let reader = std::io::Cursor::new(data.to_vec());
            let mut alone = Input::new(Box::new(reader))?;
            let Ok(mut s) = learn(&mut alone) else {
                continue;
            };
            let part = s.parts.iter().find(|p| Some(&p.track.codec) == c);
            let fits = |s: &Sample| part.is_some_and(|p| s.fits(&p.track));
            if c.is_none() || list.iter().any(fits) {
                s.origin = "using the index in the file".into();
                return Some(s);
            }
        }
        None
    }
}

fn fits(s: &Source, c: Option<&Codec>, ss: &[Sample], audio: bool) -> bool {
    let video = s.parts.iter().find(|p| !p.track.codec.audio());
    let fits = |p: &Part| ss.iter().any(|s| s.fits(&p.track));
    match (c, video) {
        (Some(c), Some(p)) if p.track.codec == *c => fits(p),
        (None, None) => audio,
        _ => false,
    }
}

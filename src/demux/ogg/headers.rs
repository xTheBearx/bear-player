//! Interpret codec-specific header packets and OGM stream metadata.
use super::*;
/// Header packets joined as in Matroska.
fn join(heads: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![2];
    for h in &heads[..2] {
        out.extend(std::iter::repeat_n(255, h.len() / 255));
        out.push((h.len() % 255) as u8)
    }
    heads.iter().for_each(|h| out.extend_from_slice(h));
    out
}
impl State {
    /// Describe the track once its headers are complete.
    pub(super) fn describe(&mut self, layout: &mut Layout) -> Option<Track> {
        let first = &self.heads[0];
        if let Some(info) = theora::info(first) {
            self.comment(7, layout);
            let mut t = Track::new(Codec::Theora, "theora");
            t.private = join(&self.heads);
            t.size = info.size;
            t.fps = info.fps;
            self.rate = info.fps;
            self.kind = Kind::Theora(info.shift, info.early);
            return Some(t);
        }
        if first.starts_with(b"\x01vorbis") {
            return self.vorbis(layout);
        }
        if first.starts_with(b"OpusHead") {
            return self.opus(layout);
        }
        if first.starts_with(b"OVP80") && first.len() >= 26 {
            return self.vp8();
        }
        if first.starts_with(b"\x7fFLAC") {
            return self.flac(layout);
        }

        self.old_or_other(layout)
    }
    fn old_or_other(&mut self, layout: &mut Layout) -> Option<Track> {
        let first = &self.heads[0];
        if let Some(kind) = first.strip_prefix(&[1])
            && first.len() >= 53
            && ["video", "audio", "text"]
                .iter()
                .any(|k| kind.starts_with(k.as_bytes()))
        {
            self.comment(7, layout);
            layout.format = "OGM";
            return self.ogm();
        }
        Self::other(first)
    }
    fn other(first: &[u8]) -> Option<Track> {
        let (name, video) = match first {
            f if f.starts_with(b"BBCD\0") => ("Dirac", true),
            f if f.starts_with(b"Speex   ") => ("Speex", false),
            f if f.starts_with(b"\x80kate") => ("Kate subtitles", false),
            _ => return None,
        };
        let mut t = Track::new(Codec::Other(name.into()), name);
        t.size[0] = video as usize;
        t.channels = (name == "Speex") as usize;
        Some(t)
    }
    fn comment(&self, at: usize, layout: &mut Layout) {
        let mut tags = vec![];
        let body = self.heads.get(1).and_then(|h| h.get(at..));
        details::comment(body.unwrap_or_default(), &mut tags);
        for (k, v) in tags {
            layout.tag(&k, v)
        }
    }
    fn vorbis(&mut self, layout: &mut Layout) -> Option<Track> {
        let first = &self.heads[0];
        self.comment(7, layout);
        let mut t = Track::new(Codec::Vorbis, "vorbis");
        t.private = join(&self.heads);
        let (d, rate) = vorbis::Decoder::private(&t.private)?;
        t.rate = rate as usize;
        t.channels = first[11] as usize;
        self.rate = rate as f64;
        self.kind = Kind::Vorbis(std::sync::Arc::new(d));
        Some(t)
    }
    fn opus(&mut self, layout: &mut Layout) -> Option<Track> {
        let first = &self.heads[0];
        self.comment(8, layout);
        let mut t = Track::new(Codec::Opus, "opus");
        t.private = first.clone();
        (t.rate, t.channels) = (48000, *first.get(9)? as usize);
        self.rate = 48000.;
        if let Kind::Opus(n) = self.kind {
            t.skip = n as f64 / 48000.
        }
        Some(t)
    }
    fn vp8(&mut self) -> Option<Track> {
        let first = &self.heads[0];
        let get = |at: usize, n: usize| number(&first[at..at + n]) as usize;
        let mut t = Track::new(Codec::Vp8, "OVP80");
        t.size = [get(8, 2), get(10, 2)];
        t.fps = get(18, 4) as f64 / get(22, 4).max(1) as f64;
        self.rate = t.fps;
        Some(t)
    }
    fn flac(&mut self, layout: &mut Layout) -> Option<Track> {
        let first = &self.heads[0];
        self.comment(4, layout);
        let mut t = Track::new(Codec::Flac, "flac");
        t.private = first.get(17..51)?.to_vec();
        let info = flac::Info::new(&t.private)?;
        t.rate = info.rate;
        t.channels = (t.private[12] >> 1 & 7) as usize + 1;
        self.rate = info.rate as f64;
        Some(t)
    }
    fn ogm(&mut self) -> Option<Track> {
        let first = &self.heads[0];
        let kind = &first[1..];
        let long = |at: usize| {
            let b = first[at..at + 8].try_into().unwrap_or_default();
            u64::from_le_bytes(b) as f64
        };

        let per = long(25).max(1.);
        if kind.starts_with(b"video") {
            return self.video(long(17));
        }
        if kind.starts_with(b"text") {
            self.rate = 1e7 / long(17).max(1.);
            self.kind = Kind::Text;
            return Some(Track::new(Codec::Text, "text"));
        }
        self.audio(per)
    }
    fn video(&mut self, period: f64) -> Option<Track> {
        let first = &self.heads[0];
        let four = &first[9..13];
        let (w, h) = (le(first, 45)?, le(first, 49)?);
        let mut bitmap = vec![0; 40];
        bitmap[4..8].copy_from_slice(&(w as u32).to_le_bytes());
        bitmap[8..12].copy_from_slice(&(h as u32).to_le_bytes());
        bitmap[14] = first[41];
        bitmap[16..20].copy_from_slice(four);
        bitmap.extend_from_slice(&first[53..]);
        let (codec, private) = avi::picture(&bitmap)?;
        let mut t = Track::new(codec, String::from_utf8_lossy(four));
        t.private = private;
        t.bits = first[41] as usize;
        t.size = [w, h];
        t.fps = 1e7 / period.max(1.);
        self.rate = t.fps;
        self.kind = Kind::Old(true);
        Some(t)
    }
    fn audio(&mut self, per: f64) -> Option<Track> {
        let first = &self.heads[0];
        let four = &first[9..13]; // The type is written as hexadecimal digits.
        let tag = u16::from_str_radix(std::str::from_utf8(four).ok()?, 16).ok()?;
        let mut wave = tag.to_le_bytes().to_vec();
        wave.extend_from_slice(first.get(45..47)?);
        wave.extend_from_slice(&(per as u32).to_le_bytes());
        wave.extend_from_slice(first.get(49..53)?);
        wave.extend_from_slice(first.get(47..49)?);
        wave.extend_from_slice(&first[41..43]);
        let extra = first.get(56..).unwrap_or_default();
        wave.extend((extra.len() as u16).to_le_bytes());
        wave.extend_from_slice(extra);
        let (codec, private, pcm) = avi::sound(&wave)?;
        let mut t = Track::new(codec, String::from_utf8_lossy(four));
        (t.private, t.pcm) = (private, pcm);
        t.rate = per as usize;
        t.channels = short(first, 45)?;
        self.rate = per;
        self.kind = Kind::Old(false);
        Some(t)
    }
}

#[path = "movie_frag.rs"]
mod fragments;
// ISO BMFF timestamped AVC + AAC. Only the metadata and sample offsets
// remain resident. Audio and video have independent cursors and seek state.
use super::{
    containers::{atom, atoms},
    *,
};
use std::{
    fs::File,
    io::{Cursor, Read, Seek, SeekFrom},
    path::Path,
};
type Packet = (u64, usize);
fn read<R: Read + Seek>(r: &mut R, (pos, n): Packet) -> Option<Vec<u8>> {
    if n > 64 * 1024 * 1024 {
        return None;
    }
    r.seek(SeekFrom::Start(pos)).ok()?;
    let mut b = vec![0; n];
    r.read_exact(&mut b).ok()?;
    Some(b)
}
fn metadata<R: Read + Seek>(r: &mut R) -> Option<Vec<u8>> {
    let end = r.seek(SeekFrom::End(0)).ok()?;
    let mut pos = 0;
    while pos < end {
        crate::index::active()?;
        let b = read(r, (pos, 8))?;
        let mut len = be(&b, 0)? as u64;
        let mut header = 8;
        if len == 1 {
            len = u64::from_be_bytes(read(r, (pos + 8, 8))?.try_into().ok()?);
            header = 16
        }
        if len < header || len > end - pos {
            return None;
        }
        if &b[4..] == b"moov" {
            return read(r, (pos + header, (len - header) as usize));
        }
        pos += len
    }
    None
}
fn packets(t: &[u8]) -> Option<Vec<Packet>> {
    let (offsets, width) = if let Some(d) = atom(t, b"stco") {
        (d, 4)
    } else {
        (atom(t, b"co64")?, 8)
    };
    let sizes = atom(t, b"stsz")?;
    let map = atom(t, b"stsc")?;
    let fixed = be(sizes, 4)?;
    let count = be(sizes, 8)?;
    if count == 0 || count > 4_000_000 || be(map, 8)? != 1 {
        return None;
    }
    let mut run = 0;
    let mut result = vec![];
    for chunk in 1..=be(offsets, 4)? {
        crate::index::active()?;
        if run + 1 < be(map, 4)? && be(map, 20 + run * 12)? == chunk {
            run += 1
        }
        if be(map, 16 + run * 12)? != 1 {
            return None;
        }
        let off = 8 + (chunk - 1) * width;
        let mut pos = offsets
            .get(off..off + width)?
            .iter()
            .fold(0u64, |v, &x| v * 256 + x as u64);
        let n = be(map, 12 + run * 12)?;
        if n == 0 || n > count - result.len() {
            return None;
        }
        for i in 0..n {
            if i % 4096 == 0 {
                crate::index::active()?;
            }
            let size = if fixed == 0 {
                be(sizes, 12 + result.len() * 4)?
            } else {
                fixed
            };
            result.push((pos, size));
            pos = pos.checked_add(size as u64)?
        }
    }
    (result.len() == count).then_some(result)
}
fn descriptor(data: &[u8], tag: u8) -> Option<&[u8]> {
    if *data.first()? != tag {
        return None;
    }
    let mut len = 0;
    for i in 1..=4 {
        let v = *data.get(i)?;
        len = len * 128 + (v & 127) as usize;
        if v & 128 == 0 {
            return data.get(i + 1..i + 1 + len);
        }
    }
    None
}
#[derive(Default)]
pub(super) struct Movie {
    file: Option<File>,
    opus: Option<opus::Track>,
    vorbis: Option<vorbis::Track>,
    dolby: Option<Box<ac3::Decoder>>,
    tracks: usize,
    captions: Vec<Vec<text::Cue>>,
    languages: Vec<String>,
    fonts: Vec<Vec<u8>>,
    chapters: Vec<(f64, String)>,
    timed: Vec<(Vec<Packet>, Vec<f64>)>,
    audio: Vec<Packet>,
    video: Vec<Packet>,
    display: Vec<usize>,
    keys: Vec<usize>,
    size: usize,
    index: usize,
    channels: usize,
    trim: usize,
    priming: usize,
    samples: usize,
    raw_samples: usize,
    audio_offset: f64,
    shift: i64,
    unit: usize,
    timescale: usize,
    acursor: usize,
    vcursor: usize,
    shown: Option<usize>,
    group_start: usize,
    pending: std::collections::BTreeMap<
        usize,
        (Vec<u8>, Option<usize>, Option<std::sync::Arc<FrameInfo>>),
    >,
    audio_decoder: aac::Decoder,
    av1: Option<Box<av1::Decoder>>,
    vp9: Option<Box<vp9::Decoder>>,
    vp8: Option<Box<vp8::Decoder>>,
    hidden: Vec<(usize, Packet)>,
    video_decoder: avc::Decoder,
    hevc: Option<hevc::Decoder>,
    config: Vec<u8>,
    gap: Option<(usize, usize)>,
}
// Apple's gapless metadata expresses priming in output samples.
// Prefer the edit list when both forms of metadata are present.
fn priming(b: &[u8]) -> Option<usize> {
    let meta = atom(atom(b, b"udta")?, b"meta")?;
    for (_, tag) in atoms(atom(meta.get(4..)?, b"ilst")?).filter(|(k, _)| *k == b"----") {
        if atom(tag, b"name")?.get(4..)? == b"iTunSMPB" {
            let data = std::str::from_utf8(atom(tag, b"data")?.get(8..)?).ok()?;
            let n = usize::from_str_radix(data.split_whitespace().nth(1)?, 16).ok()?;
            return (n <= 16384).then_some(n);
        }
    }
    None
}
impl Movie {
    fn iso<R: Read + Seek>(m: &mut Media, r: &mut R, selected: usize) -> Option<Self> {
        let data = metadata(r)?;
        if atom(&data, b"mvex").is_some() {
            Self::fragments(m, r, selected)
        } else {
            Self::parse(m, &data, selected)
        }
    }
    fn parse(m: &mut Media, b: &[u8], selected: usize) -> Option<Self> {
        let mut a = Self {
            priming: priming(b).unwrap_or_default(),
            chapters: chapters::mp4(b).unwrap_or_default(),
            ..Self::default()
        };
        for (_, track) in atoms(b).filter(|(k, _)| *k == b"trak") {
            let mdia = atom(track, b"mdia")?;
            let t = atom(atom(mdia, b"minf")?, b"stbl")?;
            let (codec, f) = atoms(atom(t, b"stsd")?.get(8..)?).next()?;
            let times = atom(t, b"stts")?;
            match codec {
                b"avc1" | b"avc3" | b"hvc1" | b"hev1" | b"av01" if a.video.is_empty() => {
                    let mdhd = atom(mdia, b"mdhd")?;
                    let scale = be(mdhd, if *mdhd.first()? == 0 { 12 } else { 20 })?;
                    m.dimensions(
                        be(f, 24)? >> 16,
                        be(f, 24)? & 65535,
                        scale as f64 / be(times, 12)? as f64,
                    )?;
                    if let Some(c) = atom(f.get(78..)?, b"colr")
                        && c.len() >= 10
                        && matches!(&c[..4], b"nclx" | b"nclc")
                    {
                        let word = |i: usize| u16::from_be_bytes([c[i], c[i + 1]]) as usize;
                        m.signal = color::Signal {
                            primaries: word(4),
                            transfer: word(6),
                            matrix: word(8),
                            full: c.get(10).is_some_and(|v| v & 128 != 0),
                        };
                    }
                    a.visual_entry(m, codec, f)?;
                    a.video = packets(t)?;
                    (m.timeline, a.display) =
                        Timeline::mp4(times, atom(t, b"ctts"), a.video.len(), scale)?;
                    if let Some(sync) = atom(t, b"stss") {
                        for i in 0..be(sync, 4)? {
                            let k = be(sync, 8 + i * 4)?.checked_sub(1)?;
                            if k >= a.video.len() || a.keys.last().is_some_and(|&x| x >= k) {
                                return None;
                            }
                            a.keys.push(k)
                        }
                        if a.keys.first() != Some(&0) {
                            return None;
                        }
                    }
                }
                b"text" if !a.chapters.is_empty() => continue,
                b"tx3g" => {
                    let mdhd = atom(mdia, b"mdhd")?;
                    let scale = be(mdhd, if *mdhd.first()? == 0 { 12 } else { 20 })?;
                    if scale == 0 {
                        return None;
                    }
                    let packets = packets(t)?;
                    let mut edges = vec![0.];
                    for i in 0..be(times, 4)? {
                        let count = be(times, 8 + i * 8)?;
                        let delta = be(times, 12 + i * 8)? as f64 / scale as f64;
                        if count + edges.len() > packets.len() + 1 {
                            return None;
                        }
                        for _ in 0..count {
                            edges.push(edges.last()? + delta)
                        }
                    }
                    if edges.len() != packets.len() + 1 {
                        return None;
                    }
                    a.timed.push((packets, edges))
                }
                b"mp4a" => {
                    a.tracks += 1;
                    if a.tracks - 1 != selected {
                        continue;
                    }
                    let es = descriptor(atom(f.get(28..)?, b"esds")?.get(4..)?, 3)?;
                    if *es.get(2)? & 224 != 0 {
                        return None;
                    }
                    let dec = descriptor(es.get(3..)?, 4)?;
                    if !matches!(dec.first()?, 64 | 103) {
                        return None;
                    }
                    (a.index, a.channels) = aac::config(descriptor(dec.get(13..)?, 5)?)?;
                    m.rate = aac::RATES[a.index] as u32;
                    a.audio = packets(t)?;
                    let mdhd = atom(mdia, b"mdhd")?;
                    a.timescale = be(mdhd, if *mdhd.first()? == 0 { 12 } else { 20 })?;
                    if let Some(edit) = atom(track, b"edts").and_then(|b| atom(b, b"elst")) {
                        if *edit.first()? == 0 && be(edit, 4)? == 1 {
                            a.trim = be(edit, 12)?
                        }
                    }
                    let mut total = 0usize;
                    for i in 0..be(times, 4)? {
                        let n = be(times, i * 8 + 8)?;
                        let d = be(times, i * 8 + 12)?;
                        if d > 2048 {
                            return None;
                        }
                        total = total.checked_add(n * d)?
                    }
                    a.samples = total;
                    if a.samples == 0 {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        (!a.video.is_empty() || !a.audio.is_empty()).then_some(a)
    }
    fn setup<R: Read + Seek>(&mut self, m: &mut Media, r: &mut R) -> Option<()> {
        self.setup_tracks(m, r)?;
        self.raw_samples = self.samples;
        if self.samples > 0 && self.audio_offset != 0. {
            self.shift = (self.audio_offset * m.rate as f64).round() as i64;
            self.samples =
                usize::try_from((self.samples as i64).checked_add(self.shift)?.max(0)).ok()?;
        }
        Some(())
    }
    fn setup_tracks<R: Read + Seek>(&mut self, m: &mut Media, r: &mut R) -> Option<()> {
        for (packets, edges) in self.timed.drain(..) {
            let mut cues = vec![];
            let mut bytes = 0;
            for (i, packet) in packets.into_iter().enumerate() {
                bytes += packet.1;
                if bytes > 16 * 1024 * 1024 {
                    return None;
                }
                let data = read(r, packet)?;
                let n = u16::from_be_bytes(data.get(..2)?.try_into().ok()?) as usize;
                if n > 0 {
                    cues.push((
                        edges[i],
                        edges[i + 1],
                        String::from_utf8_lossy(data.get(2..2 + n)?).into_owned(),
                    ))
                }
            }
            self.captions.push(cues)
        }
        if self.dolby.is_some() {
            let first = read(r, *self.audio.first()?)?;
            m.rate = ac3::header(&first)?.0 as u32;
            self.unit = ac3::unit(&first)?;
            self.samples = self.unit * self.audio.len();
            return Some(());
        }
        if let Some(t) = &self.opus {
            self.samples = t.samples()?;
            m.rate = 48000;
            return Some(());
        }
        if let Some(t) = &self.vorbis {
            self.samples = t.samples;
            return Some(());
        }
        if self.audio.is_empty() {
            return Some(());
        }
        self.unit = aac::unit(&read(r, self.audio[0])?, self.index, self.channels)?;
        m.rate = aac::RATES[self.index] as u32 * (self.unit / 1024) as u32;
        if self.timescale != 0 {
            self.samples = self.samples.checked_mul(m.rate as usize)? / self.timescale;
            self.trim = if self.trim == 0 {
                self.priming
            } else {
                self.trim.checked_mul(m.rate as usize)? / self.timescale
            };
            self.samples = self
                .samples
                .min(self.audio.len() * self.unit)
                .checked_sub(self.trim)?;
        } else {
            self.samples = self.audio.len() * self.unit
        }
        (self.samples != 0).then_some(())
    }
    fn audio<R: Read + Seek>(
        &mut self,
        r: &mut R,
        m: &mut Media,
        start: usize,
        end: usize,
    ) -> Option<()> {
        if self.shift == 0 {
            return self.read_samples(r, m, start, end);
        }
        let raw = |n: usize| usize::try_from((n as i64).checked_sub(self.shift)?.max(0)).ok();
        let (a, b) = (raw(start)?, raw(end)?);
        let prefix = (end - start).checked_sub(b - a)?;
        if a < b {
            self.read_samples(r, m, a, b)?;
            // Dolby windows may start at an earlier sync frame.
            let discard = a.checked_sub(m.origin)?;
            if discard > m.samples.len() {
                return None;
            }
            m.samples.drain(..discard);
        } else {
            m.samples.clear()
        }
        if prefix > 0 {
            m.samples.resize(prefix + m.samples.len(), [0.; 2]);
            m.samples.rotate_right(prefix);
        }
        m.origin = start;
        Some(())
    }
    fn read_samples<R: Read + Seek>(
        &mut self,
        r: &mut R,
        m: &mut Media,
        start: usize,
        end: usize,
    ) -> Option<()> {
        if let Some(d) = &mut self.dolby {
            let first = start / self.unit;
            if first != self.acursor {
                self.acursor = first.saturating_sub(ac3::preroll(self.unit));
                *d = Default::default()
            }
            m.samples.clear();
            m.origin = first * self.unit;
            while self.acursor < end.div_ceil(self.unit) {
                let p = read(r, self.audio[self.acursor])?;
                if ac3::header(&p)?.0 != m.rate as usize || ac3::unit(&p)? != self.unit {
                    return None;
                }
                d.frame(&p, &mut m.samples)?;
                if self.acursor < first {
                    m.samples.clear()
                }
                self.acursor += 1;
            }
            return Some(());
        }
        if let Some(t) = &mut self.opus {
            return t.load(r, m, start, end);
        }
        if let Some(t) = &mut self.vorbis {
            return t.load(r, m, start, end);
        }
        // End streamed windows at an AAC packet boundary. A partial window
        // would otherwise force a decoder reset on each sequential refill.
        let end = if end < self.raw_samples {
            (end + self.trim)
                .div_ceil(self.unit)
                .saturating_mul(self.unit)
                .saturating_sub(self.trim)
                .min(self.raw_samples)
        } else {
            end
        };
        let first = (start + self.trim) / self.unit;
        if first != self.acursor {
            self.acursor = if self.unit == 2048 {
                0
            } else {
                first.saturating_sub(2)
            };
            self.audio_decoder = Default::default()
        }
        m.samples.clear();
        m.origin = start;
        while self.acursor < self.audio.len() && self.acursor * self.unit < end + self.trim {
            let mut tmp = vec![];
            let decoded = self.audio_decoder.packet(
                &read(r, self.audio[self.acursor])?,
                self.index,
                self.channels,
                &mut tmp,
            );
            if decoded.is_none() || tmp.len() != self.unit {
                if !m.recovery {
                    return None;
                }
                m.recovered += 1;
                tmp = vec![[0.; 2]; self.unit];
                self.audio_decoder = Default::default();
            }
            let p = self.acursor * self.unit;
            if self.acursor >= first {
                m.samples.extend_from_slice(
                    &tmp[(start + self.trim).saturating_sub(p)
                        ..(end + self.trim - p).min(self.unit)],
                )
            }
            self.acursor += 1;
        }
        Some(())
    }
    fn visual_entry(&mut self, m: &mut Media, codec: &[u8], entry: &[u8]) -> Option<()> {
        let extra = entry.get(78..)?;
        if codec == b"av01" {
            let config = atom(extra, b"av1C")?;
            if config.len() < 4 || config[0] != 0x81 {
                return None;
            }
            self.av1 = Some(Box::default());
            return Some(());
        }
        let hevc = matches!(codec, b"hvc1" | b"hev1");
        self.config = atom(extra, if hevc { b"hvcC" } else { b"avcC" })?.to_vec();
        self.configure(m, hevc)
    }
    fn configure(&mut self, m: &mut Media, hevc: bool) -> Option<()> {
        self.size = if hevc {
            self.hevc
                .insert(Default::default())
                .config(m, &self.config)?
        } else {
            self.video_decoder.config(m, &self.config)?
        };
        Some(())
    }
    pub(super) fn video<R: Read + Seek>(
        &mut self,
        r: &mut R,
        m: &mut Media,
        index: usize,
        retain: bool,
    ) -> Option<()> {
        if !retain && self.shown == Some(index) {
            return Some(());
        }
        if !retain {
            if let Some((v, order, info)) = self.pending.remove(&index) {
                m.info = info;
                m.first_field = order;
                m.frames = vec![v];
                self.shown = Some(index);
                return Some(());
            }
            let key = if self.keys.is_empty() {
                index
            } else {
                self.keys[self.keys.partition_point(|&x| x <= index) - 1]
            };
            if self.shown.is_some_and(|shown| index < shown) || key > self.vcursor {
                self.vcursor = key;
                self.group_start = key;
                self.pending.clear();
            }
            self.pending.retain(|&k, _| k >= index);
        }
        while self.vcursor < self.video.len() {
            if !retain {
                m.frames.clear()
            }
            let data = read(r, self.video[self.vcursor])?;
            m.capture_info = !retain;
            m.info = None;
            if let Some(dec) = &mut self.hevc {
                dec.packet(m, &data, self.size)?
            } else if let Some(dec) = self.av1.as_mut() {
                dec.packet(m, &data)?
            } else if self.vp8.is_some() || self.vp9.is_some() {
                let mut decode = |m: &mut Media, bytes: &[u8]| {
                    if let Some(d) = self.vp9.as_mut() {
                        d.packet(m, bytes)
                    } else {
                        self.vp8.as_mut()?.frame(m, bytes)
                    }
                };
                let start = self.hidden.partition_point(|(n, _)| *n < self.vcursor);
                for &(n, packet) in &self.hidden[start..] {
                    if n != self.vcursor {
                        break;
                    }
                    decode(m, &read(r, packet)?)?;
                }
                decode(m, &data)?;
            } else if self.size == 0 {
                let before = m.frames.len();
                let mut start = 0;
                for (i, bytes) in data.windows(3).enumerate() {
                    if bytes == [0, 0, 1] {
                        self.video_decoder.nal(m, &data[start..i])?;
                        start = i + 3
                    }
                }
                self.video_decoder.nal(m, &data[start..])?;
                if m.frames.len() != before + 1 {
                    return None;
                }
            } else {
                self.video_decoder.packet(m, &data, self.size)?
            }
            if let Some(info) = m.info.as_mut() {
                std::sync::Arc::make_mut(info).bytes = data.len()
            }
            let offset = self
                .hevc
                .as_ref()
                .map_or(self.video_decoder.poc / 2, |d| d.poc);
            if offset == 0 {
                self.group_start = self.vcursor
            }
            let display = if self.display.is_empty() {
                self.group_start + usize::try_from(offset).ok()?
            } else {
                self.display[self.vcursor]
            };
            self.vcursor += 1;
            if retain {
                return Some(());
            }
            if display == index {
                self.shown = Some(index);
                return Some(());
            }
            if display > index {
                if self.pending.len() >= 16 || (self.pending.len() + 1) * m.w * m.h * 3 > LIMIT {
                    return None;
                }
                self.pending
                    .insert(display, (m.frames.pop()?, m.first_field, m.info.take()));
            }
        }
        None
    }
    pub fn open(path: &Path, selected: usize) -> Option<Media> {
        let mut file = File::open(path).ok()?;
        let mut m = Media::default();
        let magic = read(&mut file, (0, 4))?;
        // Extended-size boxes start with the same four bytes as an Annex B prefix.
        let iso = matches!(
            &read(&mut file, (4, 4))?[..],
            b"ftyp" | b"moov" | b"free" | b"mdat" | b"wide" | b"skip"
        );
        let mut a = if magic == b"DKIF" {
            Self::ivf(&mut m, &mut file)?
        } else if magic == b"OggS" {
            let offset = 27 + read(&mut file, (26, 1))?[0] as u64;
            if read(&mut file, (offset, 8))? == b"OpusHead" {
                Self {
                    opus: Some(opus::Track::ogg(&mut file)?),
                    tracks: 1,
                    ..Self::default()
                }
            } else {
                let t = vorbis::Track::ogg(&mut m, &mut file)?;
                Self {
                    vorbis: Some(t),
                    tracks: 1,
                    ..Self::default()
                }
            }
        } else if !iso && (magic.starts_with(&[0, 0, 1]) || magic == [0, 0, 0, 1]) {
            Self::annex(&mut m, &mut file)?
        } else if magic == [26, 69, 223, 163] {
            Self::mkv(&mut m, &mut file, selected)?
        } else {
            Self::iso(&mut m, &mut file, selected)?
        };
        if selected >= a.tracks.max(1) {
            return None;
        }
        a.setup(&mut m, &mut file)?;
        if a.samples > 0 {
            a.audio(&mut file, &mut m, 0, a.samples.min(12288))?
        }
        if !a.video.is_empty() {
            a.video(&mut file, &mut m, 0, false)?
        }
        a.file = Some(file);
        m.movie = Some(Box::new(a));
        Some(m)
    }
    pub fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
        let mut r = Cursor::new(b);
        let mut a = if b.starts_with(b"OggS") {
            Self {
                opus: Some(opus::Track::ogg(&mut r)?),
                tracks: 1,
                ..Self::default()
            }
        } else if b.starts_with(b"DKIF") {
            Self::ivf(m, &mut r)?
        } else if b.starts_with(&[26, 69, 223, 163]) {
            Self::mkv(m, &mut r, 0)?
        } else {
            Self::iso(m, &mut r, 0)?
        };
        a.setup(m, &mut r)?;
        if a.samples > LIMIT / 8 {
            return None;
        }
        if a.samples > 0 {
            a.audio(&mut r, m, 0, a.samples)?
        }
        for i in 0..a.video.len() {
            a.video(&mut r, m, i, true)?
        }
        if a.hevc.is_some() && !a.display.is_empty() {
            let mut sorted = a
                .display
                .into_iter()
                .zip(std::mem::take(&mut m.frames))
                .collect::<Vec<_>>();
            sorted.sort_by_key(|x| x.0);
            m.frames = sorted.into_iter().map(|x| x.1).collect();
        }
        Some(())
    }
    pub(super) fn frame_count(&self) -> usize {
        self.video.len()
    }
    pub fn duration(&self, m: &Media) -> f64 {
        (self.samples as f64 / m.rate as f64).max(m.timeline.duration(self.video.len(), m.fps))
    }
    fn resilient_video(&mut self, file: &mut File, m: &mut Media, index: usize) -> Option<()> {
        if !m.recovery || self.config.is_empty() {
            return self.video(file, m, index, false);
        }
        if self.gap.is_some_and(|(a, b)| (a..b).contains(&index)) {
            m.info = None;
            m.frames = vec![vec![0; m.w * m.h * 3]];
            m.first_field = None;
            return Some(());
        }
        if self.video(file, m, index, false).is_some() {
            return Some(());
        }
        // A container sync flag alone does not guarantee a clean decoder
        // boundary. Verify that the first VCL NAL is an IDR picture.
        let mut next = None;
        for &k in &self.keys[self.keys.partition_point(|&k| k <= self.vcursor)..] {
            if self.display.get(k) != Some(&k) {
                continue;
            }
            let bytes = read(file, self.video[k])?;
            if is_idr(&bytes, self.size) {
                next = Some(k);
                break;
            }
        }
        let next = next?;
        self.video_decoder = Default::default();
        self.configure(m, self.hevc.is_some())?;
        self.pending.clear();
        self.shown = None;
        self.vcursor = next;
        self.group_start = next;
        m.recovered += 1;
        self.gap = Some((index, next));
        if index >= next {
            return self.video(file, m, index, false);
        }
        m.frames = vec![vec![0; m.w * m.h * 3]];
        m.first_field = None;
        Some(())
    }
    pub fn update(&mut self, m: &mut Media, n: usize, video: bool) -> Option<()> {
        if video && self.video.is_empty() {
            return None;
        }
        let mut file = self.file.take()?;
        let result = if video {
            self.resilient_video(&mut file, m, n.min(self.video.len() - 1))
        } else if n >= self.samples {
            Some(())
        } else {
            self.audio(&mut file, m, n, (n + 12288).min(self.samples))
        };
        self.file = Some(file);
        result
    }
}
impl Media {
    pub(super) fn movie_update(&mut self, n: usize, video: bool) -> Result<(), String> {
        let mut a = self.movie.take().unwrap();
        let ok = a.update(self, n, video);
        self.movie = Some(a);
        ok.ok_or_else(|| "Unsupported or damaged movie packet".into())
    }
}

// Matroska SimpleBlock index. Skip clusters' payloads after reading a
// bounded header, retaining only the offsets used by the playback cursors.
fn uint(b: &[u8]) -> Option<u64> {
    (b.len() <= 8).then(|| b.iter().fold(0, |n, &v| n * 256 + v as u64))
}
fn ebml<R: Read + Seek>(f: &mut R, p: &mut u64, end: u64) -> Option<(usize, u64, u64)> {
    let header = read(f, (*p, (end.checked_sub(*p)? as usize).min(16)))?;
    let mut s = header.as_slice();
    let id = containers::vint(&mut s, true)?;
    let len = containers::vint(&mut s, false)? as u64;
    let start = *p + (header.len() - s.len()) as u64;
    *p = start.checked_add(len)?;
    (*p <= end).then_some((id, start, *p))
}
impl Movie {
    fn mkv<R: Read + Seek>(m: &mut Media, f: &mut R, selected: usize) -> Option<Self> {
        use containers::{element, elements, vint};
        let end = f.seek(SeekFrom::End(0)).ok()?;
        let mut pos = 0;
        let mut movie = Self::default();
        let mut ignored = vec![];
        let mut text_tracks = vec![];
        let mut styles = vec![];
        let mut caption_bytes = 0;
        let mut scale = 0.001;
        let mut pts = vec![];
        let mut audio_start = None;
        let mut primed = false;
        let mut delay = 0.;
        let (mut video, mut audio) = (None, None);
        let (mut p, last) = loop {
            let (id, s, e) = ebml(f, &mut pos, end)?;
            if id == 0x18538067 {
                break (s, e);
            }
        };
        while p < last {
            let (id, mut begin, stop) = ebml(f, &mut p, last)?;
            if id == 0x1941a469 && stop - begin <= 16 * 1024 * 1024 {
                let data = read(f, (begin, (stop - begin) as usize))?;
                for (_, entry) in elements(&data).filter(|v| v.0 == 0x61a7).take(8) {
                    if let Some(font) = element(entry, 0x465c)
                        && font.len() <= 4 * 1024 * 1024
                        && movie.fonts.len() < 8
                        && (font.starts_with(&[0, 1, 0, 0]) || font.starts_with(b"OTTO"))
                    {
                        movie.fonts.push(font.to_vec());
                    }
                }
            } else if id == 0x1043a770 && stop - begin <= 4 * 1024 * 1024 {
                movie.chapters =
                    chapters::mkv(&read(f, (begin, (stop - begin) as usize))?).unwrap_or_default();
            } else if id == 0x1549a966 {
                if let Some(v) = element(&read(f, (begin, (stop - begin) as usize))?, 0x2ad7b1) {
                    scale = uint(v)? as f64 / 1e9
                }
            } else if id == 0x1654ae6b {
                let tracks = read(f, (begin, (stop - begin) as usize))?;
                for (_, track) in elements(&tracks).filter(|x| x.0 == 174) {
                    let num = |key| {
                        let bytes = element(track, key)?;
                        if bytes.len() > 8 {
                            return None;
                        }
                        Some(bytes.iter().fold(0usize, |v, &x| v * 256 + x as usize))
                    };
                    let id = num(215)?;
                    let private = element(track, 0x63a2);
                    match element(track, 0x86)? {
                        id_code @ (b"V_VP8" | b"V_VP9" | b"V_AV1") if video.is_none() => {
                            if id_code == b"V_AV1" {
                                movie.av1 = Some(Box::default())
                            } else if id_code == b"V_VP9" {
                                movie.vp9 = Some(Box::default())
                            } else {
                                movie.vp8 = Some(Box::default())
                            }
                            m.fps = 1e9 / num(0x23e383).unwrap_or(40000000) as f64;
                            video = Some(id)
                        }
                        b"V_MPEG4/ISO/AVC" | b"V_MPEGH/ISO/HEVC" if video.is_none() => {
                            if let Some(c) = element(track, 0xe0).and_then(|v| element(v, 0x55b0)) {
                                let value =
                                    |id| element(c, id).and_then(uint).unwrap_or(0) as usize;
                                m.signal = color::Signal {
                                    primaries: value(0x55bb),
                                    transfer: value(0x55ba),
                                    matrix: value(0x55b1),
                                    full: value(0x55b9) == 2,
                                };
                            }
                            movie.config = private?.to_vec();
                            movie.configure(m, element(track, 0x86)? == b"V_MPEGH/ISO/HEVC")?;
                            m.fps = 1e9 / num(0x23e383)? as f64;
                            video = Some(id)
                        }
                        b"S_TEXT/UTF8" | b"S_TEXT/ASS" | b"S_TEXT/SSA" => {
                            text_tracks.push((id, element(track, 0x86)? != b"S_TEXT/UTF8"));
                            movie.captions.push(vec![]);
                            let language = element(track, 0x22b59d)
                                .or_else(|| element(track, 0x22b59c))
                                .unwrap_or(b"eng");
                            movie.languages.push(
                                String::from_utf8_lossy(&language[..language.len().min(32)])
                                    .into_owned(),
                            );
                            styles.push(text::styles(
                                std::str::from_utf8(private.unwrap_or_default()).unwrap_or(""),
                            ));
                        }
                        b"A_OPUS" | b"A_VORBIS" | b"A_AC3" | b"A_EAC3" | b"A_AAC" => {
                            movie.tracks += 1;
                            if movie.tracks - 1 != selected {
                                ignored.push(id);
                                continue;
                            }
                            delay = num(0x56aa).unwrap_or(0) as f64 * 1e-9;
                            if matches!(element(track, 0x86)?, b"A_AC3" | b"A_EAC3") {
                                movie.dolby = Some(Default::default());
                                audio = Some(id);
                                continue;
                            }
                            if element(track, 0x86)? == b"A_OPUS" {
                                let header = private?;
                                movie.opus = Some(opus::Track::new(header)?);
                                // The Opus decoder already strips pre-skip at 48 kHz.
                                delay -= u16::from_le_bytes(header.get(10..12)?.try_into().ok()?)
                                    as f64
                                    / 48000.;
                                audio = Some(id);
                                continue;
                            }
                            if element(track, 0x86)? == b"A_VORBIS" {
                                movie.vorbis = Some(vorbis::Track::private(private?, m)?);
                                audio = Some(id);
                                continue;
                            }
                            (movie.index, movie.channels) = aac::config(private?)?;
                            m.rate = aac::RATES[movie.index] as u32;
                            audio = Some(id)
                        }
                        _ => return None,
                    }
                }
            } else if id == 0x1f43b675 {
                let mut clock = 0;
                while begin < stop {
                    crate::index::active()?;
                    let (id, s, e) = ebml(f, &mut begin, stop)?;
                    if id == 0xe7 {
                        clock = uint(&read(f, (s, (e - s) as usize))?)?;
                        continue;
                    }
                    let mut padding = 0;
                    let mut group_key = false;
                    let mut duration = None;
                    let (s, e) = if id == 0xa0 {
                        group_key = true;
                        let mut cur = s;
                        let mut block = None;

                        while cur < e {
                            let (key, start, last) = ebml(f, &mut cur, e)?;
                            match key {
                                0x75a2 if last - start <= 8 => {
                                    padding = uint(&read(f, (start, (last - start) as usize))?)?
                                }
                                0xfb => group_key = false,
                                0xa1 => block = Some((start, (last - start) as usize)),
                                0x9b => {
                                    duration =
                                        Some(uint(&read(f, (start, (last - start) as usize))?)?)
                                }
                                _ => (),
                            }
                        }
                        let (offset, n) = block?;
                        (offset, offset + n as u64)
                    } else if id == 0xa3 {
                        (s, e)
                    } else {
                        continue;
                    };
                    let h = read(f, (s, (e - s).min(11) as usize))?;
                    let mut b = h.as_slice();
                    let track = vint(&mut b, false)?;
                    if ignored.contains(&track) {
                        continue;
                    }
                    if text_tracks.iter().any(|x| x.0 == track) {
                        let packet = (s, (e - s) as usize);
                        caption_bytes += packet.1;
                        if caption_bytes > 16 * 1024 * 1024 {
                            return None;
                        }
                        let data = read(f, packet)?;
                        let mut b = data.as_slice();
                        let track = vint(&mut b, false)?;
                        let i = text_tracks.iter().position(|x| x.0 == track)?;
                        let start = (clock as f64
                            + i16::from_be_bytes(b.get(..2)?.try_into().ok()?) as f64)
                            * scale;
                        let mut value = std::str::from_utf8(b.get(3..)?).ok()?.to_owned();
                        if text_tracks[i].1 {
                            let mut fields = value.splitn(9, ',');
                            let name = fields.nth(2)?;
                            let style = styles[i].get(name).map(String::as_str).unwrap_or("");
                            value = format!("{style}{}", fields.nth(5)?.replace(r"\N", "\n"));
                        }
                        movie.captions[i].push((start, start + duration? as f64 * scale, value));
                        continue;
                    }
                    let flags = *b.get(2)?;
                    if flags & 6 != 0 {
                        return None;
                    }
                    let data = s + (h.len() - b.len() + 3) as u64;
                    if data > e {
                        return None;
                    }
                    let packet = (data, (e - data) as usize);
                    if movie.video.len() + movie.audio.len() >= 4_000_000 {
                        return None;
                    }
                    if video == Some(track) {
                        if movie.vp8.is_some() || movie.vp9.is_some() {
                            let tag = frame_tag(f, packet, *b.get(3)?, movie.vp9.is_some())?;
                            if tag & 16 == 0 {
                                if movie.hidden.len() >= 4000000 {
                                    return None;
                                }
                                movie.hidden.push((movie.video.len(), packet));
                                continue;
                            }
                            if tag & 1 == 0 {
                                movie.keys.push(movie.video.len())
                            }
                        } else if group_key || flags & 128 != 0 {
                            movie.keys.push(movie.video.len())
                        }
                        pts.push(
                            (clock as f64
                                + i16::from_be_bytes(b.get(..2)?.try_into().ok()?) as f64)
                                * scale,
                        );
                        movie.video.push(packet)
                    } else if audio == Some(track) {
                        // Vorbis starts producing samples with its second packet.
                        if (movie.vorbis.is_none() || primed) && audio_start.is_none() {
                            audio_start = Some(
                                (clock as f64
                                    + i16::from_be_bytes(b.get(..2)?.try_into().ok()?) as f64)
                                    * scale
                                    - delay,
                            );
                        }
                        primed = true;
                        if let Some(t) = &mut movie.opus {
                            if packet.1 > 65536 {
                                return None;
                            }
                            t.add(&read(f, packet)?, &[packet], padding as u64)?;
                        } else if let Some(t) = &mut movie.vorbis {
                            t.add(packet, *b.get(3)?)?
                        } else {
                            movie.audio.push(packet)
                        }
                    } else {
                        return None;
                    }
                }
            }
        }
        if !movie.video.is_empty() && movie.keys.first() != Some(&0) {
            return None;
        }
        if !pts.is_empty() {
            if let Some(start) = audio_start {
                movie.audio_offset = start - pts.iter().copied().reduce(f64::min)?;
                if !movie.audio_offset.is_finite() || movie.audio_offset.abs() > 86400. {
                    return None;
                }
            }
            (m.timeline, movie.display) = Timeline::ordered(pts, 1. / m.fps)?;
        }
        movie.samples = movie
            .vorbis
            .as_ref()
            .map_or(movie.audio.len() * 1024, |t| t.samples);
        if let Some(t) = &movie.opus {
            movie.samples = t.samples()?;
        }
        (!movie.video.is_empty() || movie.samples > 0).then_some(movie)
    }
}

// Scan Annex B byte-stream start codes across buffer boundaries. This path
// groups consecutive slices of a picture with constant parameter sets.
impl Movie {
    pub(super) fn annex<R: Read + Seek>(m: &mut Media, file: &mut R) -> Option<Self> {
        file.rewind().ok()?;
        let mut movie = Self::default();
        let mut buffer = vec![0; 65536];
        let (mut pos, mut zeros, mut starts) = (0u64, 0usize, Vec::new());
        loop {
            crate::index::active()?;
            let n = file.read(&mut buffer).ok()?;
            if n == 0 {
                break;
            }
            for &v in &buffer[..n] {
                if v == 1 && zeros >= 2 {
                    if starts.len() >= 4_000_000 {
                        return None;
                    }
                    starts.push((pos - zeros as u64, pos + 1));
                }
                zeros = if v == 0 { zeros + 1 } else { 0 };
                pos += 1
            }
        }
        starts.push((pos, pos));
        let mut params: [Option<Vec<u8>>; 2] = [None, None];
        let mut field = None;
        for pair in starts.windows(2) {
            crate::index::active()?;
            let start = pair[0].1;
            let size = (pair[1].0 - start) as usize;
            if size == 0 {
                continue;
            }
            let header = read(file, (start, 1))?[0];
            if header == 64 || header == 66 {
                movie.hevc.get_or_insert_with(Default::default);
            }
            if let Some(dec) = &mut movie.hevc {
                let ty = header >> 1;
                match ty {
                    33 | 34 => {
                        let data = read(file, (start, size))?;
                        let old = &mut params[(ty - 33) as usize];
                        if old.as_ref().is_some_and(|b| *b != data) {
                            return None;
                        }
                        dec.nal(m, &data)?;
                        *old = Some(data)
                    }
                    0..=31 => {
                        if size < 3 {
                            return None;
                        }
                        if read(file, (start + 2, 1))?[0] & 128 == 0 {
                            let packet = movie.video.last_mut()?;
                            packet.1 = usize::try_from(pair[1].0 - packet.0).ok()?;
                            continue;
                        }
                        if (16..=21).contains(&ty) {
                            movie.keys.push(movie.video.len())
                        }
                        movie.video.push((start, size))
                    }
                    _ => (),
                }
                continue;
            }
            let id = header & 31;
            match id {
                7 | 8 => {
                    let data = read(file, (start, size))?;
                    let old = &mut params[(id - 7) as usize];
                    if old.as_ref().is_some_and(|b| *b != data) {
                        return None;
                    }
                    movie.video_decoder.nal(m, &data)?;
                    *old = Some(data);
                }
                1 | 5 => {
                    if size < 2 {
                        return None;
                    }
                    // first_mb_in_slice is Exp-Golomb coded. Only zero starts with a one.
                    let prefix = read(file, (start + 1, (size - 1).min(12)))?;
                    let continuation = if prefix[0] & 128 == 0 {
                        true
                    } else {
                        let side = movie.video_decoder.field_header(&prefix)?;
                        if let Some(first) = field.take() {
                            if side != Some(1 - first) {
                                return None;
                            }
                            true
                        } else {
                            field = side;
                            false
                        }
                    };
                    if continuation {
                        let packet = movie.video.last_mut()?;
                        packet.1 = usize::try_from(pair[1].0 - packet.0).ok()?;
                        continue;
                    }
                    if id == 5 {
                        movie.keys.push(movie.video.len())
                    }
                    movie.video.push((start, size))
                }
                _ => (),
            }
        }
        (field.is_none() && movie.keys.first() == Some(&0)).then_some(movie)
    }
}

impl Media {
    pub fn audio_tracks(&self) -> usize {
        self.movie
            .as_ref()
            .map_or(0, |m| m.tracks)
            .max(usize::from(!self.samples.is_empty()))
    }
    pub fn languages(&self) -> &[String] {
        self.movie.as_ref().map_or(&[], |m| m.languages.as_slice())
    }
    pub fn take_fonts(&mut self) -> Vec<Vec<u8>> {
        self.movie
            .as_mut()
            .map_or_else(Vec::new, |m| std::mem::take(&mut m.fonts))
    }
    pub fn chapters(&self) -> &[(f64, String)] {
        if let Some(s) = &self.system {
            return &s.chapters;
        }
        self.movie.as_ref().map_or(&[], |m| m.chapters.as_slice())
    }
    pub fn subtitle_tracks(&self) -> &[Vec<text::Cue>] {
        self.movie.as_ref().map_or(&[], |m| m.captions.as_slice())
    }
    pub fn playback_track(path: &Path, index: usize) -> Result<Self, String> {
        if network::remote(path) {
            return network::open(path, index);
        }
        if index == 0 {
            Self::playback(path)
        } else {
            Movie::open(path, index).ok_or_else(|| "Could not open audio track".to_owned())
        }
    }
}

fn is_idr(mut b: &[u8], size: usize) -> bool {
    if !(1..=4).contains(&size) {
        return false;
    }
    while b.len() > size {
        let len = b[..size].iter().fold(0usize, |v, &x| v * 256 + x as usize);
        b = &b[size..];
        if len == 0 || len > b.len() || b[0] & 128 != 0 {
            return false;
        }
        match b[0] & 31 {
            5 => return true,
            1..=4 => return false,
            _ => b = &b[len..],
        }
    }
    false
}
#[test]
fn require_clean_idr() {
    assert!(is_idr(&[0, 1, 6, 0, 2, 0x65, 0], 2));
    assert!(!is_idr(&[1, 0x41, 1, 0x65], 1));
    assert!(!is_idr(&[2, 0x65], 1));
}

impl Movie {
    fn ivf<R: Read + Seek>(m: &mut Media, file: &mut R) -> Option<Self> {
        let end = file.seek(SeekFrom::End(0)).ok()?;
        let header = read(file, (0, 32))?;
        let nine = &header[8..12] == b"VP90";
        let av1 = &header[4..12] == b"\0\0 \0AV01";
        if !nine && !av1 && &header[4..12] != b"\0\0 \0VP80" {
            return None;
        }
        let fps = le(&header, 16)? as f64 / le(&header, 20)? as f64;
        if !(0.001..=1000.).contains(&fps) {
            return None;
        }
        m.fps = fps;
        let mut movie = Self {
            av1: av1.then(Box::default),
            vp8: (!nine && !av1).then(Box::default),
            vp9: nine.then(Box::default),
            ..Default::default()
        };
        let mut pos = 32;
        let mut pts = vec![];
        while pos < end {
            index::active()?;
            let h = read(file, (pos, 13))?;
            let n = le(&h, 0)?;
            if n < (if nine { 1 } else { 3 })
                || n > 64 << 20
                || movie.video.len() + movie.hidden.len() >= 4000000
            {
                return None;
            }
            let packet = (pos + 12, n);
            pos += 12 + n as u64;
            if pos > end {
                return None;
            }
            let tag = if av1 {
                // Temporal delimiter and metadata can precede a sequence header.
                let prefix = read(file, (packet.0, n.min(4096)))?;
                let mut data = &prefix[..];
                loop {
                    match data.first()? >> 3 {
                        1 => break 16,
                        2 | 5 | 15 => data = av1::Obu::parse(data)?.1,
                        3 | 6 => break 17,
                        _ => return None,
                    }
                }
            } else {
                frame_tag(file, packet, h[12], nine)?
            };
            if tag & 16 == 0 {
                movie.hidden.push((movie.video.len(), packet));
                continue;
            }
            if tag & 1 == 0 {
                movie.keys.push(movie.video.len())
            }
            movie.video.push(packet);
            pts.push(u64::from_le_bytes(h[4..12].try_into().ok()?) as f64 / fps)
        }
        if movie.keys.first() != Some(&0) {
            return None;
        }
        (m.timeline, movie.display) = Timeline::ordered(pts, 1. / fps)?;
        Some(movie)
    }
}

fn frame_tag<R: Read + Seek>(file: &mut R, (pos, n): Packet, v: u8, nine: bool) -> Option<u8> {
    if !nine {
        return Some(v);
    }
    let v = vp9::flags(v);
    if v & 8 != 0 {
        return Some(17);
    }
    let mut show = v & 2 != 0;
    if !show {
        let len = n.min(34);
        let tail = read(file, (pos + (n - len) as u64, len))?;
        let sizes = vp9::sizes(&tail, n)?;
        if sizes.len() > 1 {
            let offset = sizes[..sizes.len() - 1].iter().sum::<usize>();
            show = vp9::flags(read(file, (pos + offset as u64, 1))?[0]) & 10 != 0;
        }
    }
    Some(16 * show as u8 + ((v & 4) >> 2))
}

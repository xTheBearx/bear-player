use super::*;

// A lace describes up to 256 packets. Parse only its size fields, never the
// whole block. Xiph lengths may span more than one byte per packet.
fn lace<R: Read + Seek>(f: &mut R, mode: u8, start: u64, end: u64) -> Option<Vec<Packet>> {
    let mut input = std::io::BufReader::with_capacity(512, f);
    input.seek(SeekFrom::Start(start)).ok()?;
    let mut header = input.take((end.checked_sub(start)?).min(1024 * 1024));
    let mut pos = start;
    let mut byte = || {
        let mut b = [0];
        header.read_exact(&mut b).ok()?;
        pos += 1;
        Some(b[0])
    };
    let count = byte()? as usize + 1;
    if count < 2 {
        return None;
    }
    let mut sizes = Vec::with_capacity(count);
    match mode {
        2 => {
            for _ in 1..count {
                let mut size = 0;
                loop {
                    let n = byte()?;
                    size += n as usize;
                    if n != 255 {
                        break;
                    }
                }
                sizes.push(size);
            }
        }
        4 => {
            let len = usize::try_from(end - start - 1).ok()?;
            if !len.is_multiple_of(count) {
                return None;
            }
            sizes.resize(count - 1, len / count);
        }
        6 => {
            for i in 1..count {
                let mut buf = [0; 8];
                buf[0] = byte()?;
                let n = buf[0].leading_zeros() as usize + 1;
                for b in buf.get_mut(1..n)? {
                    *b = byte()?
                }
                let value = containers::vint(&mut &buf[..n], false)?;
                // All but the first size are signed differences from the last.
                sizes.push(if i == 1 {
                    value
                } else {
                    let bias = 1usize.checked_shl((7 * n - 1) as u32)? - 1;
                    sizes[i - 2].checked_add(value)?.checked_sub(bias)?
                });
            }
        }
        _ => return None,
    }
    let mut packets = Vec::with_capacity(count);
    for size in sizes {
        if size == 0 {
            return None;
        }
        packets.push((pos, size));
        pos = pos.checked_add(size as u64)?;
    }
    if pos >= end {
        return None;
    }
    packets.push((pos, usize::try_from(end - pos).ok()?));
    Some(packets)
}

pub(super) struct Pcm {
    bits: usize,
    channels: usize,
    tag: usize,
    big: bool,
    starts: Vec<usize>,
}
impl Pcm {
    fn new(m: &mut Media, codec: &[u8], track: &[u8]) -> Option<Self> {
        use containers::element;
        let audio = element(track, 0xe1)?;
        let rate = match element(audio, 0xb5).unwrap_or(&8000f32.to_be_bytes()) {
            b if b.len() == 4 => f32::from_be_bytes(b.try_into().ok()?) as usize,
            b if b.len() == 8 => f64::from_be_bytes(b.try_into().ok()?) as usize,
            _ => return None,
        };
        let channels = uint(element(audio, 0x9f).unwrap_or(&[1]))? as usize;
        let bits = uint(element(audio, 0x6264)?)? as usize;
        let tag = if codec == b"A_PCM/FLOAT/IEEE" { 3 } else { 1 };
        let big = codec == b"A_PCM/INT/BIG";
        m.pcm(&[], rate, channels, bits, tag, big)?;
        Some(Self {
            bits,
            channels,
            tag,
            big,
            starts: vec![0],
        })
    }
    fn stride(&self) -> usize {
        self.channels * (self.bits / 8)
    }
    pub(super) fn index(&mut self, packets: &[Packet]) -> Option<usize> {
        let mut samples = 0usize;
        for &(_, len) in packets {
            if !len.is_multiple_of(self.stride()) {
                return None;
            }
            samples = samples.checked_add(len / self.stride())?;
            self.starts.push(samples);
        }
        Some(samples)
    }
    pub(super) fn load<R: Read + Seek>(
        &self,
        r: &mut R,
        m: &mut Media,
        packets: &[Packet],
        mut start: usize,
        end: usize,
    ) -> Option<()> {
        m.samples.clear();
        m.origin = start;
        let mut i = self
            .starts
            .partition_point(|&x| x <= start)
            .checked_sub(1)?;
        while start < end {
            let offset = (start - self.starts[i]) * self.stride();
            let stop = end.min(*self.starts.get(i + 1)?);
            let bytes = read(
                r,
                (packets[i].0 + offset as u64, (stop - start) * self.stride()),
            )?;
            m.pcm(
                &bytes,
                m.rate as usize,
                self.channels,
                self.bits,
                self.tag,
                self.big,
            )?;
            start = stop;
            i += 1;
        }
        Some(())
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
    let width = s.first()?.leading_zeros() + 1;
    let len = containers::vint(&mut s, false)? as u64;
    let start = *p + (header.len() - s.len()) as u64;
    // Live muxers can leave Segment and Cluster lengths unknown.
    *p = if len == (1u64 << (7 * width)) - 1 && matches!(id, 0x18538067 | 0x1f43b675) {
        end
    } else {
        start.checked_add(len)?
    };
    (*p <= end).then_some((id, start, *p))
}
impl Movie {
    pub(super) fn mkv<R: Read + Seek>(m: &mut Media, f: &mut R, selected: usize) -> Option<Self> {
        use containers::{element, elements, vint};
        let end = f.seek(SeekFrom::End(0)).ok()?;
        let mut pos = 0;
        let mut movie = Self::default();
        let mut ignored = std::collections::HashSet::new();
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
        let mut packet_count = 0usize;
        while p < last {
            crate::index::active()?;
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
                    let fps = || 1e9 / num(0x23e383).unwrap_or(40000000) as f64;
                    match element(track, 0x86)? {
                        b"V_MJPEG" if video.is_none() => {
                            let v = element(track, 0xe0)?;
                            m.dimensions(
                                uint(element(v, 0xb0)?)? as usize,
                                uint(element(v, 0xba)?)? as usize,
                                fps(),
                            )?;
                            movie.mjpeg = true;
                            video = Some(id);
                        }
                        id_code @ (b"V_VP8" | b"V_VP9" | b"V_AV1") if video.is_none() => {
                            if id_code == b"V_AV1" {
                                movie.av1 = Some(Box::default())
                            } else if id_code == b"V_VP9" {
                                movie.vp9 = Some(Box::default())
                            } else {
                                movie.vp8 = Some(Box::default())
                            }
                            m.fps = fps();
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
                            m.fps = fps();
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
                        codec @ (b"A_OPUS" | b"A_VORBIS" | b"A_AC3" | b"A_EAC3" | b"A_AAC"
                        | b"A_PCM/INT/LIT" | b"A_PCM/INT/BIG" | b"A_PCM/FLOAT/IEEE") => {
                            movie.tracks += 1;
                            if movie.tracks - 1 != selected {
                                ignored.insert(id);
                                continue;
                            }
                            if codec.starts_with(b"A_PCM/") {
                                movie.pcm = Some(Pcm::new(m, codec, track)?);
                                audio = Some(id);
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
                        // Skip unsupported subtitle, alternate and metadata tracks.
                        codec
                            if codec.starts_with(b"S_")
                                || (codec.starts_with(b"A_") && codec != b"A_FLAC")
                                || video.is_some() && codec.starts_with(b"V_")
                                || matches!(num(0x83), Some(0x20 | 0x21)) =>
                        {
                            ignored.insert(id);
                        }
                        _ => return None,
                    }
                }
            } else if id == 0x1f43b675 {
                let mut clock = 0;
                while begin < stop {
                    crate::index::active()?;
                    let at = begin;
                    let (id, s, e) = ebml(f, &mut begin, stop)?;
                    if id == 0x1f43b675 {
                        // The next sibling terminates an unknown-size cluster.
                        p = at;
                        break;
                    }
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
                    if flags & 6 != 0 && audio != Some(track) {
                        return None;
                    }
                    let data = s + (h.len() - b.len() + 3) as u64;
                    if data > e {
                        return None;
                    }
                    let packet = (data, (e - data) as usize);
                    packet_count += 1;
                    if packet_count > 4_000_000 {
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
                        } else if movie.mjpeg || group_key || flags & 128 != 0 {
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
                        let laced;
                        let packets = if flags & 6 == 0 {
                            std::slice::from_ref(&packet)
                        } else {
                            laced = lace(f, flags & 6, data, e)?;
                            packet_count += laced.len() - 1;
                            if packet_count > 4_000_000 {
                                return None;
                            }
                            &laced[..]
                        };
                        for (i, &packet) in packets.iter().enumerate() {
                            if let Some(t) = &mut movie.opus {
                                if packet.1 > 65536 {
                                    return None;
                                }
                                let pad = if i + 1 == packets.len() { padding } else { 0 };
                                t.add(&read(f, packet)?, &[packet], pad)?;
                            } else if let Some(t) = &mut movie.vorbis {
                                if packet.1 == 0 {
                                    return None;
                                }
                                let first = if flags & 6 == 0 {
                                    *b.get(3)?
                                } else {
                                    read(f, (packet.0, 1))?[0]
                                };
                                t.add(packet, first)?
                            } else {
                                movie.audio.push(packet)
                            }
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

#[test]
fn lace_boundaries() {
    let split = |mode, data: &[u8]| lace(&mut Cursor::new(data), mode, 0, data.len() as u64);
    // 3, 2 and 1 byte packets, with the second encoded as a -1 delta.
    assert_eq!(
        split(6, &[2, 0x83, 0xbe, 1, 2, 3, 4, 5, 6]),
        Some(vec![(3, 3), (6, 2), (8, 1)])
    );
    assert_eq!(split(4, &[1, 1, 2, 3]), None);
    assert_eq!(split(2, &[1, 255]), None);
    assert_eq!(split(6, &[2, 0x81, 0xbd, 1, 2, 3]), None);
    assert_eq!(split(6, &[1, 0]), None);
}

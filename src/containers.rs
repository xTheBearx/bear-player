use super::*;
// Conformance checks compare decoder output before colour conversion.
static NATIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Store decoded planar samples in `Media::frames` instead of RGB pixels.
#[doc(hidden)]
pub fn native_pictures(on: bool) {
    NATIVE.store(on, std::sync::atomic::Ordering::Relaxed)
}
/// Whether pictures are delivered as decoded, whatever their size.
pub(crate) fn native() -> bool {
    NATIVE.load(std::sync::atomic::Ordering::Relaxed)
}
impl Media {
    pub(super) fn dimensions(&mut self, w: usize, h: usize, fps: f64) -> Option<()> {
        if w == 0
            || h == 0
            || w.max(h) > 16888
            || w * h > 1 << 26
            || !(0.001..=1000.).contains(&fps)
        {
            return None;
        }
        self.w = w;
        self.h = h;
        self.fps = fps;
        Some(())
    }
    pub(super) fn room(&self) -> Option<()> {
        ((self.frames.len() + 1) * self.w * self.h * 3 <= LIMIT).then_some(())
    }
    /// Queue one decoded planar picture for display.
    pub(super) fn picture(
        &mut self,
        data: &[u8],
        depth: usize,
        chroma: color::Chroma,
        signal: color::Signal,
    ) -> Option<()> {
        self.picture_sized(data, depth, chroma, signal, (self.w, self.h))
    }
    /// Queue a picture whose size may differ from the first one's.
    pub(super) fn picture_sized(
        &mut self,
        data: &[u8],
        depth: usize,
        chroma: color::Chroma,
        signal: color::Signal,
        (w, h): (usize, usize),
    ) -> Option<()> {
        self.room()?;
        if native() {
            self.frames.push(data.to_vec());
            return Some(());
        }
        let mut rgb = signal.convert(data, w, h, depth, chroma)?;
        if (w, h) != (self.w, self.h) {
            rgb = color::resize(&rgb, (w, h), (self.w, self.h))
        }
        self.frames.push(rgb);
        Some(())
    }
    /// Queue a picture whose size may differ from the size of the video, for
    /// streams that change their resolution.
    pub(super) fn sized_picture(
        &mut self,
        data: &[u8],
        (w, h): (usize, usize),
        depth: usize,
        chroma: color::Chroma,
        signal: color::Signal,
    ) -> Option<()> {
        let (width, height) = (self.w, self.h);
        if (w, h) == (width, height) || NATIVE.load(std::sync::atomic::Ordering::Relaxed) {
            return self.picture(data, depth, chroma, signal);
        }
        self.room()?;
        let rgb = signal.convert(data, w, h, depth, chroma)?;
        let mut out = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            let line = &rgb[y * h / height * w * 3..][..w * 3];
            for x in 0..width {
                out.extend_from_slice(&line[x * w / width * 3..][..3])
            }
        }
        self.frames.push(out);
        Some(())
    }
    pub(super) fn yuv(&mut self, b: &[u8], format: &[u8]) -> Option<usize> {
        use color::Chroma::*;
        let (chroma, depth) = match format {
            b"444" => (C444, 8),
            b"422" => (C422, 8),
            b"440" => (C440, 8),
            b"411" => (C411, 8),
            b"420" | b"420jpeg" | b"420mpeg2" | b"420paldv" => (C420, 8),
            b"mono" => (Mono, 8),
            _ => {
                let text = std::str::from_utf8(format).ok()?;
                if let Some(depth) = text.strip_prefix("mono") {
                    (Mono, depth.parse().ok()?)
                } else {
                    let (base, depth) = text.split_once('p')?;
                    let chroma = match base {
                        "420" => C420,
                        "422" => C422,
                        "444" => C444,
                        _ => return None,
                    };
                    (chroma, depth.parse().ok()?)
                }
            }
        };
        if !(8..=16).contains(&depth) {
            return None;
        }
        let len = chroma.samples(self.w, self.h) * if depth == 8 { 1 } else { 2 };
        self.picture(b.get(..len)?, depth, chroma, self.signal)?;
        Some(len)
    }
    pub(super) fn y4m(&mut self, b: &[u8]) -> Option<()> {
        fn line(b: &[u8]) -> Option<(&str, &[u8])> {
            let n = b.iter().take(4096).position(|&x| x == 10)?;
            Some((std::str::from_utf8(&b[..n]).ok()?, &b[n + 1..]))
        }
        let (header, mut rest) = line(b)?;
        let mut fields = header.split_ascii_whitespace();
        if fields.next()? != "YUV4MPEG2" {
            return None;
        }
        let field = |key: char| fields.clone().find_map(|s| s.strip_prefix(key));
        let (a, d) = field('F').unwrap_or("25:1").split_once(':')?;
        self.dimensions(
            field('W')?.parse().ok()?,
            field('H')?.parse().ok()?,
            a.parse::<f64>().ok()? / d.parse::<f64>().ok()?,
        )?;
        self.first_field = match field('I') {
            Some("t") => Some(0),
            Some("b") => Some(1),
            _ => None,
        };
        self.signal.full = fields.clone().any(|s| s == "XCOLORRANGE=FULL");
        let color = field('C').unwrap_or("420");
        while !rest.is_empty() {
            let (tag, data) = line(rest)?;
            if tag.split_whitespace().next()? != "FRAME" {
                return None;
            }
            rest = &data[self.yuv(data, color.as_bytes())?..]
        }
        Some(())
    }
    pub(super) fn avi(&mut self, b: &[u8]) -> Option<()> {
        let mut streams = vec![];
        for (k, s) in chunks(b, false).filter(|(k, _)| *k == b"LIST") {
            let _ = k;
            match s.get(..4)? {
                b"hdrl" => {
                    for (_, l) in chunks(&s[4..], false)
                        .filter(|(k, v)| *k == b"LIST" && v.starts_with(b"strl"))
                    {
                        let find = |name: &[u8]| {
                            chunks(&l[4..], false)
                                .find(|(k, _)| *k == name)
                                .map(|(_, d)| d)
                        };
                        let hdr = find(b"strh")?;
                        let f = find(b"strf")?;
                        let video = match hdr.get(..4)? {
                            b"vids" => {
                                self.dimensions(
                                    le(f, 4)?,
                                    le(f, 8)?,
                                    le(hdr, 24)? as f64 / le(hdr, 20)? as f64,
                                )?;
                                true
                            }
                            b"auds" => false,
                            _ => return None,
                        };
                        if streams.iter().any(|(v, _)| *v == video) {
                            return None;
                        }
                        streams.push((video, f))
                    }
                }
                b"movi" => {
                    for (id, d) in chunks(&s[4..], false) {
                        if id == b"JUNK" || d.is_empty() {
                            continue;
                        }
                        let index = std::str::from_utf8(&id[..2]).ok()?.parse::<usize>().ok()?;
                        let &(video, f) = streams.get(index)?;
                        if video {
                            match f.get(16..20)? {
                                b"MJPG" | b"JPEG" => {
                                    self.room()?;
                                    self.frames.push(jpeg::decode(d, self.w, self.h)?);
                                }
                                b"I420" | b"IYUV" => {
                                    self.yuv(d, b"420")?;
                                }
                                [0, 0, 0, 0] if matches!(short(f, 14)?, 24 | 32) => {
                                    self.room()?;
                                    let px = short(f, 14)? / 8;
                                    let stride = (self.w * px).next_multiple_of(4);
                                    let mut rgb = Vec::with_capacity(self.w * self.h * 3);
                                    for row in d.get(..stride * self.h)?.chunks_exact(stride).rev()
                                    {
                                        for p in row[..self.w * px].chunks_exact(px) {
                                            rgb.extend([p[2], p[1], p[0]])
                                        }
                                    }
                                    self.frames.push(rgb)
                                }
                                _ => return None,
                            }
                        } else {
                            self.wave(f, d)?
                        }
                    }
                }
                _ => (),
            }
        }
        Some(())
    }
    // Constant-rate, non-fragmented files. Respect chunk offsets instead of guessing mdat layout.
    pub(super) fn mov(&mut self, b: &[u8]) -> Option<()> {
        let moov = atom(b, b"moov")?;
        for (_, track) in atoms(moov).filter(|(k, _)| *k == b"trak") {
            let mdia = atom(track, b"mdia")?;
            self.mov_track(b, mdia)?;
        }
        Some(())
    }
    fn mov_track(&mut self, b: &[u8], mdia: &[u8]) -> Option<()> {
        let kind = atom(mdia, b"hdlr")?.get(8..12)?;
        if !matches!(kind, b"vide" | b"soun") {
            return None;
        }
        let table = atom(atom(mdia, b"minf")?, b"stbl")?;
        let (codec, f) = atoms(atom(table, b"stsd")?.get(8..)?).next()?;
        let offsets = atom(table, b"stco")?;
        let sizes = atom(table, b"stsz")?;
        let map = atom(table, b"stsc")?;
        let fixed = be(sizes, 4)?;
        let count = be(sizes, 8)?;
        let (mut run, mut index) = (0, 0);
        let mut bytes = vec![];
        for chunk in 1..=be(offsets, 4)? {
            if run + 1 < be(map, 4)? && be(map, 20 + 12 * run)? == chunk {
                run += 1
            }
            let offset = be(offsets, 4 + chunk * 4)?;
            let n = be(map, 12 + run * 12)?;
            if index + n > count {
                return None;
            }
            let length = if fixed != 0 {
                fixed.checked_mul(n)?
            } else {
                if index + n > sizes.len() / 4 {
                    return None;
                }
                let mut len = 0;
                for i in index..index + n {
                    len += be(sizes, 12 + i * 4)?
                }
                len
            };
            if length == 0 || length > LIMIT - bytes.len() {
                return None;
            }
            bytes.extend_from_slice(b.get(offset..offset + length)?);
            index += n
        }
        if count != index {
            return None;
        }
        if kind == b"vide" {
            if !self.frames.is_empty() || !matches!(codec, b"jpeg" | b"mjpa" | b"mp4v" | b"mjpg") {
                return None;
            }
            let times = atom(table, b"stts")?;
            if be(times, 4)? != 1 {
                return None;
            }
            let mdhd = atom(mdia, b"mdhd")?;
            let scale = be(mdhd, if *mdhd.first()? == 0 { 12 } else { 20 })?;
            self.dimensions(
                be(f, 24)? >> 16,
                be(f, 24)? & 65535,
                scale as f64 / be(times, 12)? as f64,
            )?;
            let mut pos = 0;
            for i in 0..count {
                let n = if fixed == 0 {
                    be(sizes, 12 + 4 * i)?
                } else {
                    fixed
                };
                self.room()?;
                self.frames
                    .push(jpeg::decode(bytes.get(pos..pos + n)?, self.w, self.h)?);
                pos += n;
            }
            return Some(());
        }
        if !self.samples.is_empty() {
            return None;
        }
        if codec == b"fLaC" {
            return flac::frames(self, atom(f.get(28..)?, b"dfLa")?.get(8..)?, &bytes);
        }
        let (tag, bits, big) = match codec {
            b"sowt" => (1, 16, false),
            b"twos" => (1, 16, true),
            b"raw " => (1, 8, false),
            b"ulaw" => (7, 8, true),
            b"alaw" => (6, 8, true),
            _ => return None,
        };
        self.pcm(&bytes, be(f, 24)? >> 16, be(f, 16)? >> 16, bits, tag, big)
    }
    pub(super) fn matroska(&mut self, b: &[u8]) -> Option<()> {
        let seg = element(b, 0x18538067)?;
        let tracks = element(seg, 0x1654ae6b)?;
        fn number(b: &[u8]) -> Option<usize> {
            if b.len() > 8 {
                return None;
            }
            Some(b.iter().fold(0, |a, &x| a * 256 + x as usize))
        }
        let mut avc = avc::Decoder::default();
        let mut size = None;
        let mut aac = aac::Decoder::default();
        let mut cfg = None;
        let (mut atr, mut vtr) = (None, None);
        for (_, t) in elements(tracks).filter(|(k, _)| *k == 174) {
            let id = number(element(t, 215)?)?;
            if matches!(element(t, 0x86)?, b"V_MJPEG" | b"V_MPEG4/ISO/AVC") && vtr.is_none() {
                if element(t, 0x86)? != b"V_MJPEG" {
                    size = Some(avc.config(self, element(t, 0x63a2)?)?)
                }
                let v = element(t, 224)?;
                self.dimensions(
                    number(element(v, 176)?)?,
                    number(element(v, 186)?)?,
                    1e9 / number(element(t, 0x23e383)?)? as f64,
                )?;
                vtr = Some(id);
            } else if element(t, 0x86)?.starts_with(b"A_") && atr.is_none() {
                if element(t, 0x86)? == b"A_AAC" {
                    let (idx, nc) = aac::config(element(t, 0x63a2)?)?;
                    self.rate = aac::RATES[idx] as u32;
                    cfg = Some((idx, nc))
                }
                atr = Some((id, t))
            } else {
                return None;
            }
        }
        let mut packets = vec![];
        let scale = element(seg, 0x1549a966)
            .and_then(|b| element(b, 0x2ad7b1))
            .and_then(number)
            .unwrap_or(1_000_000) as f64
            / 1e9;
        let mut pts = vec![];
        for (_, cluster) in elements(seg).filter(|(id, _)| *id == 0x1f43b675) {
            let clock = number(element(cluster, 0xe7)?)? as f64;
            for (id, d) in elements(cluster) {
                let mut block = match id {
                    0xa3 => d,
                    0xa0 => element(d, 0xa1)?,
                    _ => continue,
                };
                let id = vint(&mut block, false)?;
                if block.get(2)? & 6 != 0 {
                    return None;
                }
                if vtr == Some(id) {
                    pts.push(
                        (clock + i16::from_be_bytes(block.get(..2)?.try_into().ok()?) as f64)
                            * scale,
                    );
                    self.room()?;
                    if let Some(n) = size {
                        avc.packet(self, &block[3..], n)?
                    } else {
                        self.frames.push(jpeg::decode(&block[3..], self.w, self.h)?)
                    }
                } else if atr.map(|v| v.0) == Some(id) {
                    if let Some((idx, nc)) = cfg {
                        aac.packet(&block[3..], idx, nc, &mut self.samples)?
                    } else {
                        packets.extend_from_slice(&block[3..])
                    }
                } else {
                    return None;
                }
            }
        }
        avc.arrange(self);
        if !pts.is_empty() {
            self.timeline = Timeline::ordered(pts, 1. / self.fps)?.0;
        }
        if aac.enhanced {
            self.rate *= 2
        }
        if cfg.is_some() {
            return Some(());
        }
        let Some((_, tr)) = atr else { return Some(()) };
        let codec = element(tr, 0x86)?;
        if codec == b"A_FLAC" {
            return flac::frames(self, element(tr, 0x63a2)?.get(8..)?, &packets);
        }
        let audio = element(tr, 0xe1)?;
        let freq = element(audio, 0xb5)?;
        let rate = match freq.len() {
            4 => f32::from_be_bytes(freq.try_into().ok()?) as usize,
            8 => f64::from_be_bytes(freq.try_into().ok()?) as usize,
            _ => return None,
        };
        let channels = element(audio, 0x9f).unwrap_or(&[1]);
        let bits = element(audio, 0x6264)?;
        if bits.len() != 1 || channels.len() != 1 {
            return None;
        }
        let (tag, big) = match codec {
            b"A_PCM/INT/LIT" => (1, false),
            b"A_PCM/INT/BIG" => (1, true),
            b"A_PCM/FLOAT/IEEE" => (3, false),
            _ => return None,
        };
        self.pcm(
            &packets,
            rate,
            channels[0] as usize,
            bits[0] as usize,
            tag,
            big,
        )
    }
}
pub(super) fn atoms(mut b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let n = be(b, 0)?;
        let item = (b.get(4..8)?, b.get(8..n)?);
        b = &b[n..];
        Some(item)
    })
}
pub(super) fn atom<'a>(b: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    atoms(b).find(|(k, _)| *k == key).map(|(_, d)| d)
}
pub(super) fn vint(b: &mut &[u8], id: bool) -> Option<usize> {
    let n = b.first()?.leading_zeros() as usize + 1;
    if n > 8 {
        return None;
    }
    let mut value = if id {
        b[0] as usize
    } else {
        b[0] as usize & (255 >> n)
    };
    for &x in b.get(1..n)? {
        value = value * 256 + x as usize
    }
    *b = &b[n..];
    Some(value)
}
pub(super) fn elements(mut b: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    std::iter::from_fn(move || {
        let id = vint(&mut b, true)?;
        let n = vint(&mut b, false)?;
        let data = b.get(..n)?;
        b = &b[n..];
        Some((id, data))
    })
}
pub(super) fn element(b: &[u8], key: usize) -> Option<&[u8]> {
    elements(b).find(|(id, _)| *id == key).map(|(_, d)| d)
}

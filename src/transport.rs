// H.222.0 / ISO 13818-1. Reassemble PSI and PES payloads independently.
// Discontinuities are reported instead of splicing unrelated reference data.
use super::*;
fn word(b: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize)
}
fn clock(b: &[u8]) -> Option<i64> {
    if b.len() < 5 || b[0] & b[2] & b[4] & 1 == 0 {
        return None;
    }
    Some(
        (((b[0] >> 1) & 7) as i64) << 30
            | ((word(b, 1)? >> 1) as i64) << 15
            | (word(b, 3)? >> 1) as i64,
    )
}
#[derive(Default)]
struct Psi(Vec<u8>);
impl Psi {
    fn push(&mut self, mut data: &[u8], start: bool) -> Option<Option<Vec<u8>>> {
        if start {
            let offset = 1 + *data.first()? as usize;
            data = data.get(offset..)?;
            self.0.clear();
        } else if self.0.is_empty() {
            return Some(None);
        }
        self.0.extend_from_slice(data);
        if self.0.len() < 3 {
            return Some(None);
        }
        let n = 3 + (word(&self.0, 1)? & 4095);
        if n < 12 || n > 1024 {
            return None;
        }
        if self.0.len() < n {
            return Some(None);
        }
        let mut section = std::mem::take(&mut self.0);
        section.truncate(n);
        let mut crc = !0u32;
        for &v in &section {
            crc ^= (v as u32) << 24;
            for _ in 0..8 {
                crc = (crc << 1) ^ if crc >> 31 != 0 { 0x04c11db7 } else { 0 };
            }
        }
        if crc != 0 {
            return None;
        }
        section.truncate(n - 4);
        Some(Some(section))
    }
}
#[derive(Default)]
struct Track {
    pid: usize,
    kind: u8,
    cc: Option<u8>,
    packet: Vec<u8>,
    data: Vec<u8>,
    pts: Vec<i64>,
}
impl Track {
    fn finish(&mut self) -> Option<()> {
        let b = &self.packet;
        if b.is_empty() {
            return Some(());
        }
        if b.get(..3)? != [0, 0, 1] {
            return None;
        }
        let n = word(b, 4)?;
        let end = if n == 0 { b.len() } else { 6 + n };
        let (offset, stamp) = if *b.get(6)? & 0xc0 == 0x80 {
            if b[6] & 0x30 != 0 {
                return None;
            }
            let offset = 9 + *b.get(8)? as usize;
            (
                offset,
                if b[7] & 128 != 0 {
                    Some(clock(b.get(9..offset)?)?)
                } else {
                    None
                },
            )
        } else {
            // ISO 11172-1 PES stuffing and optional STD buffer scale/size.
            let mut i = 6;
            while *b.get(i)? == 255 {
                i += 1
            }
            if b[i] & 192 == 64 {
                i += 2
            }
            match *b.get(i)? {
                0x0f => (i + 1, None),
                0x20..=0x2f => (i + 5, Some(clock(&b[i..])?)),
                0x30..=0x3f => (i + 10, Some(clock(&b[i..])?)),
                _ => return None,
            }
        };
        if let Some(mut t) = stamp {
            if let Some(&last) = self.pts.last() {
                while t < last - (1 << 32) {
                    t += 1 << 33
                }
            }
            self.pts.push(t);
        }
        self.data.extend_from_slice(b.get(offset..end)?);
        self.packet.clear();
        Some(())
    }
    fn push(&mut self, data: &[u8], start: bool, cc: u8) -> Option<()> {
        if let Some(last) = self.cc {
            if last == cc {
                return Some(());
            }
            if cc != (last + 1) & 15 {
                return None;
            }
        }
        self.cc = Some(cc);
        if start {
            self.finish()?
        } else if self.packet.is_empty() {
            return Some(());
        }
        if self.packet.len() + data.len() > 64 << 20 {
            return None;
        }
        self.packet.extend_from_slice(data);
        Some(())
    }
}
pub(super) fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    let (step, offset) = if b.first() == Some(&71) && b.get(188) == Some(&71) {
        (188, 0)
    } else if b.get(4) == Some(&71) && b.get(196) == Some(&71) {
        (192, 4)
    } else {
        return None;
    };
    if b.len() % step != 0 {
        return None;
    }
    let (mut pat, mut pmt) = (Psi::default(), Psi::default());
    let mut map = None;
    let mut audio = Track::default();
    let mut video = Track::default();
    for raw in b.chunks_exact(step) {
        let p = &raw[offset..];
        if p[0] != 71 || p[1] & 128 != 0 || p[3] & 192 != 0 {
            return None;
        }
        if p[3] & 16 == 0 {
            continue;
        }
        let pid = word(p, 1)? & 8191;
        let start = p[1] & 64 != 0;
        let data = p.get(if p[3] & 32 != 0 { 5 + p[4] as usize } else { 4 }..)?;
        if pid == 0 {
            if let Some(section) = pat.push(data, start)? {
                if section[0] != 0 {
                    return None;
                }
                for pair in section.get(8..)?.chunks_exact(4) {
                    if word(pair, 0)? != 0 {
                        map = Some(word(pair, 2)? & 8191);
                        break;
                    }
                }
            }
        } else if Some(pid) == map {
            if let Some(section) = pmt.push(data, start)? {
                if section[0] != 2 {
                    return None;
                }
                let mut i = 12 + (word(&section, 10)? & 4095);
                while i < section.len() {
                    let kind = section[i];
                    let stream = word(&section, i + 1)? & 8191;
                    let dest = match kind {
                        0x1b | 1 | 2 => Some(&mut video),
                        0x0f | 3 | 4 => Some(&mut audio),
                        _ => None,
                    };
                    if let Some(dest) = dest
                        && dest.pid == 0
                    {
                        dest.pid = stream;
                        dest.kind = kind;
                    }
                    i += 5 + (word(&section, i + 3)? & 4095);
                }
            }
        } else if pid == audio.pid {
            audio.push(data, start, p[3] & 15)?
        } else if pid == video.pid {
            video.push(data, start, p[3] & 15)?
        }
    }
    audio.finish()?;
    video.finish()?;
    render(m, audio, video)
}
pub(super) fn program(m: &mut Media, mut data: &[u8]) -> Option<()> {
    let mut audio = Track::default();
    let mut video = Track::default();
    while !data.is_empty() {
        let id = *data.strip_prefix(&[0, 0, 1])?.first()?;
        if id == 0xb9 {
            break;
        }
        let size = match id {
            0xba => match *data.get(4)? {
                0x40..=0x7f => 14 + (*data.get(13)? as usize & 7),
                0x20..=0x2f => 12,
                _ => return None,
            },
            0xbb..=0xff => 6 + word(data, 4)?,
            _ => return None,
        };
        let packet = data.get(..size)?;
        data = &data[size..];
        let (track, kind) = match id {
            0xe0..=0xef => (&mut video, 2),
            0xc0..=0xdf => (&mut audio, 3),
            _ => continue,
        };
        if track.pid == 0 {
            track.pid = id as usize;
            track.kind = kind
        }
        if track.pid == id as usize {
            track.packet.extend_from_slice(packet);
            track.finish()?;
        }
    }
    render(m, audio, video)
}
fn render(m: &mut Media, audio: Track, video: Track) -> Option<()> {
    match video.kind {
        0 => (),
        1 | 2 => crate::mpeg::decode(m, &video.data)?,
        0x1b => avc::annex(m, &video.data)?,
        _ => return None,
    }
    match audio.kind {
        0 => (),
        0x0f => aac::decode(m, &audio.data)?,
        3 | 4 => mp3::decode(m, &audio.data)?,
        _ => return None,
    }
    if video.pts.len() == m.frames.len() && !video.pts.is_empty() {
        m.timeline = Timeline::ordered(
            video.pts.iter().map(|&t| t as f64 / 90000.).collect(),
            1. / m.fps,
        )?
        .0;
    }
    if let (Some(&v), Some(&a)) = (video.pts.iter().min(), audio.pts.first()) {
        let shift = ((a - v) as f64 * m.rate as f64 / 90000.).round() as i64;
        if shift.unsigned_abs() > m.rate as u64 * 30 {
            return None;
        }
        if shift < 0 {
            m.samples.drain(..(-shift as usize).min(m.samples.len()));
        } else {
            m.samples
                .splice(..0, std::iter::repeat_n([0.; 2], shift as usize));
        }
    }
    Some(())
}

//! Parse RIFF, Wave64, AIFF and Sun audio containers.

use super::*;

impl Source {
    pub fn open<R: Read + Seek>(r: &mut R) -> Option<Self> {
        let s = Self::find(r)?;
        if disguised(&read(r, s.pos, s.len.min(1 << 16) as usize)?).is_some() {
            return None;
        }
        (s.len > 0).then_some(s)
    }
    /// Lengths beyond the end of the file belong to interrupted recordings
    /// and downloads. Play what is there.
    pub(super) fn find<R: Read + Seek>(r: &mut R) -> Option<Self> {
        let end = r.seek(SeekFrom::End(0)).ok()?;
        let h = read(r, 0, 12)?;
        let mut s = match &h[..4] {
            b"RIFF" | b"RF64" | b"BW64" if &h[8..] == b"WAVE" => Self::riff(r, end)?,
            b"riff" if h[4..] == *b"\x2e\x91\xcf\x11\xa5\xd6\x28\xdb" => Self::wave64(r, end)?,
            b"FORM" if matches!(&h[8..], b"AIFF" | b"AIFC") => Self::aiff(r, end)?,
            b".snd" => Self::sun(r)?,
            _ => return None,
        };
        s.len = s.len.min(end.checked_sub(s.pos)?);
        if let Codec::Wave(f) = &s.codec
            && matches!(short(f, 0)?, 10 | 0x160..=0x163)
        {
            // Windows Media packets are fixed in size.
            s.len -= s.len % short(f, 12)?.max(1) as u64;
        }
        if let Codec::Samples(f) = &s.codec {
            let stride = f.stride as u64;
            if f.unit == 1 {
                s.len -= s.len % stride;
                s.count = Some(s.len / stride);
            } else {
                let all = s.len.div_ceil(stride) * f.unit as u64;
                s.count = Some(s.count.filter(|n| *n > 0).unwrap_or(all).min(all));
            }
        }
        Some(s)
    }
    fn riff<R: Read + Seek>(r: &mut R, end: u64) -> Option<Self> {
        let (mut p, mut fmt, mut data, mut long, mut fact) = (12, None, None, None, None);
        while let Some(h) = read(r, p, 8) {
            crate::index::active()?;
            let mut n = le(&h, 4)? as u64;
            p += 8;
            match &h[..4] {
                b"ds64" if n >= 24 => {
                    long = Some(u64::from_le_bytes(read(r, p + 8, 8)?.try_into().ok()?))
                }
                b"fmt " if n <= 4096 => fmt = Some(read(r, p, n as usize)?),
                b"fact" if n >= 4 => fact = le(&read(r, p, 4)?, 0).map(|v| v as u64),
                b"data" => {
                    if n == 0xffffffff {
                        n = long.unwrap_or(end - p.min(end))
                    } else if n == 0 {
                        // The writer could not go back to fill in the length.
                        n = end - p.min(end)
                    }
                    data = Some((p, n));
                    if fmt.is_some() {
                        break;
                    }
                }
                _ => (),
            }
            p = p.checked_add(n + n % 2)?;
        }
        Self::wave(&fmt?, data?, fact)
    }
    fn wave(fmt: &[u8], (pos, len): (u64, u64), fact: Option<u64>) -> Option<Self> {
        let codec = match wave_format(fmt) {
            Some(f) if !matches!(short(&f, 0)?, 1..=3 | 6 | 7 | IMA) => Codec::Wave(f.into_owned()),
            _ => Codec::Samples(Format::wave(fmt)?),
        };
        Some(Self {
            codec,
            pos,
            len,
            count: fact,
        })
    }
    fn wave64<R: Read + Seek>(r: &mut R, end: u64) -> Option<Self> {
        let (mut p, mut fmt, mut fact) = (40, None, None);
        while let Some(h) = read(r, p, 24) {
            crate::index::active()?;
            let n = u64::from_le_bytes(h[16..].try_into().ok()?);
            if h[4..16] != W64 || n < 24 {
                return None;
            }
            match &h[..4] {
                b"fmt " if n <= 4096 => fmt = Some(read(r, p + 24, n as usize - 24)?),
                b"fact" if n >= 32 => fact = le(&read(r, p + 24, 4)?, 0).map(|v| v as u64),
                b"data" => return Self::wave(&fmt?, (p + 24, (n - 24).min(end)), fact),
                _ => (),
            }
            p = p.checked_add(n.checked_next_multiple_of(8)?)?;
        }
        None
    }
    fn aiff<R: Read + Seek>(r: &mut R, end: u64) -> Option<Self> {
        let (mut p, mut common, mut data) = (12, None, None);
        while let Some(h) = read(r, p, 8) {
            crate::index::active()?;
            let mut n = be(&h, 4)? as u64;
            p += 8;
            match &h[..4] {
                b"COMM" if (18..=4096).contains(&n) => common = Some(read(r, p, n as usize)?),
                b"SSND" => {
                    if n < 8 {
                        n = end - p.min(end)
                    }
                    let skip = 8 + be(&read(r, p, 4)?, 0)? as u64;
                    data = Some((p + skip, n.checked_sub(skip)?));
                }
                _ => (),
            }
            p = p.checked_add(n + n % 2)?;
        }
        let (d, (pos, len)) = (common?, data?);
        let format = Self::aiff_format(&d)?;
        Some(Self {
            codec: Codec::Samples(format),
            pos,
            len,
            count: None,
        })
    }
    fn aiff_format(d: &[u8]) -> Option<Format> {
        let channels = be(d, 0)? >> 16;
        let bits = (be(d, 6)? >> 16).next_multiple_of(8);
        // The rate is an 80-bit extended precision number.
        let exponent = (be(d, 8)? >> 16) as i32 - 16383 - 31;
        let rate = (be(d, 10)? as f64 * 2f64.powi(exponent)).round() as usize;
        let speakers = match channels {
            0 | 65.. => return None,
            n => mix::mask_order(0, n),
        };
        let (tag, bits, big) = Self::aiff_codec(d.get(18..22).unwrap_or(b"NONE"), bits)?;
        if tag == QT {
            Format::adpcm(rate, QT, 34 * channels, &speakers)
        } else {
            // Signed bytes, unlike WAVE.
            Encoding::new(bits, tag, big || bits == 8 && tag == 1).format(rate, &speakers)
        }
    }
    fn aiff_codec(code: &[u8], bits: usize) -> Option<(usize, usize, bool)> {
        Some(match code {
            b"NONE" | b"twos" => (1, bits, true),
            b"sowt" => (1, bits, false),
            b"raw " => (1, 8, false),
            b"in24" => (1, 24, true),
            b"in32" => (1, 32, true),
            b"42ni" => (1, 24, false),
            b"23ni" => (1, 32, false),
            _ => return Self::aiff_encoded(code),
        })
    }
    fn aiff_encoded(code: &[u8]) -> Option<(usize, usize, bool)> {
        Some(match code {
            b"fl32" | b"FL32" => (3, 32, true),
            b"fl64" | b"FL64" => (3, 64, true),
            b"ulaw" | b"ULAW" => (7, 8, true),
            b"alaw" | b"ALAW" => (6, 8, true),
            b"ima4" => (QT, 16, true),
            _ => return None,
        })
    }
    fn sun<R: Read + Seek>(r: &mut R) -> Option<Self> {
        let h = read(r, 0, 24)?;
        let (tag, bits) = match be(&h, 12)? {
            1 => (7, 8),
            n @ 2..=5 => (1, (n - 1) * 8),
            6 => (3, 32),
            7 => (3, 64),
            27 => (6, 8),
            _ => return None,
        };
        let channels = be(&h, 20)?;
        if !(1..=64).contains(&channels) {
            return None;
        }
        Some(Self {
            codec: Codec::Samples(
                Encoding::new(bits, tag, true)
                    .format(be(&h, 16)?, &mix::mask_order(0, channels))?,
            ),
            pos: be(&h, 4)?.max(24) as u64,
            len: match be(&h, 8)? {
                0 | 0xffffffff => u64::MAX,
                n => n as u64,
            },
            count: None,
        })
    }
}

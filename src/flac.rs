// RFC 9639 sections 8 and 9. Positions are in bits, most significant first.
use super::{LIMIT, Media, be};
struct Bits<'a>(&'a [u8], usize);
impl Bits<'_> {
    fn read(&mut self, n: usize) -> Option<usize> {
        let mut a = 0;
        for _ in 0..n {
            a = a * 2 + ((self.0.get(self.1 / 8)? >> (7 - self.1 % 8)) & 1) as usize;
            self.1 += 1
        }
        Some(a)
    }
    fn signed(&mut self, n: usize) -> Option<i64> {
        if n == 0 {
            return Some(0);
        }
        Some(((self.read(n)? as i64) << (64 - n)) >> (64 - n))
    }
    fn unary(&mut self) -> Option<usize> {
        let mut n = 0;
        while self.read(1)? == 0 {
            n += 1
        }
        Some(n)
    }
    fn sub(&mut self, count: usize, width: usize) -> Option<Vec<i64>> {
        if self.read(1)? != 0 {
            return None;
        }
        let mode = self.read(6)?;
        let waste = if self.read(1)? == 1 {
            1 + self.unary()?
        } else {
            0
        };
        if waste >= width {
            return None;
        }
        let w = width - waste;
        let mut v = Vec::with_capacity(count);
        match mode {
            0 => v.resize(count, self.signed(w)?),
            1 => {
                for _ in 0..count {
                    v.push(self.signed(w)?)
                }
            }
            8..=12 | 32..=63 => {
                let order = if mode < 32 { mode - 8 } else { mode - 31 };
                if order >= count {
                    return None;
                }
                for _ in 0..order {
                    v.push(self.signed(w)?)
                }
                let (coeff, shift) = if mode < 32 {
                    (
                        match order {
                            0 => vec![],
                            1 => vec![1],
                            2 => vec![2, -1],
                            3 => vec![3, -3, 1],
                            _ => vec![4, -6, 4, -1],
                        },
                        0,
                    )
                } else {
                    let precision = self.read(4)? + 1;
                    if precision > 15 {
                        return None;
                    }
                    let shift = self.signed(5)?;
                    if shift < 0 {
                        return None;
                    }
                    let mut c = vec![];
                    for _ in 0..order {
                        c.push(self.signed(precision)?)
                    }
                    (c, shift)
                };
                let k = self.read(2)? + 4;
                if k > 5 {
                    return None;
                }
                let parts = 1 << self.read(4)?;
                if count % parts != 0 || count / parts <= order {
                    return None;
                }
                for p in 1..=parts {
                    let rice = self.read(k)?;
                    let raw = if rice == (1 << k) - 1 {
                        Some(self.read(5)?)
                    } else {
                        None
                    };
                    while v.len() < p * (count / parts) {
                        let error = if let Some(n) = raw {
                            self.signed(n)?
                        } else {
                            let u = (self.unary()? << rice) | self.read(rice)?;
                            if u > u32::MAX as usize {
                                return None;
                            }
                            (u >> 1) as i64 ^ -((u & 1) as i64)
                        };
                        let pred = coeff
                            .iter()
                            .zip(v.iter().rev())
                            .map(|(a, b)| a * b)
                            .sum::<i64>()
                            >> shift;
                        let value = pred + error;
                        if !(-(1i64 << (w - 1))..(1i64 << (w - 1))).contains(&value) {
                            return None;
                        }
                        v.push(value)
                    }
                }
            }
            _ => return None,
        }
        for x in &mut v {
            *x <<= waste
        }
        Some(v)
    }
}
pub(super) fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    if b.get(4)? & 127 != 0 || be(b, 4)? & 0xffffff != 34 {
        return None;
    }
    let mut pos = 4;
    loop {
        let h = be(b, pos)?;
        pos += 4 + (h & 0xffffff);
        if h >> 31 != 0 {
            break;
        }
    }
    frames(m, b.get(8..42)?, b.get(pos..)?)
}
pub(super) fn frames(m: &mut Media, info: &[u8], data: &[u8]) -> Option<()> {
    decode_frames(m, info, data, false).map(|_| ())
}
pub(super) fn decode_frames(
    m: &mut Media,
    info: &[u8],
    data: &[u8],
    single: bool,
) -> Option<usize> {
    let meta = u64::from_be_bytes(info.get(10..18)?.try_into().ok()?);
    m.rate = (meta >> 44) as u32;
    let channels = ((meta >> 41) & 7) + 1;
    let depth = ((meta >> 36) & 31) as usize + 1;
    let total = (meta & 0xfffffffff) as usize;
    if channels > 2 || m.rate == 0 || depth < 4 {
        return None;
    }
    let mut r = Bits(data, 0);
    while r.1 < data.len() * 8 {
        let start = r.1 / 8;
        if r.read(15)? != 0x7ffc {
            return None;
        }
        r.read(1)?;
        let code = r.read(4)?;
        let sr = r.read(4)?;
        let mode = r.read(4)?;
        if !(mode < 2 || matches!(mode, 8..=10)) || (channels == 1) != (mode == 0) {
            return None;
        }
        let bits = [depth, 8, 12, 0, 16, 20, 24, 32][r.read(3)?];
        if bits != depth || r.read(1)? != 0 {
            return None;
        }
        let n = (r.read(8)? as u8).leading_ones();
        if n == 1 || n == 8 {
            return None;
        }
        for _ in 1..n {
            if r.read(8)? >> 6 != 2 {
                return None;
            }
        }
        let count = match code {
            0 => return None,
            1 => 192,
            2..=5 => 576 << (code - 2),
            6 => r.read(8)? + 1,
            7 => r.read(16)? + 1,
            _ => 256 << (code - 8),
        };
        if m.samples.len() + count > LIMIT / 8 {
            return None;
        }
        r.read(match sr {
            12 => 8,
            13 | 14 => 16,
            15 => return None,
            _ => 0,
        })?;
        r.read(8)?;
        let a = r.sub(count, bits + usize::from(mode == 9))?;
        let b = if channels == 1 {
            a.clone()
        } else {
            r.sub(count, bits + usize::from(mode == 8 || mode == 10))?
        };
        r.read((8 - r.1 % 8) % 8)?;
        r.read(16)?;
        let mut crc = 0u16;
        for &byte in &data[start..r.1 / 8] {
            crc ^= (byte as u16) << 8;
            for _ in 0..8 {
                crc = (crc << 1) ^ if crc >= 32768 { 0x8005 } else { 0 }
            }
        }
        if crc != 0 {
            return None;
        }
        let scale = (1u64 << (depth - 1)) as f32;
        for (x, y) in a.into_iter().zip(b) {
            let (l, h) = match mode {
                8 => (x, x - y),
                9 => (x + y, y),
                10 => {
                    let right = x - (y >> 1);
                    (right + y, right)
                }
                _ => (x, y),
            };
            m.samples.push([l as f32 / scale, h as f32 / scale])
        }
        if single {
            return Some(r.1 / 8);
        }
    }
    (total == 0 || total == m.samples.len()).then_some(r.1 / 8)
}
// Ogg FLAC mapping: unwrap one logical stream, retaining native metadata.
pub(super) fn ogg(m: &mut Media, mut b: &[u8]) -> Option<()> {
    let serial = super::le(b, 14)?;
    let mut payload = Vec::new();
    while !b.is_empty() {
        if !b.starts_with(b"OggS\0") || super::le(b, 14)? != serial {
            return None;
        }
        let offset = 27 + *b.get(26)? as usize;
        let size: usize = b.get(27..offset)?.iter().map(|&v| v as usize).sum();
        payload.extend_from_slice(b.get(offset..offset + size)?);
        b = &b[offset + size..]
    }
    if !payload.starts_with(b"\x7fFLAC\x01\x00") {
        return None;
    }
    decode(m, payload.get(9..)?)
}

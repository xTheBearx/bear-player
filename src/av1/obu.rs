//! Open bitstream units and raw temporal unit framing.
use super::*;

/// An AV1 open bitstream unit borrowing its payload from a sample. See the OBU
/// syntax in the [AV1 specification](https://aomediacodec.github.io/av1-spec/).
#[derive(Debug, PartialEq, Eq)]
pub struct Obu<'a> {
    /// Four-bit OBU type code from the header.
    pub kind: u8,
    /// Temporal layer identifier, defaulting to zero without an extension.
    pub temporal_id: u8,
    /// Spatial layer identifier, defaulting to zero without an extension.
    pub spatial_id: u8,
    /// Unit contents excluding the header, extension and length field.
    pub payload: &'a [u8],
}
impl<'a> Obu<'a> {
    /// Parse a single open bitstream unit from a bounded sample, returning
    /// the remaining units. Without an explicit length the sample ends here.
    pub fn parse(mut data: &'a [u8]) -> Option<(Self, &'a [u8])> {
        let (&h, rest) = data.split_first()?;
        if h & 0x81 != 0 {
            return None;
        }
        data = rest;
        let ext = if h & 4 != 0 {
            let (&v, tail) = data.split_first()?;
            if v & 7 != 0 {
                return None;
            }
            data = tail;
            v
        } else {
            0
        };
        let size = if h & 2 != 0 {
            let mut value = 0u64;
            for i in 0..8 {
                let (&v, tail) = data.split_first()?;
                data = tail;
                value |= ((v & 127) as u64) << (i * 7);
                if v & 128 == 0 {
                    break;
                }
                if i == 7 {
                    return None;
                }
            }
            u32::try_from(value).ok()? as usize
        } else {
            data.len()
        };
        let (payload, remaining) = data.split_at_checked(size)?;
        Some((
            Self {
                kind: h >> 3,
                temporal_id: ext >> 5,
                spatial_id: (ext >> 3) & 3,
                payload,
            },
            remaining,
        ))
    }
}
/// Little endian number of up to 8 groups of 7 bits.
fn leb128(data: &[u8]) -> Option<(usize, &[u8])> {
    let n = data.iter().take(8).position(|&v| v & 128 == 0)? + 1;
    let (bytes, rest) = data.split_at(n);
    let v = bytes
        .iter()
        .rev()
        .fold(0u64, |v, &b| v << 7 | (b & 127) as u64);
    Some((u32::try_from(v).ok()? as usize, rest))
}
/// Units of a temporal unit in the length delimited format of Annex B.
fn delimited(data: &[u8]) -> Option<Vec<Obu<'_>>> {
    let (n, mut data) = leb128(data)?;
    if n != data.len() {
        return None;
    }
    let mut out = vec![];
    while !data.is_empty() {
        let (n, rest) = leb128(data)?;
        let (mut frame, rest) = rest.split_at_checked(n)?;
        data = rest;
        while !frame.is_empty() {
            let (n, rest) = leb128(frame)?;
            let (unit, rest) = rest.split_at_checked(n)?;
            out.push(Obu::parse(unit)?.0);
            frame = rest;
        }
    }
    (out.first()?.kind == 2).then_some(out)
}
/// Units of a temporal unit in either format.
pub(super) fn split(data: &[u8]) -> Option<Vec<Obu<'_>>> {
    delimited(data).or_else(|| {
        let (mut data, mut out) = (data, vec![]);
        while !data.is_empty() {
            let (obu, rest) = Obu::parse(data)?;
            out.push(obu);
            data = rest;
        }
        Some(out)
    })
}
/// Find the temporal units of a raw stream, either the low overhead format of
/// Section 5 or Annex B. `Decoder::packet` accepts the units of both.
pub fn units(data: &[u8]) -> Option<Vec<std::ops::Range<usize>>> {
    let mut out = vec![];
    if data.starts_with(&[0x12, 0]) {
        let mut rest = data;
        let mut start = 0;
        while let Some((obu, tail)) = Obu::parse(rest) {
            let at = data.len() - rest.len();
            if obu.kind == 2 && at > start {
                out.push(start..at);
                start = at;
            }
            rest = tail;
        }
        // What follows a cut or damaged unit is left out.
        let end = data.len() - rest.len();
        if end > start {
            out.push(start..end);
        }
    } else {
        let mut start = 0;
        while let Some((n, rest)) = leb128(&data[start..]) {
            let end = data.len() - rest.len() + n;
            if end > data.len() || out.is_empty() && delimited(&data[start..end]).is_none() {
                break;
            }
            out.push(start..end);
            start = end;
        }
    }
    (!out.is_empty()).then_some(out)
}
/// Size of the pictures of a temporal unit that has a sequence header.
pub fn size(data: &[u8]) -> Option<[usize; 2]> {
    let list = split(data)?;
    let head = list.iter().find(|o| o.kind == 1)?;
    let s = Sequence::parse(head.payload)?;
    Some([s.width, s.height])
}
/// Whether the first frame of a temporal unit is a key frame.
pub fn key(data: &[u8]) -> Option<bool> {
    let mut reduced = false;
    for obu in split(data)? {
        match obu.kind {
            1 => reduced = Sequence::parse(obu.payload)?.reduced,
            // A new frame of type 0, not a repeated one.
            3 | 6 => return Some(reduced || obu.payload.first()? >> 5 == 0),
            _ => {}
        }
    }
    Some(false)
}

//! Reassemble selected ASF objects from full, partial and compressed payloads.
use super::*;

fn number(b: &mut &[u8], ty: u8) -> Option<usize> {
    let n = [0, 1, 2, 4][(ty & 3) as usize];
    let mut v = [0; 4];
    v[..n].copy_from_slice(take(b, n)?);
    Some(u32::from_le_bytes(v) as usize)
}
impl Parser {
    fn windows_audio(&self) -> bool {
        matches!(short(&self.fmt, 0), Some(0x160 | 0x161)) && self.pictures.is_none()
    }
    fn add(&mut self, offset: u64, data: &[u8]) -> Option<()> {
        let len = data.len();
        if len == 0 || self.track.entries.len() >= 4_000_000 {
            return None;
        }
        if self.windows_audio()
            && let Some(stride @ HEAD..) = short(&self.fmt, 12)
        {
            // A block may continue in the next packet.
            let from = self.track.length as usize;
            let mut at = 0;
            while at < len {
                let (block, inside) = ((from + at) / stride, (from + at) % stride);
                if inside < HEAD {
                    self.heads.resize(block + 1, [0; HEAD]);
                    let n = (HEAD - inside).min(len - at);
                    self.heads[block][inside..inside + n].copy_from_slice(&data[at..at + n])
                }
                at += stride - inside
            }
        }
        self.track.entries.push((self.track.length, offset, 0));
        self.track.length += len as u64;
        if self.remaining == 0 {
            let pictures = self.pictures.as_ref().map_or(0, Vec::len);
            self.complete = (self.track.entries.len(), self.track.length, pictures)
        }
        Some(())
    }
    fn picture(&mut self, stream: usize, time: usize, payload: &[u8], size: usize) -> Option<()> {
        self.last_ms = self.last_ms.max(time);
        self.first_ms.get_or_insert(time);
        if self.startup[2].is_none()
            && self.pictures.is_none()
            && let Some(slot) = self.startup.iter_mut().find(|slot| slot.is_none())
        {
            *slot = Some(time);
        }
        if let Some(v) = &mut self.pictures {
            self.frame_prefix =
                (self.fmt.get(27..31) == Some(b"WVC1") && payload.len() < size).then_some(u32::MAX);
            let mut predicted = false;
            let mut bidir = false;
            if let Some(d) = vc1(&self.fmt) {
                let kind = d.kind(payload);
                bidir = kind == Some(3);
                predicted = kind == Some(2)
            }
            let key = stream & 128 != 0 && !predicted;
            if !key && v.is_empty() {
                return None;
            }
            let start = self.track.length;
            let end = start.checked_add(size as u64)?;
            v.push((start, time, end, key && !bidir, bidir));
        }
        Some(())
    }
    /// Whether an object is a picture that needs no other one.
    fn key(&self, stream: usize, payload: &[u8]) -> bool {
        let kind = vc1(&self.fmt).map(|d| d.kind(payload));
        stream & 128 != 0 && kind.is_none_or(|k| k == Some(1))
    }
    pub(super) fn packet(&mut self, base: u64, packet: &[u8]) -> Option<()> {
        let mut packet = Packet::read(packet)?;
        for _ in 0..packet.info & 63 {
            let payload = packet.payload(base)?;
            self.consume(payload)?;
        }
        packet.bytes.is_empty().then_some(())
    }
    fn consume(&mut self, part: Payload) -> Option<()> {
        let Payload {
            stream,
            offset,
            rep,
            payload,
            ..
        } = part;
        let n = rep.len();
        if stream & 127 != self.id {
            return Some(());
        }
        if self.waiting {
            // Sound can begin with any object, pictures with a key one.
            if n != 1 && offset != 0 || self.pictures.is_some() && !self.key(stream, payload) {
                return Some(());
            }
            self.waiting = false
        }

        if n == 1 {
            self.compressed(part)
        } else {
            self.fragment(part)
        }
    }
    fn compressed(&mut self, part: Payload) -> Option<()> {
        let Payload {
            stream,
            offset,
            rep,
            mut payload,
            pos,
        } = part;
        let len = payload.len();
        if self.remaining != 0 {
            return None;
        }
        let mut time = offset;
        while !payload.is_empty() {
            let count = number(&mut payload, 1)?;
            let start = pos + (len - payload.len()) as u64;
            let part = take(&mut payload, count)?;
            self.picture(stream, time, part, count)?;
            time = time.checked_add(rep[0] as usize)?;
            self.add(start, part)?;
        }
        Some(())
    }
    fn fragment(&mut self, part: Payload) -> Option<()> {
        let Payload {
            stream,
            offset,
            rep,
            payload,
            pos,
        } = part;
        let n = rep.len();
        if n >= 8 {
            let size = le(rep, 0)?;
            if self.remaining == 0 {
                self.picture(stream, le(rep, 4)?, payload, size)?;
                self.size = size;
                self.remaining = size
            }
            if self.size != size {
                return None;
            }
        } else if n != 0 {
            return None;
        }
        if offset != self.size - self.remaining {
            return None;
        }
        self.prefix(payload)?;
        self.remaining = self.remaining.checked_sub(payload.len())?;
        self.add(pos, payload)
    }
    // A frame start code and PTYPE can straddle ASF packets.
    // Keep a four-byte window only until the type is available.
    fn prefix(&mut self, payload: &[u8]) -> Option<()> {
        if let Some(mut prefix) = self.frame_prefix {
            for &byte in payload.iter() {
                if prefix == 0x10d {
                    let frame = self.pictures.as_mut()?.last_mut()?;
                    let kind = vc1(&self.fmt)?.kind(&[0, 0, 1, 13, byte])?;
                    frame.4 = kind == 3;
                    frame.3 &= kind == 1;
                    self.frame_prefix = None;
                    break;
                }
                prefix = prefix << 8 | u32::from(byte);
            }
            if self.frame_prefix.is_some() {
                self.frame_prefix = Some(prefix);
            }
        }
        Some(())
    }
}

struct Packet<'a> {
    bytes: &'a [u8],
    props: u8,
    info: u8,
    multiple: bool,
    end: usize,
}
struct Payload<'a> {
    stream: usize,
    offset: usize,
    rep: &'a [u8],
    payload: &'a [u8],
    pos: u64,
}
impl<'a> Packet<'a> {
    fn error_correction(b: &mut &[u8]) -> Option<()> {
        if *b.first()? & 128 != 0 {
            let flags = number(b, 1)?;
            if flags & 0x70 != 0 {
                return None;
            }
            take(b, flags & 15)?;
        }
        Some(())
    }

    fn read(packet: &'a [u8]) -> Option<Self> {
        let mut b = packet;
        Self::error_correction(&mut b)?;
        let flags = number(&mut b, 1)? as u8;
        let props = number(&mut b, 1)? as u8;
        if props >> 6 != 1 {
            return None;
        }
        let (mut b, end) = Self::bounded(packet, b, flags)?;
        let multiple = flags & 1 != 0;
        let info = if multiple {
            number(&mut b, 1)? as u8
        } else {
            1
        };
        Some(Self {
            bytes: b,
            props,
            info,
            multiple,
            end,
        })
    }

    fn bounded(packet: &'a [u8], mut b: &'a [u8], flags: u8) -> Option<(&'a [u8], usize)> {
        let len = number(&mut b, flags >> 5)?;
        number(&mut b, flags >> 1)?;
        let padding = number(&mut b, flags >> 3)?;
        take(&mut b, 6)?;
        let end = if len == 0 { packet.len() } else { len };
        if end > packet.len() {
            return None;
        }
        let end = end.checked_sub(padding)?;
        b = packet.get(packet.len() - b.len()..end)?;
        Some((b, end))
    }
    fn payload(&mut self, base: u64) -> Option<Payload<'a>> {
        let b = &mut self.bytes;
        let props = self.props;
        let stream = number(b, 1)?;
        number(b, props >> 4)?;
        let offset = number(b, props >> 2)?;
        let n = number(b, props)?;
        let rep = take(b, n)?;
        let len = if self.multiple {
            number(b, self.info >> 6)?
        } else {
            b.len()
        };
        let pos = base + (self.end - b.len()) as u64;
        let payload = take(b, len)?;
        Some(Payload {
            stream,
            offset,
            rep,
            payload,
            pos,
        })
    }
}

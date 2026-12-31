// RFC 6184 non-interleaved packetization. Decoder input is a complete
// access unit. A loss discards all fragments and requires a fresh IDR.
use super::*;
fn base64(s: &str) -> Option<Vec<u8>> {
    let mut value = 0u32;
    let mut bits = 0;
    let mut out = vec![];
    for c in s.trim_end_matches('=').bytes() {
        let index = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
            .iter()
            .position(|&b| b == c)?;
        value = (value << 6) | index as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((value >> bits) as u8)
        }
    }
    (bits < 6 && !out.is_empty()).then_some(out)
}
pub(super) struct PacketFlags {
    pub gap: bool,
    pub mark: bool,
}
#[derive(Default)]
pub(super) struct Video {
    decoder: crate::avc::Decoder,
    sets: [Vec<u8>; 2],
    unit: Vec<u8>,
    partial: Option<usize>,
    stamp: Option<u32>,
    synced: bool,
}
impl Video {
    pub fn setup(&mut self, params: &str) -> Option<()> {
        for field in params.split(';').map(str::trim) {
            if let Some(mode) = field.strip_prefix("packetization-mode=")
                && !matches!(mode, "0" | "1")
            {
                return None;
            }
            if let Some(sets) = field.strip_prefix("sprop-parameter-sets=") {
                self.set_parameters(sets)?;
            }
        }
        Some(())
    }
    fn set_parameters(&mut self, sets: &str) -> Option<()> {
        for s in sets.split(',') {
            let bytes = base64(s)?;
            let t = bytes[0] & 31;
            if !matches!(t, 7 | 8) {
                return None;
            }
            self.sets[t as usize - 7] = bytes;
        }
        Some(())
    }
    fn clear(&mut self) {
        self.partial = None;
        self.unit.clear();
        self.synced = false;
        self.decoder = Default::default()
    }
    fn push(&mut self, p: &[u8]) -> Option<()> {
        if p.is_empty() || p[0] & 128 != 0 || !(1..=23).contains(&(p[0] & 31)) {
            return None;
        }
        let ty = p[0] & 31;
        if matches!(ty, 7 | 8) {
            self.sets[ty as usize - 7] = p.to_vec();
        }
        self.unit.extend_from_slice(&(p.len() as u32).to_be_bytes());
        self.unit.extend_from_slice(p);
        Some(())
    }
    fn assemble(&mut self, p: &[u8]) -> Option<()> {
        if self.unit.len() > 16 << 20 || *p.first()? & 128 != 0 {
            return None;
        }
        let ty = p[0] & 31;
        if ty != 28 && self.partial.is_some() {
            return None;
        }
        match ty {
            1..=23 => self.push(p)?,
            24 => {
                let mut data = &p[1..];
                while !data.is_empty() {
                    let len = u16::from_be_bytes(data.get(..2)?.try_into().ok()?) as usize;
                    self.push(data.get(2..2 + len)?)?;
                    data = &data[2 + len..]
                }
            }
            28 => {
                self.fragment(p)?;
            }
            _ => return None,
        }
        Some(())
    }
    fn fragment(&mut self, p: &[u8]) -> Option<()> {
        let h = *p.get(1)?;
        if p.len() <= 2 || h & 0xc0 == 0xc0 || !(1..=23).contains(&(h & 31)) {
            return None;
        }
        let head = (p[0] & 0xe0) | (h & 31);
        if h & 128 != 0 {
            if self.partial.is_some() {
                return None;
            }
            self.partial = Some(self.unit.len());
            self.unit.extend_from_slice(&[0, 0, 0, 0, head])
        }
        let start = self.partial?;
        if self.unit[start + 4] != head {
            return None;
        }
        self.unit.extend_from_slice(&p[2..]);
        if h & 64 != 0 {
            let n = (self.unit.len() - start - 4) as u32;
            self.unit[start..start + 4].copy_from_slice(&n.to_be_bytes());
            self.partial = None;
        }
        Some(())
    }
    fn access_unit(&mut self) -> Option<(bool, bool)> {
        let mut data = &self.unit[..];
        let mut idr = false;
        let mut vcl = false;
        while !data.is_empty() {
            let n = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
            let bytes = data.get(4..4 + n)?;
            let t = bytes[0] & 31;
            if matches!(t, 7 | 8) {
                self.sets[t as usize - 7] = bytes.to_vec()
            }
            if matches!(t, 1 | 5) {
                vcl = true;
                idr |= t == 5
            }
            data = &data[4 + n..]
        }
        Some((vcl, idr))
    }
    fn finish(&mut self, m: &mut Media) -> Option<bool> {
        if self.partial.is_some() {
            return None;
        }
        let (vcl, idr) = self.access_unit()?;
        if !vcl || (!self.synced && !idr) {
            return Some(false);
        }
        if !self.synced {
            for set in &self.sets {
                self.decoder.nal(m, set)?
            }
            self.synced = true;
        }
        self.decoder.packet(m, &self.unit, 4)?;
        Some(true)
    }
    pub fn packet(&mut self, m: &mut Media, p: &[u8], ts: u32, flags: PacketFlags) -> bool {
        let PacketFlags { gap, mark } = flags;
        if gap || (!self.unit.is_empty() && self.stamp != Some(ts)) {
            self.clear()
        }
        self.stamp = Some(ts);
        if self.assemble(p).is_none() {
            self.clear();
            return false;
        }
        if !mark {
            return false;
        }
        let old = (m.w, m.h);
        let done = self.finish(m);
        self.unit.clear();
        if done.is_none() || old.0 > 0 && old != (m.w, m.h) {
            m.frames.clear();
            (m.w, m.h) = old;
            self.clear();
            return false;
        }
        done == Some(true)
    }
}
#[test]
fn fragmented() {
    let mut v = Video::default();
    v.assemble(&[124, 0x85, 2, 3]).unwrap();
    v.assemble(&[124, 5, 4]).unwrap();
    v.assemble(&[124, 0x45, 5]).unwrap();
    assert_eq!(v.unit, [0, 0, 0, 5, 101, 2, 3, 4, 5]);
    assert!(v.assemble(&[124, 0x45, 6]).is_none());
    assert!(v.assemble(&[120, 0, 7, 101]).is_none());
    assert_eq!(base64("Z2Q="), Some(vec![103, 100]));
}

#[test]
fn empty_payload_drops_a_partial_unit() {
    let mut v = Video::default();
    let mut m = Media::default();
    v.assemble(&[124, 0x85, 2, 3]).unwrap();
    assert!(!v.packet(
        &mut m,
        &[],
        0,
        PacketFlags {
            gap: false,
            mark: false
        }
    ));
    assert!(v.partial.is_none() && v.unit.is_empty());
}

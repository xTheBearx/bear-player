//! Check a run of compatible audio frames across read boundaries.
use super::*;
pub(super) struct Window<'a> {
    pub pos: u64,
    pub end: u64,
    pub bytes: &'a [u8],
}
fn packet_length(fmt: &mut Option<Format>, h: &[u8]) -> Option<usize> {
    match *fmt {
        Some(v) => v.len(h),
        None => Format::of(h).map(|(v, n)| {
            *fmt = Some(v);
            n
        }),
    }
    .or_else(|| {
        let v = (*fmt)?;
        ac3::extension_size(h, (h[2] as usize >> 3) & 7, v.rate, v.unit)
    })
}
impl Window<'_> {
    fn header<R: Read + Seek>(&self, f: &mut BufReader<R>, at: u64) -> Option<Vec<u8>> {
        let offset = usize::try_from(at.checked_sub(self.pos)?).ok()?;
        if let Some(bytes) = self.bytes.get(offset..).and_then(|s| s.get(..HEAD)) {
            return Some(bytes.to_vec());
        }
        read(f, at, HEAD)
    }
    pub(super) fn matches<R: Read + Seek>(
        &self,
        f: &mut BufReader<R>,
        i: usize,
        format: Option<Format>,
    ) -> Option<bool> {
        let mut fmt = format;
        let mut at = self.pos + i as u64;
        let mut good = 0;
        let wanted = if format.is_some() { 2 } else { 4 };
        while good < wanted {
            if at.saturating_add(HEAD as u64) > self.end {
                return Some(at == self.end && good > 0);
            }
            let h = self.header(f, at)?;
            let len = packet_length(&mut fmt, &h);
            let Some(len) = len else {
                break;
            };
            at += len as u64;
            good += 1;
        }

        Some(good >= wanted)
    }
}

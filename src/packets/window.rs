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
    pub(super) fn matches<R: Read + Seek>(
        &self,
        f: &mut BufReader<R>,
        i: usize,
        format: Option<Format>,
    ) -> Option<bool> {
        let mut fmt = format;
        let pos = self.pos;
        let end = self.end;
        let b = self.bytes;
        let size = b.len();
        let mut at = pos + i as u64;
        let mut good = 0;
        let wanted = if format.is_some() { 2 } else { 4 };
        while good < wanted {
            let h = match at.checked_sub(pos).map(|p| p as usize) {
                Some(p) if p + HEAD <= size => b[p..p + HEAD].to_vec(),
                _ if at + HEAD as u64 > end => {
                    // Accept a match which runs up to the end.
                    if at == end && good > 0 {
                        good = wanted
                    }
                    break;
                }
                _ => read(f, at, HEAD)?,
            };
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

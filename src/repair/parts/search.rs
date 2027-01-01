//! Recover packet boundaries, sample-aligned gaps and runs of contiguous media.
use super::*;
pub(super) fn scan(
    input: &mut Input,
    parts: &mut [Part],
    range: Range<u64>,
    found: &mut Found,
) -> Option<()> {
    let Range { start, end } = range;
    let units = parts.iter().position(|p| matches!(p.kind, Kind::Units(..)));
    let codec = units.map(|i| parts[i].track.codec.clone());
    let marked = parts.iter().any(|p| !p.track.codec.audio());
    let mut begin = start;
    if let Some(Kind::Units(framer, ..)) = units.map(|i| &mut parts[i].kind) {
        framer.mark(f64::NAN, true)
    }

    let mut search = Search {
        parts,
        found,
        units,
        codec,
        marked,
        end,
    };
    search.walk(input, start, &mut begin)?;
    if end > begin {
        search.found.runs.push(begin..end)
    }
    Some(())
}

struct Search<'a> {
    parts: &'a mut [Part],
    found: &'a mut Found,
    units: Option<usize>,
    codec: Option<Codec>,
    marked: bool,
    end: u64,
}
impl Search<'_> {
    fn walk(&mut self, input: &mut Input, mut pos: u64, begin: &mut u64) -> Option<()> {
        let mut count = 0u64;

        // Packets since the last gap.
        let mut row = 0;
        while pos < self.end {
            count += 1;
            if count % 1024 == 0 {
                index::active()?
            }
            let head = input.peek(pos, HEAD).to_vec();
            if let Some(n) = filler(&head) {
                pos += n;
                continue;
            }

            if let Some((i, n)) = self.choose(input, pos, &head) {
                self.parts[i].add(pos, n, &head)?;
                pos += n;
                row += 1;
                continue;
            }

            let steady = std::mem::take(&mut row) > 2;
            pos = self.skip(input, &head, pos, (steady, begin))?;
        }
        Some(())
    }
    fn skip(
        &mut self,
        input: &mut Input,
        head: &[u8],
        pos: u64,
        gap: (bool, &mut u64),
    ) -> Option<u64> {
        let (steady, begin) = gap;
        let blank = head.iter().all(|&v| v == 0);

        let next = self.next(input, pos, blank, steady)?;
        if blank || !self.pcm(head, pos, next)? {
            self.gap(pos, next, blank, begin);
        }
        Some(next)
    }
    // Random data that looks like a large unit can contain valid packets.
    fn nested(&mut self, input: &mut Input, i: usize, range: Range<u64>) -> Option<usize> {
        if Some(i) != self.units {
            return Some(0);
        }
        let known = &self.found.known;
        let place = |v| known.partition_point(|&k| k <= v);
        let first = place(range.start);
        let count = place(range.end - 1) - first;
        if count > 0 && follows(input, self.parts, known[first], self.end) {
            return None;
        }
        Some(count)
    }
    fn choose(&mut self, input: &mut Input, pos: u64, head: &[u8]) -> Option<(usize, u64)> {
        let end = self.end;
        let mut choice = None;
        for i in 0..self.parts.len() {
            if matches!(self.parts[i].kind, Kind::Jpeg) && head.starts_with(&[255, 216, 255]) {
                if let Some(e) = picture(input, pos, end) {
                    return Some((i, e - pos));
                }
                continue;
            }
            let Some(n) = self.parts[i].measure(head).filter(|n| pos + n <= end) else {
                continue;
            };

            let known = confirmed(input, self.parts, i, (pos + n, head.get(n as usize..)));
            let Some(inside) = self.nested(input, i, pos..pos + n) else {
                continue;
            };
            if known {
                return Some((i, n));
            }
            let video = Some(i) == self.units && self.parts[i].picture(pos, head);
            if video && choice.is_none() && inside < 3 {
                choice = Some((i, n))
            }
        }

        choice
    }
    fn next(&mut self, input: &mut Input, pos: u64, blank: bool, steady: bool) -> Option<u64> {
        let (parts, end, marked, codec) = (&mut *self.parts, self.end, self.marked, &self.codec);
        let grid = parts.iter().find_map(|p| match p.kind {
            Kind::Pcm(_, _, grid) => Some(grid as u64),
            _ => None,
        });
        let next = match (codec, grid) {
            (Some(c), Some(grid)) if !blank => aligned(input, c, pos..end, grid)?,
            (Some(c), _) => input.find(pos + 1, end, HEAD, |b| certain(c, b)),
            (None, _) if marked => {
                let prores = parts.iter().any(|p| matches!(p.kind, Kind::ProRes));
                input.find(pos + 1, end, 16, |b| {
                    if prores {
                        b.get(4..8) == Some(b"icpf")
                    } else {
                        b.starts_with(&[255, 216, 255])
                    }
                })
            }
            _ if grid.is_some() => input.find(pos, end, 64, |b| b.starts_with(&[0; 64])),
            _ => sound(input, parts, pos + 1, end),
        };
        index::active()?;
        let next = next.unwrap_or(end);

        Some(self.before_audio(input, pos, next, (steady, blank)))
    }
    fn before_audio(
        &mut self,
        input: &mut Input,
        pos: u64,
        mut next: u64,
        (steady, blank): (bool, bool),
    ) -> u64 {
        let (parts, found, codec) = (&mut *self.parts, &mut *self.found, &self.codec);
        // Data of a track that is not known may lie in front of the sound.
        let heard = parts.iter().any(|p| p.distinct() && p.track.codec.audio());
        if codec.is_some() && steady && !blank && heard && found.misses < 6 {
            // Few searches in vain are enough.
            let limit = next.min(pos + (1 << 14));
            match sound(input, parts, pos + 1, limit) {
                Some(at) => {
                    next = at;
                    found.misses = 0
                }
                None => found.misses += 1,
            }
        }

        next
    }
    fn pcm(&mut self, head: &[u8], pos: u64, next: u64) -> Option<bool> {
        let (parts, found, marked, end) =
            (&mut *self.parts, &mut *self.found, self.marked, self.end);
        for p in parts.iter_mut() {
            if let Kind::Pcm(stride, _, grid) = p.kind {
                // More than that is damaged data.
                let limit = p.pcm_limit(marked, stride, next == end);
                let stop = if next == end { limit } else { u64::MAX };
                if next - pos > limit && next < end {
                    break;
                }
                if grid > stride && !(next - pos).is_multiple_of(grid as u64) {
                    found.doubts.push((pos, false))
                }
                // Padding would follow whole samples.
                let last = next.min(pos.saturating_add(stop));
                let mut at = pos;
                while last - at >= stride as u64 {
                    let n = ((last - at) / stride as u64).min((1 << 16) / stride as u64);
                    p.add(at, n * stride as u64, head)?;
                    at += n * stride as u64
                }

                return Some(true);
            }
        }
        Some(false)
    }
    fn gap(&mut self, pos: u64, next: u64, blank: bool, begin: &mut u64) {
        let (found, units, parts) = (&mut *self.found, self.units, &mut *self.parts);
        found.lost += next - pos;
        if found.gap(pos, next - pos, blank) {
            if pos > *begin {
                found.runs.push(*begin..pos)
            }
            *begin = next;
            if let Some(Kind::Units(framer, ..)) = units.map(|i| &mut parts[i].kind) {
                framer.mark(f64::NAN, true)
            }
        }
    }
}
fn confirmed(
    input: &mut Input,
    parts: &mut [Part],
    i: usize,
    (after, tail): (u64, Option<&[u8]>),
) -> bool {
    // What follows must make sense as well.
    let next = match tail {
        Some(b) if b.len() > HEAD / 2 => b.to_vec(),
        _ => input.peek(after, HEAD).to_vec(),
    };
    let marked = matches!(parts[i].kind, Kind::ProRes | Kind::Telemetry);
    marked
        || next.len() < 8
        || next[..8] == [0; 8]
        || filler(&next).is_some()
        || parts
            .iter_mut()
            .any(|p| p.distinct() && p.measure(&next).is_some())
        || next.starts_with(&[255, 216, 255])
}
fn aligned(input: &mut Input, c: &Codec, range: Range<u64>, grid: u64) -> Option<Option<u64>> {
    let Range { start: pos, end } = range;
    let mut at = pos + grid;
    Some(
        loop {
            if at >= end || at - pos > 1 << 22 {
                break None;
            }
            if at % 4096 < grid {
                index::active()?
            }
            let b = input.peek(at, HEAD);
            if certain(c, b) {
                break Some(at);
            }
            at += grid
        }
        .or_else(|| input.find(pos + 1, end, HEAD, |b| certain(c, b))),
    )
}

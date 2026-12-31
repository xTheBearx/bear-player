//! Recognize length-prefixed NAL units and recover tracks when an index is missing.
use super::*;
/// Whether `b` begins a length-prefixed unit that `codec` could contain.
pub fn plausible(codec: &Codec, b: &[u8]) -> bool {
    if b.len() < 6 {
        return false;
    }
    let n = number(&b[..4]);
    (2..1 << 23).contains(&n)
        && match codec {
            Codec::Avc => avc_prefix(b[4]),
            Codec::Vvc => b[4] == 0 && b[5] & 7 > 0 && matches!(b[5] >> 3, 0..=10 | 12..=25),
            _ => {
                // The second layer is another eye. 62 holds Dolby Vision data.
                b[4] & 129 == 0
                    && b[5] >> 3 < 2
                    && b[5] & 7 > 0
                    && matches!(b[4] >> 1, 0..=9 | 16..=21 | 32..=40 | 62)
            }
        }
}

fn avc_prefix(first: u8) -> bool {
    first & 128 == 0
        && matches!(
            (first & 31, first >> 5),
            (1..=5, _) | (7 | 8, 1..) | (6 | 9..=12, 0)
        )
}
fn avc_start(b: &[u8]) -> bool {
    let kinds: &[u8] = match b[4] & 31 {
        // Codes of the slice types I and SI, or of any below ten.
        5 => &[0b011, 0b00101, 0b0001000, 0b0001010],
        1 => &[0b1, 0b010, 0b011, 0b00110, 0b00111, 0b0001000],
        _ => return false,
    };
    let v = b[5] << 1;
    b[5] & 128 != 0
        && kinds.iter().any(|&k| {
            let n = 2 * (8 - k.leading_zeros()) - 1;
            v >> (8 - n) == k
        })
}
/// Whether a unit can be a whole picture. Coded data never contains two zero
/// bytes with a small one after them, unlike most other data.
pub fn slice(codec: &Codec, b: &[u8]) -> bool {
    let n = number(&b[..4]) as usize;
    let first = match codec {
        // The first macroblock, a kind that fits and a likely parameter set.
        Codec::Avc => avc_start(b),
        Codec::Vvc => b[4] == 0 && b[5] >> 3 < 11 && b.get(6).is_some_and(|v| v & 128 != 0),
        _ => b[4] >> 1 < 22 && b[5] == 1 && b.get(6).is_some_and(|v| v & 128 != 0),
    };
    first
        && n < 1 << 21
        && !b[4..b.len().min(4 + n)]
            .windows(3)
            .any(|w| w[0] == 0 && w[1] == 0 && w[2] < 3)
}
/// A length-prefixed packet which carries parameter sets of its own.
pub fn parameters(b: &[u8]) -> Option<Track> {
    for codec in [Codec::Avc, Codec::Hevc, Codec::Vvc] {
        let mut s = b;
        let mut found = false;
        let mut whole = true;
        while s.len() >= 6 {
            if !plausible(&codec, s) {
                whole = false;
                break;
            }
            found |= match codec {
                Codec::Avc => s[4] & 31 == 7,
                Codec::Vvc => s[5] >> 3 == 15,
                _ => s[4] >> 1 == 33,
            };
            s = s.get(4 + number(&s[..4]) as usize..).unwrap_or_default()
        }
        if found && whole {
            let mut t = Track::new(codec, "recovered");
            t.nal = 4;
            return Some(t);
        }
    }
    None
}

fn avc_set(b: &[u8]) -> bool {
    b[4] & 31 == 7
        && number(&b[..4]) < 512
        && b.get(5)
            .is_some_and(|p| matches!(p, 66 | 77 | 88 | 100 | 110 | 122 | 244))
}
fn stream_set(codec: &Codec, b: &[u8]) -> bool {
    plausible(codec, b)
        && match codec {
            Codec::Avc => avc_set(b),
            Codec::Vvc => b[4] == 0 && b[5] == 15 << 3 | 1 && number(&b[..4]) < 1024,
            _ => b[4] == 66 && b[5] == 1 && number(&b[..4]) < 1024,
        }
        && followed(codec, b)
}
fn followed(codec: &Codec, b: &[u8]) -> bool {
    b.get(4 + number(&b[..4]) as usize..)
        .is_some_and(|n| n.len() < 6 || plausible(codec, n))
}
fn earliest(input: &mut Input, start: u64, end: u64) -> Option<(u64, Codec)> {
    let mut choice = None;
    for codec in [Codec::Avc, Codec::Hevc, Codec::Vvc] {
        let limit = end.min(start + (64 << 20));
        if let Some(p) = input.find(start, limit, 2048, |b| stream_set(&codec, b))
            && choice.as_ref().is_none_or(|(q, _)| p < *q)
        {
            choice = Some((p, codec))
        }
    }

    choice
}

impl Framer {
    fn next_unit(&mut self, input: &mut Input, pos: u64, end: u64, codec: &Codec) -> Option<u64> {
        let p = input.find(pos + 1, end, 1 << 13, |b| {
            plausible(codec, b) && (followed(codec, b) || slice(codec, b))
        })?;
        // Sound lies between the pictures. More than that is a gap.
        if p - pos > 1 << 17 || input.peek(pos, 4096).iter().all(|&v| v == 0) {
            self.mark(f64::NAN, true)
        }

        Some(p)
    }
}
fn finish_recovered(codec: Codec, framer: Framer, chunks: Vec<(u64, u64, u32)>) -> Option<Track> {
    let mut t = Track::new(codec, "recovered");
    t.nal = 4;
    framer.finish(&mut t, 25.)?;
    t.join(chunks);
    t.packets.iter().any(|p| p.key).then_some(t)
}
/// Pictures in media data without an index. This needs parameter sets among
/// the pictures, since those of the index are lost.
pub fn lengths(input: &mut Input, start: u64, end: u64) -> Option<Track> {
    let (mut pos, codec) = earliest(input, start, end)?;
    let mut framer = Framer::new(&codec)?;
    let mut chunks = vec![];
    let mut joined = 0u64;
    // Each unit becomes a piece of a stream with its length prefix.
    while pos + 6 < end {
        index::active()?;
        let head = input.peek(pos, 1 << 13).to_vec();
        if !plausible(&codec, &head) {
            let Some(p) = framer.next_unit(input, pos, end, &codec) else {
                break;
            };
            pos = p;
            continue;
        }
        let n = number(&head[..4]);
        if pos + 4 + n > end {
            break;
        }
        // The scanner sees start codes of the same length as the prefix.
        framer.unit(&head[4..head.len().min(4 + n as usize)], n)?;
        chunks.push((joined, pos, 4 + n as u32));
        joined += 4 + n;
        pos += 4 + n
    }
    finish_recovered(codec, framer, chunks)
}

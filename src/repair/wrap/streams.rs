//! Collect packet locations and timestamps when original stream headers are absent.
use crate::{
    binary::le,
    containers,
    demux::{Codec, Input, Track, mkv, number},
    index,
    repair::scan::Shape,
};
use std::ops::Range;
/// The packets of a stream without a description.
pub(super) struct Lost {
    pub(super) id: usize,
    pub(super) list: Vec<Range<u64>>,
    /// Times of the first and the last packet, if the file has any.
    pub(super) times: [f64; 2],
    pub(super) track: Track,
    /// How long the packets last, if they tell.
    pub(super) seconds: f64,
    /// The description from a damaged header.
    pub(super) form: Vec<u8>,
}

#[derive(Default)]
struct Collection {
    out: Vec<Lost>,
    clock: f64,
}
fn flash_skip(h: &[u8]) -> Option<u64> {
    Some(match (h[0], h[11] & 15, h[11] >> 4) {
        (9, 7 | 12, _) => 5,
        (9, ..) => 1,
        (8, _, 10) => 2,
        (8, ..) => 1,
        (18, ..) => 0,
        _ => return None,
    })
}
impl Collection {
    fn add(&mut self, id: usize, r: Range<u64>, time: f64) {
        let out = &mut self.out;
        match out.iter().position(|s| s.id == id) {
            Some(i) => {
                out[i].list.push(r);
                out[i].times[1] = time
            }
            None if out.len() < 32 => out.push(Lost {
                id,
                list: vec![r],
                times: [time; 2],
                track: Track::new(Codec::Other(String::new()), ""),
                seconds: 0.,
                form: vec![],
            }),
            None => (),
        }
    }
    fn matroska_block(&mut self, input: &mut Input, body: u64, end: u64) -> Option<()> {
        let b = input.peek(body, 16);
        let mut s = b;
        let whole = s.len();
        let id = containers::vint(&mut s, false)?;
        let head = (whole - s.len() + 3) as u64;
        let late = i16::from_be_bytes([*s.first()?, *s.get(1)?]) as f64;
        // Laced ones do not tell the codec as easily.
        if s.get(2)? & 6 == 0 && body + head < end {
            self.add(id, body + head..end, (self.clock + late) / 1000.)
        }
        Some(())
    }
    fn matroska(&mut self, input: &mut Input, mut pos: u64) -> Option<u64> {
        let (id, body, end) = mkv::header(input, pos).unwrap_or((0, 0, None));
        match (id, end) {
            // What is inside follows.
            (0x1f43b675 | 0xa0, _) => pos = body,
            (0xa3 | 0xa1, Some(end)) if end <= input.len => {
                self.matroska_block(input, body, end)?;
                pos = end
            }
            (0xe7, Some(end)) if end - body <= 8 => {
                self.clock = number(input.get(body, (end - body) as usize)?) as f64;
                pos = end
            }
            (0xab | 0xa7 | 0x9b | 0xfb | 0xec | 0xbf | 0x75a2 | 0x75a1, Some(e)) => pos = e,
            _ => {
                let mark = |b: &[u8]| b.starts_with(&[0x1f, 0x43, 0xb6, 0x75]);
                pos = match input.find(pos + 1, input.len, 4, mark) {
                    Some(p) => p,
                    None => return Some(input.len),
                }
            }
        }

        Some(pos)
    }
    fn avi(&mut self, input: &mut Input, mut pos: u64) -> Option<u64> {
        let h = input.peek(pos, 8).to_vec();
        let id = h
            .iter()
            .take(2)
            .fold(0, |a, v| a * 10 + v.wrapping_sub(48) as usize);
        let n = le(&h, 4)? as u64;
        if id > 99 || pos + 8 + n > input.len {
            return Some(input.len);
        }
        if n > 0 {
            self.add(id, pos + 8..pos + 8 + n, 0.)
        }
        pos += 8 + n.next_multiple_of(2);

        Some(pos)
    }
    fn flash(&mut self, input: &mut Input, mut pos: u64) -> u64 {
        let Some(h) = input.get(pos, 13).map(<[u8]>::to_vec) else {
            return input.len;
        };
        let n = number(&h[1..4]);
        let Some(skip) = flash_skip(&h) else {
            return input.len;
        };
        let settings = skip > 1 && h[12] == 0;
        if h[0] != 18 && !settings && n > skip && pos + 11 + n <= input.len {
            {
                let ms = (h[7] as u64) << 24 | number(&h[4..7]);
                self.add(
                    h[0] as usize,
                    pos + 11 + skip..pos + 11 + n,
                    ms as f64 / 1000.,
                )
            }
        }
        pos += 15 + n;

        pos
    }
}
/// Packets of the streams in a stretch without a header.
pub(super) fn streams(input: &mut Input, shape: Shape) -> Option<Vec<Lost>> {
    let mut collection = Collection::default();
    let mut pos = 0;
    let mut count = 0;
    while pos < input.len && count < 6000 {
        index::active()?;
        count += 1;

        pos = match shape {
            Shape::Matroska => collection.matroska(input, pos)?,
            Shape::Avi => collection.avi(input, pos)?,
            _ => collection.flash(input, pos),
        };
    }
    Some(collection.out)
}

#[test]
fn avi_recovery_skips_padding_and_stops_at_an_incomplete_chunk() {
    let bytes = b"00dc\x03\0\0\0abc\0\x30\x31wb\x02\0\0\0de00dc\x08\0\0\0f";
    let mut input = Input::new(Box::new(std::io::Cursor::new(bytes.to_vec()))).unwrap();
    let found = streams(&mut input, Shape::Avi).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!((found[0].id, found[1].id), (0, 1));
    assert_eq!(found[0].list.len(), 1);
    assert_eq!(found[0].list[0], 8..11);
    assert_eq!(found[1].list[0], 20..22);
}

#[test]
fn track_limit_still_accepts_packets_of_known_streams() {
    let mut known = Collection::default();
    for i in 0..33 {
        known.add(i, 0..1, 0.);
    }
    known.add(0, 5..6, 1.);
    assert_eq!(known.out.len(), 32);
    assert_eq!(known.out[0].times, [0., 1.]);
    assert_eq!(known.out[0].list, [0..1, 5..6]);
}

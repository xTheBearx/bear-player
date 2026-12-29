// Damaged streams and starts in the middle. Exact pictures of the same
// fixtures are compared in tests/avc.rs.
use super::*;

/// Decode base 64.
fn data(text: &str) -> Vec<u8> {
    let code = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digits: Vec<usize> = text
        .bytes()
        .filter_map(|c| code.iter().position(|&v| v == c))
        .collect();
    let mut out = vec![];
    for c in digits.chunks(4) {
        let v = c.iter().fold(0, |v, d| v << 6 | d) << (6 * (4 - c.len()));
        out.extend(
            [v >> 16, v >> 8, v]
                .map(|v| v as u8)
                .iter()
                .take(c.len() - 1),
        )
    }
    out
}
fn fixtures() -> Vec<Vec<u8>> {
    [
        include_str!("../../tests/fixtures/mixed.h264.b64"),
        include_str!("../../tests/fixtures/spatial.h264.b64"),
        include_str!("../../tests/fixtures/deep.h264.b64"),
        include_str!("../../tests/fixtures/full.h264.b64"),
        include_str!("../../tests/fixtures/exact.h264.b64"),
        include_str!("../../tests/fixtures/gray.h264.b64"),
    ]
    .map(data)
    .to_vec()
}
/// Units of every access unit and what the scanner says about them.
fn units(b: &[u8]) -> Vec<(Vec<Vec<u8>>, Option<scan::Position>)> {
    let mut d = Decoder::default();
    let mut out: Vec<(Vec<Vec<u8>>, Option<scan::Position>)> = vec![];
    let mut open = false;
    split(b, |nal| {
        let slice = matches!(nal.first().map(|v| v & 31), Some(1..=5));
        let position = d.scan(nal);
        if out.is_empty() || open && (position.is_some_and(|p| p.start) || !slice) {
            out.push((vec![], None));
            open = false
        }
        let last = out.last_mut().unwrap();
        last.0.push(nal.to_vec());
        if position.is_some_and(|p| p.start) {
            last.1 = position
        }
        open |= slice
    });
    out
}
fn join(units: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![];
    for u in units {
        out.extend([0, 0, 1]);
        out.extend(u)
    }
    out
}

#[test]
fn scanner_agrees_with_decoder() {
    for b in fixtures() {
        let units = units(&b);
        let mut d = Decoder::default();
        let mut m = Media::default();
        for (i, (nals, position)) in units.iter().enumerate() {
            let p = position.unwrap();
            d.packet(&mut m, &join(nals), 0).unwrap();
            assert_eq!((p.poc, p.hidden), (d.poc, d.hidden));
            assert!(!d.damaged && !d.hidden);
            assert_eq!((m.frames.len(), p.fresh), (i + 1, i == 0))
        }
    }
}

#[test]
fn damaged_streams() {
    // Flip bits and drop or shorten units. Nothing may panic, and recovery
    // delivers a picture for every access unit once pictures have begun.
    let mut seed = 77u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as usize >> 8
    };
    for b in fixtures() {
        let units = units(&b);
        for round in 0..20 {
            for recovery in [false, true] {
                let mut d = Decoder::default();
                let mut m = Media {
                    recovery,
                    ..Media::default()
                };
                for (i, (nals, _)) in units.iter().enumerate() {
                    let mut nals = nals.clone();
                    let k = nals.len() - 1;
                    if i > 0 || round % 4 == 0 {
                        let n = nals[k].len();
                        match next() % 5 {
                            0 => nals[k].truncate(next() % n),
                            1 if k > 0 => drop(nals.remove(k)),
                            2 | 3 => {
                                for _ in 0..1 + next() % 4 {
                                    nals[k][next() % n] ^= 1 << (next() % 8)
                                }
                            }
                            _ => (),
                        }
                    }
                    let before = m.frames.len();
                    let _ = d.packet(&mut m, &join(&nals), 0);
                    assert!(m.frames.len() <= before + 1);
                    if round % 7 == 6 && i == 2 {
                        d.reset()
                    }
                }
            }
        }
    }
}

#[test]
fn lost_slices_and_references() {
    let b = &fixtures()[0];
    let mut units = units(b);
    // Lose the second slice of a picture.
    assert!(units[2].0.len() > 1);
    units[2].0.pop();
    for recovery in [false, true] {
        let mut d = Decoder::default();
        let mut m = Media {
            recovery,
            ..Media::default()
        };
        for (i, (nals, _)) in units.iter().enumerate().take(3) {
            let done = d.packet(&mut m, &join(nals), 0);
            assert_eq!(done.is_some(), recovery || i < 2);
            assert_eq!(d.damaged, i == 2)
        }
    }
    // Lose a reference picture. Its successors are concealed.
    let mut d = Decoder::default();
    let mut m = Media::default();
    d.packet(&mut m, &join(&units[0].0), 0).unwrap();
    d.packet(&mut m, &join(&units[4].0), 0).unwrap();
    assert_eq!(m.frames.len(), 2);
}

/// Writes streams of flat macroblocks, two by two macroblocks per picture.
#[derive(Default)]
struct Writer {
    bits: Vec<bool>,
}
impl Writer {
    fn u(&mut self, n: u32, v: u32) -> &mut Self {
        self.bits.extend((0..n).rev().map(|i| v >> i & 1 != 0));
        self
    }
    /// Exp-Golomb codes.
    fn ue(&mut self, values: &[u32]) -> &mut Self {
        for v in values {
            let n = (v + 1).ilog2();
            self.u(n, 0).u(n + 1, v + 1);
        }
        self
    }
    /// Raw macroblock with one value for each plane.
    fn raw(&mut self, planes: [u32; 3], chroma: usize) -> &mut Self {
        self.ue(&[25]);
        while !self.bits.len().is_multiple_of(8) {
            self.bits.push(false)
        }
        for (k, v) in planes.into_iter().enumerate() {
            for _ in 0..if k == 0 { 256 } else { chroma } {
                self.u(8, v);
            }
        }
        self
    }
    /// Inter macroblock without motion or residual.
    fn inter(&mut self, reference: u32) -> &mut Self {
        self.ue(&[0, 0, reference, 0, 0, 0])
    }
    fn unit(&mut self, head: u8) -> Vec<u8> {
        self.bits.push(true);
        let mut out = vec![0, 0, 1, head];
        let mut zeros = 0;
        for c in self.bits.chunks(8) {
            let v = (0..8).fold(0, |v, i| {
                v << 1 | c.get(i).copied().unwrap_or_default() as u8
            });
            if zeros == 2 && v < 4 {
                out.push(3);
                zeros = 0
            }
            out.push(v);
            zeros = if v == 0 { zeros + 1 } else { 0 }
        }
        self.bits.clear();
        out
    }
}
/// Parameter sets. `groups` holds the macroblock group syntax.
fn sets(profile: u32, separate: bool, gaps: bool, fields: bool, groups: &[u32]) -> Vec<u8> {
    let mut w = Writer::default();
    w.u(8, profile).u(8, 0).u(8, 30).ue(&[0]);
    if profile == 244 {
        w.ue(&[3]).u(1, separate as u32).ue(&[0, 0]).u(2, 0);
    }
    // Order counts of type two follow the frame numbers.
    w.ue(&[0, 2, 4]).u(1, gaps as u32).ue(&[1, !fields as u32]);
    w.u(1, !fields as u32);
    if fields {
        w.u(1, 0);
    }
    w.u(3, 4);
    let mut out = w.unit(0x67);
    w.ue(&[0, 0]).u(2, 0).ue(groups);
    // Deblocking control and redundant slices are present.
    w.ue(&[3, 0]).u(3, 0).ue(&[0, 0, 0]).u(3, 5);
    out.extend(w.unit(0x68));
    out
}
/// Slice header with four active references. `marks` is the memory
/// management syntax and `edits` the modification of the reference list.
struct Slice<'a> {
    first: u32,
    number: u32,
    inter: bool,
    /// Colour plane or field syntax.
    extra: (u32, u32),
    side: (u32, u32),
    redundant: u32,
    edits: &'a [u32],
    marks: &'a [u32],
}
const SLICE: Slice = Slice {
    first: 0,
    number: 0,
    inter: false,
    extra: (0, 0),
    side: (0, 0),
    redundant: 0,
    edits: &[],
    marks: &[],
};
impl Slice<'_> {
    fn unit(&self, body: impl Fn(&mut Writer)) -> Vec<u8> {
        let mut w = Writer::default();
        let idr = self.number == 0;
        w.ue(&[self.first, if self.inter { 5 } else { 7 }, 0]);
        w.u(self.extra.0, self.extra.1)
            .u(4, self.number)
            .u(self.side.0, self.side.1);
        if idr {
            w.ue(&[0]);
        }
        w.ue(&[self.redundant]);
        if self.inter {
            w.u(1, 0);
            w.u(1, !self.edits.is_empty() as u32).ue(self.edits);
        }
        if idr {
            w.u(2, 0);
        } else {
            w.u(1, !self.marks.is_empty() as u32).ue(self.marks);
        }
        // Quantizer difference, then no deblocking.
        w.ue(&[0, 1]);
        body(&mut w);
        w.unit(if idr { 0x65 } else { 0x61 })
    }
}
fn gray(w: &mut Writer, level: u32) {
    for _ in 0..4 {
        w.raw([level, 128, 128], 64);
    }
}
fn run(packets: &[Vec<u8>]) -> (Vec<std::sync::Arc<[u8]>>, Vec<bool>) {
    let mut d = Decoder::default();
    let mut m = Media::default();
    let mut damaged = vec![];
    for p in packets {
        d.packet(&mut m, p, 0).unwrap();
        damaged.push(d.damaged)
    }
    (m.frames.iter().map(|f| f[..].into()).collect(), damaged)
}

#[test]
fn long_term_references() {
    let intra = |number| Slice { number, ..SLICE };
    let mut first = sets(66, false, false, false, &[0]);
    first.extend(intra(0).unit(|w| gray(w, 50)));
    let mut packets = vec![first];
    // Keep the first picture as long-term reference zero.
    let keep = Slice {
        marks: &[4, 1, 3, 0, 0, 0],
        ..intra(1)
    };
    packets.push(keep.unit(|w| gray(w, 90)));
    for i in 2..7 {
        packets.push(intra(i).unit(|w| gray(w, 90 + 10 * i)))
    }
    // Three short-term references come first in the list.
    let inter = Slice {
        inter: true,
        ..intra(7)
    };
    packets.push(inter.unit(|w| {
        (0..4).for_each(|k| {
            w.inter(k);
        })
    }));
    let moved = Slice {
        inter: true,
        edits: &[2, 0, 3],
        ..intra(8)
    };
    packets.push(moved.unit(|w| {
        (0..4).for_each(|_| {
            w.inter(0);
        })
    }));
    let (frames, damaged) = run(&packets);
    assert!(!damaged.contains(&true));
    assert_eq!(frames[8], frames[0]);
    // Every macroblock used another reference.
    let at = |f: &[u8], x: usize, y: usize| f[(y * 32 + x) * 3];
    for (k, from) in [6, 5, 4, 0].into_iter().enumerate() {
        let (x, y) = (k % 2 * 16 + 8, k / 2 * 16 + 8);
        assert_eq!(at(&frames[7], x, y), at(&frames[from], x, y))
    }
}

#[test]
fn frame_number_gaps() {
    for gaps in [false, true] {
        let mut first = sets(66, false, gaps, false, &[0]);
        first.extend(SLICE.unit(|w| gray(w, 50)));
        let second = Slice { number: 1, ..SLICE }.unit(|w| gray(w, 90));
        // Pictures two and three do not exist.
        let third = Slice {
            number: 4,
            inter: true,
            ..SLICE
        };
        let third = third.unit(|w| {
            (0..4).for_each(|k| {
                w.inter(2 + k % 2);
            })
        });
        let (frames, damaged) = run(&[first, second, third]);
        let at = |f: &[u8], x: usize| f[(8 * 32 + x) * 3];
        assert_eq!(at(&frames[2], 8), at(&frames[1], 8));
        assert_eq!(at(&frames[2], 24), at(&frames[0], 24));
        assert_eq!(damaged, [false, false, !gaps])
    }
}

#[test]
fn slice_groups_in_any_order() {
    // Dispersed groups. The second one comes first, followed by a redundant
    // slice with other contents.
    let mut mixed = sets(66, false, false, false, &[1, 1]);
    let part = |first, redundant, levels: [u32; 2]| {
        let s = Slice {
            first,
            redundant,
            ..SLICE
        };
        s.unit(|w| {
            levels.iter().for_each(|&v| {
                w.raw([v, 128, 128], 64);
            })
        })
    };
    mixed.extend(part(1, 0, [80, 110]));
    mixed.extend(part(0, 0, [50, 140]));
    mixed.extend(part(0, 1, [200, 200]));
    let mut plain = sets(66, false, false, false, &[0]);
    plain.extend(SLICE.unit(|w| {
        for v in [50, 80, 110, 140] {
            w.raw([v, 128, 128], 64);
        }
    }));
    assert_eq!(run(&[mixed]).0, run(&[plain]).0)
}

#[test]
fn separate_colour_planes() {
    let levels = [70, 100, 150];
    let mut split = sets(244, true, false, false, &[0]);
    for k in [2, 0, 1] {
        let s = Slice {
            extra: (2, k),
            ..SLICE
        };
        split.extend(s.unit(|w| {
            for _ in 0..4 {
                w.raw([levels[k as usize], 0, 0], 0);
            }
        }))
    }
    let mut joint = sets(244, false, false, false, &[0]);
    joint.extend(SLICE.unit(|w| {
        for _ in 0..4 {
            w.raw(levels, 256);
        }
    }));
    assert_eq!(run(&[split]).0, run(&[joint]).0)
}

#[test]
fn single_and_paired_fields() {
    let field = |number, side, levels: [u32; 2]| {
        let s = Slice {
            number,
            side,
            ..SLICE
        };
        s.unit(|w| {
            levels.iter().for_each(|&v| {
                w.raw([v, 128, 128], 64);
            })
        })
    };
    let mut first = sets(77, false, false, true, &[0]);
    first.extend(field(0, (2, 2), [50, 90]));
    // The lone top field is followed by a pair.
    let mut pair = field(1, (2, 2), [50, 90]);
    pair.extend(field(1, (2, 3), [120, 160]));
    let (frames, _) = run(&[first, pair]);
    assert_eq!(frames.len(), 2);
    for y in 0..32 {
        let line = |f: usize, y: usize| &frames[f][y * 96..][..96];
        assert_eq!(line(0, y), line(0, y & !1));
        assert_eq!(line(0, y & !1), line(1, y & !1));
        assert_ne!(line(1, y & !1), line(1, y | 1))
    }
}

#[test]
fn group_maps() {
    let b = &fixtures()[4];
    let mut sps = None;
    split(b, |nal| {
        if nal[0] & 31 == 7 {
            let mut data = vec![];
            read::unescape(&nal[1..], &mut data);
            sps = Sps::parse(&mut Reader::new(&data)).map(|v| v.1)
        }
    });
    let mut sps = sps.unwrap();
    (sps.cols, sps.rows, sps.frame_only) = (4, 3, true);
    let groups = |kind, reverse| params::Groups {
        count: 2,
        kind,
        runs: vec![3, 2],
        boxes: vec![(1, 6)],
        reverse,
        rate: 2,
        ids: vec![1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1],
    };
    for (kind, reverse, cycle, map) in [
        (0, false, 0, [0, 0, 0, 1, 1, 0, 0, 0, 1, 1, 0, 0]),
        (1, false, 0, [0, 1, 0, 1, 1, 0, 1, 0, 0, 1, 0, 1]),
        (2, false, 0, [1, 0, 0, 1, 1, 0, 0, 1, 1, 1, 1, 1]),
        // Box out from the middle, clockwise.
        (3, false, 2, [1, 0, 0, 1, 1, 0, 0, 1, 1, 1, 1, 1]),
        (4, false, 1, [0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]),
        (4, true, 1, [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0]),
        (5, false, 2, [0, 0, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1]),
        (6, false, 0, [1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1]),
    ] {
        let out = groups(kind, reverse).map(&sps, false, cycle);
        assert_eq!(out, map, "type {kind}")
    }
}

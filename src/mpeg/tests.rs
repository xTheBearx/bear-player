//! MPEG picture order, recovery and interlaced decoding cases.

use super::*;
/// What the headers of an access unit say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Unit {
    /// 1 for I, 2 for P and 3 for B pictures.
    kind: usize,
    temporal_reference: usize,
    /// The first picture is a field.
    field: bool,
    /// A sequence header precedes the picture.
    sequence: bool,
}
fn unit(data: &[u8]) -> Option<Unit> {
    let mut found: Option<Unit> = None;
    let mut sequence = false;
    let mut pos = start_code(data, 0)?;
    loop {
        let b = &data[pos + 4..];
        match (data[pos + 3], &mut found) {
            (179, _) => sequence = true,
            (0, None) => {
                found = Some(Unit {
                    kind: (*b.get(1)? >> 3 & 7) as usize,
                    temporal_reference: (b[0] as usize) << 2 | b[1] as usize >> 6,
                    field: false,
                    sequence,
                })
            }
            (181, Some(u)) if b.first()? >> 4 == 8 => {
                u.field = b.get(2)? & 3 != 3;
                return found;
            }
            (0..=175, Some(_)) => return found,
            _ => (),
        }
        match start_code(data, pos + 3) {
            Some(p) => pos = p,
            None => return found,
        }
    }
}
fn decode(m: &mut Media, data: &[u8]) -> Option<()> {
    let mut r = std::io::Cursor::new(data);
    let mut s = Indexed::scan(&mut r)?;
    let mut frames = vec![];
    for i in 0..s.count() {
        s.load(&mut r, m, i)?;
        frames.append(&mut m.frames);
        if frames.len() * m.w * m.h * 3 > crate::binary::LIMIT {
            return None;
        }
    }
    m.frames = frames;
    Some(())
}
// Five interlaced 4:2:2 pictures with B pictures, alternate scan, the
// non-linear quantiser and the second intra table.
fn sample() -> Vec<u8> {
    crate::codec_tests::fixture(include_str!("../../tests/fixtures/interlaced.m2v.b64"))
}
fn units(data: &[u8]) -> Vec<&[u8]> {
    let mut cuts = vec![0];
    let mut at = 0;
    let mut lead = None;
    while let Some(p) = start_code(data, at) {
        match data[p + 3] {
            179 | 184 => {
                lead.get_or_insert(p);
            }
            0 => cuts.push(lead.take().unwrap_or(p)),
            _ => (),
        }
        at = p + 3
    }
    cuts.push(data.len());
    cuts.dedup();
    cuts.windows(2).map(|w| &data[w[0]..w[1]]).collect()
}
fn digest(d: &Decoder) -> u32 {
    let s = d.sequence.as_ref().unwrap();
    let data = Decoder::visible(s, d.last.as_ref().unwrap());
    (0..)
        .zip(&data)
        .fold(0u32, |a, (i, &v)| a.wrapping_add((i % 251 + 1) * v as u32))
}
#[test]
fn interlaced_tools_and_single_units() {
    let data = sample();
    let units = units(&data);
    let kinds: Vec<_> = units.iter().map(|u| unit(u).unwrap()).collect();
    assert_eq!(
        kinds.iter().map(|u| u.kind).collect::<Vec<_>>(),
        [1, 2, 3, 3, 2]
    );
    assert!(kinds[0].sequence && !kinds[1].sequence && !kinds[0].field);
    // Digests of the reference decoder, in display order.
    let expected = [82216686, 82277244, 82197785, 82239399, 82108167];
    let mut d = Decoder::default();
    let mut m = Media::default();
    let mut shown = [0; 5];
    for (u, k) in units.iter().zip(&kinds) {
        d.picture(&mut m, u).unwrap();
        shown[k.temporal_reference] = digest(&d);
    }
    assert_eq!(shown, expected);
    assert_eq!((m.w, m.h, m.frames.len(), m.recovered), (48, 64, 5, 0));
    // A stream entered at a predicted picture waits for an intra one.
    d.reset();
    assert!(d.picture(&mut m, units[2]).is_none());
    d.picture(&mut m, units[0]).unwrap();
    assert_random_access(&data)
}
fn assert_random_access(data: &[u8]) {
    // The same pictures in display order with random access.
    let mut whole = Media::default();
    decode(&mut whole, data).unwrap();
    assert_eq!(whole.frames.len(), 5);
    let mut r = std::io::Cursor::new(data);
    let mut s = Indexed::scan(&mut r).unwrap();
    let mut one = Media::default();
    for i in [4, 1, 3, 0, 2] {
        s.load(&mut r, &mut one, i).unwrap();
        assert_eq!(one.frames[0], whole.frames[i]);
    }
}
/// Headers may come again after some slices, with other contents.
#[test]
fn headers_between_slices() {
    let data = sample();
    let units = units(&data);
    let (size, coding) = modified_headers(&data);
    for unit in &units {
        let slices: Vec<_> = (0..unit.len() - 4)
            .filter(|&i| unit[i..].starts_with(&[0, 0, 1]) && (1..175).contains(&unit[i + 3]))
            .collect();
        for &at in &slices {
            let mut heads = vec![size.clone()];
            for structure in 0..4 {
                let mut c = coding.clone();
                c[6] = c[6] & !3 | structure;
                heads.push(c)
            }
            for head in heads {
                let bad = [&unit[..at], &head, &unit[at..]].concat();
                let mut d = Decoder::default();
                let mut m = Media::default();
                let _ = d.picture(&mut m, units[0]);
                let _ = d.picture(&mut m, &bad);
                let _ = d.picture(&mut m, units[1]);
            }
        }
    }
}
fn modified_headers(data: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let first = |code: &[u8]| {
        let at = data.windows(code.len()).position(|w| w == code).unwrap();
        let end = start_code(data, at + 3).unwrap();
        data[at..end].to_vec()
    };
    // The size, and the coding extension of a picture.
    let mut size = first(&[0, 0, 1, 179]);
    size[4] ^= 9;
    let coding = first(&[0, 0, 1, 181, 0x8f]);
    (size, coding)
}
#[test]
fn damage_is_concealed() {
    let data = sample();
    let mut seed = 7u32;
    for _ in 0..300 {
        let mut bad = data.clone();
        for _ in 0..4 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let at = seed as usize / 7 % bad.len();
            bad[at] = (seed >> 24) as u8
        }
        bad.truncate(bad.len() - (seed >> 8) as usize % 900);
        let mut d = Decoder::default();
        let mut m = Media::default();
        for u in units(&bad) {
            let _ = d.picture(&mut m, u);
            unit(u);
        }
        let _ = decode(&mut Media::default(), &bad);
    }
    missing_slice(&data)
}
fn missing_slice(data: &[u8]) {
    // A missing slice leaves the rest of the picture.
    let at = start_code(data, 0).unwrap();
    let slice = (at..data.len())
        .find(|&i| data[i..].starts_with(&[0, 0, 1, 2]))
        .unwrap();
    let end = start_code(data, slice + 3).unwrap();
    let mut bad = data.to_vec();
    bad.drain(slice..end);
    let mut m = Media::default();
    Decoder::default().picture(&mut m, units(&bad)[0]).unwrap();
    assert_eq!((m.frames.len(), m.recovered), (1, 1));
}

#[test]
fn reference_checks_distinguish_closed_and_open_leading_frames() {
    let mut decoder = Decoder::default();
    decoder.p.kind = 1;
    assert!(decoder.require_references().is_some());
    decoder.p.kind = 2;
    assert!(decoder.require_references().is_none());
    let data = sample();
    decoder
        .picture(&mut Media::default(), units(&data)[0])
        .unwrap();
    decoder.p.kind = 3;
    decoder.closed = false;
    assert!(decoder.require_references().is_none());
    decoder.closed = true;
    assert!(decoder.require_references().is_some());
    assert!(Arc::ptr_eq(
        decoder.refs[0].as_ref().unwrap(),
        decoder.refs[1].as_ref().unwrap()
    ));
}

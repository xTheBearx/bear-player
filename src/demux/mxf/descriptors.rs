//! Map MXF picture labels, private headers and uncompressed pixel layouts.
use super::*;
/// Codec of the pictures from their description and the first of them.
pub(super) fn pictures(about: Option<&Set>, b: &[u8]) -> (Codec, Vec<u8>, &'static str) {
    let coding = label(about, 0x3201);
    let container = label(about, 0x3004);
    let named = |c| (c, vec![], "");
    if tape::begins(b) && tape::system(b, None).is_some() {
        return named(Codec::Dv);
    }
    if vc3::header(b).is_some() {
        return named(Codec::Dnx);
    }
    if b.get(4..8) == Some(b"icpf") {
        let list = [b"apco", b"apcs", b"apcn", b"apch", b"ap4h", b"ap4x"];
        let name = match coding {
            [4, 1, 2, 2, 3, 6, n @ 1..=6, _] => list[n as usize - 1].to_vec(),
            _ => vec![],
        };
        return (Codec::Prores, name, "");
    }
    if b.starts_with(&[0xff, 0x4f, 0xff, 0x51]) {
        return named(Codec::Other("JPEG 2000".into()));
    }

    coded(about, b, coding, container)
}
fn coded(
    about: Option<&Set>,
    b: &[u8],
    coding: [u8; 8],
    container: [u8; 8],
) -> (Codec, Vec<u8>, &'static str) {
    let named = |c| (c, vec![], "");
    let mut codes = b.windows(4).take(64).filter(|w| w[..3] == [0, 0, 1]);
    let first = codes.next().map(|w| w[3]);
    let hevc = container[..4] == [0x0e, 0x15, 0, 4] || raw::is_hevc(b);
    match (coding, first) {
        ([4, 1, 2, 2, 1, 0x20, ..], _) | (_, Some(0xb0 | 0xb5)) => mpeg4(about, b),
        ([4, 1, 2, 2, 1, 0x31 | 0x32, ..], _) => named(Codec::Avc),
        (_, Some(0 | 0xb3 | 0xb8)) => named(Codec::Mpeg),
        (_, Some(_)) if hevc => named(Codec::Hevc),
        _ => identified(coding).map_or_else(|| fallback(about, coding, container, first), named),
    }
}
fn identified(coding: [u8; 8]) -> Option<Codec> {
    Some(match coding {
        [4, 1, 2, 2, 1, ..] => Codec::Mpeg,
        [4, 1, 2, 2, 2, ..] => Codec::Dv,
        [4, 1, 2, 2, 3, 1, ..] => Codec::Other("JPEG 2000".into()),
        [4, 1, 2, 2, 3, 2, ..] | [4, 1, 2, 2, 0x71, ..] => Codec::Dnx,
        [4, 1, 2, 2, 3, 6, ..] => Codec::Prores,
        [4, 1, 2, 2, 3, 9, ..] => Codec::Other("FFV1".into()),
        [4, 1, 2, 2, 4, ..] => Codec::Vc1,
        _ => return None,
    })
}
fn fallback(
    about: Option<&Set>,
    coding: [u8; 8],
    container: [u8; 8],
    first: Option<u8>,
) -> (Codec, Vec<u8>, &'static str) {
    let named = |c| (c, vec![], "");
    match first {
        Some(_) if container[5] == 0x10 => named(Codec::Avc),
        Some(_) if container[5] == 4 => named(Codec::Mpeg),
        // Nothing but the bytes themselves tell the codec.
        Some(v) if about.is_none() && matches!(v & 31, 1 | 5..=9) => named(Codec::Avc),
        _ => plain(about, coding, container),
    }
}

fn mpeg4(about: Option<&Set>, b: &[u8]) -> (Codec, Vec<u8>, &'static str) {
    // The headers stand in front of the first picture.
    let end = b.windows(4).position(|w| w == [0, 0, 1, 0xb6]);
    let mut head = b[..end.unwrap_or(0)].to_vec();
    let layer = |b: &[u8]| b.windows(4).any(|w| w[..3] == [0, 0, 1] && w[3] >> 4 == 2);
    // Cameras of Sony keep them in the description. A height of 288 is
    // a start code as well, but nothing follows it.
    let mut known = about.into_iter().flat_map(|a| a.values.values());
    if !layer(&head)
        && let Some(b) = known.find(|b| b.len() > 8 && b.starts_with(&[0, 0, 1]) && layer(b))
    {
        head = b.clone()
    }
    (Codec::Mpeg4(Flavour::Mpeg4([0; 4])), head, "")
}
/// Uncompressed pictures.
fn plain(
    about: Option<&Set>,
    coding: [u8; 8],
    container: [u8; 8],
) -> (Codec, Vec<u8>, &'static str) {
    let word = |tag| about.and_then(|a| a.word(tag));
    let avid = coding[0] == 0x0e;
    let raw = container[5] == 5 || coding[..4] == [4, 1, 2, 1] || avid;
    if let Some(layout) = about.and_then(|a| a.get(0x3401)).filter(|b| b.len() == 16) {
        if let Some(four) = pixel_format(layout) {
            return (Codec::Raw(four), vec![], "");
        }
    } else if raw && word(0x3302).unwrap_or(2) == 2 {
        let four = match (coding, word(0x3301)) {
            ([4, 1, 2, 1, 1, 2, 2, _], _) | (_, Some(10)) => *b"v210",
            ([4, 1, 2, 1, 1, 2, 1, 2], _) => *b"YUY2",
            _ => *b"UYVY",
        };
        return (Codec::Raw(four), vec![], "");
    }
    let name = match raw {
        true => "Unusual uncompressed video",
        _ => "Unknown video",
    };
    (Codec::Other(name.into()), vec![], "")
}

fn pixel_format(layout: &[u8]) -> Option<[u8; 4]> {
    let end = layout.chunks(2).position(|p| p[0] == 0).unwrap_or(8);
    match &layout[..2 * end] {
        [b'R', 8, b'G', 8, b'B', 8] => Some(*b"RGB3"),
        [b'B', 8, b'G', 8, b'R', 8] => Some(*b"BGR3"),
        [b'R', 8, b'G', 8, b'B', 8, b'A' | b'F', 8] => Some(*b"RGBA"),
        [b'B', 8, b'G', 8, b'R', 8, b'A' | b'F', 8] => Some(*b"BGRA"),
        [b'A' | b'F', 8, b'R', 8, b'G', 8, b'B', 8] => Some(*b"ARGB"),
        [b'A' | b'F', 8, b'B', 8, b'G', 8, b'R', 8] => Some(*b"ABGR"),
        [b'A' | b'Y', 8] => Some(*b"Y800"),
        _ => None,
    }
}
/// Bytes of an uncompressed picture.
pub(super) fn measure(four: &[u8; 4], w: usize, h: usize) -> usize {
    match four {
        b"RGB3" | b"BGR3" => w * h * 3,
        b"RGBA" | b"BGRA" | b"ARGB" | b"ABGR" => w * h * 4,
        b"Y800" => w * h,
        b"v210" => w.div_ceil(48) * 128 * h,
        _ => w.next_multiple_of(2) * 2 * h,
    }
}
/// Colours in the numbers of ITU-T H.273.
pub(super) fn signal(about: &Set) -> Option<Signal> {
    let code = |tag, group, list: &[usize]| {
        let l = label(Some(about), tag);
        let known = l[..5] == [4, 1, 1, 1, group];
        let v = known.then(|| list.get((l[5] as usize).wrapping_sub(1)));
        v.flatten().copied().unwrap_or(2)
    };
    let mut s = Signal {
        primaries: code(0x3219, 3, &[6, 5, 1, 9, 10, 12, 2, 10, 2, 11]),
        transfer: code(0x3210, 1, &[4, 1, 7, 1, 12, 8, 17, 11, 14, 16, 18]),
        matrix: code(0x321a, 2, &[5, 1, 7, 8, 0, 9]),
        full: false,
    };
    let bits = about.word(0x3301).filter(|n| (8..=16).contains(n));
    if let (Some(bits), Some(0), Some(white)) = (bits, about.word(0x3304), about.word(0x3305)) {
        s.full = white + 1 == 1 << bits
    }
    (s.primaries != 2 || s.transfer != 2 || s.matrix != 2 || s.full).then_some(s)
}

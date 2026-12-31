//! Tests of the VP8, VP9 and AV1 decoders with small streams.
use super::*;

/// The three decoders behind one interface.
enum Any {
    Vp8(Box<vp8::Decoder>),
    Vp9(Box<vp9::Decoder>),
    Av1(Box<av1::Decoder>),
}
impl Any {
    fn new(fourcc: &[u8]) -> Self {
        match fourcc {
            b"VP80" => Self::Vp8(Default::default()),
            b"VP90" => Self::Vp9(Default::default()),
            _ => Self::Av1(Default::default()),
        }
    }
    fn packet(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        match self {
            Self::Vp8(d) => d.frame(m, data),
            Self::Vp9(d) => d.packet(m, data),
            Self::Av1(d) => d.packet(m, data),
        }
    }
    fn hidden(&self) -> bool {
        match self {
            Self::Vp8(d) => d.hidden,
            Self::Vp9(d) => d.hidden,
            Self::Av1(d) => d.hidden,
        }
    }
    fn reset(&mut self) {
        match self {
            Self::Vp8(d) => d.reset(),
            Self::Vp9(d) => d.reset(),
            Self::Av1(d) => d.reset(),
        }
    }
    fn key(&self, data: &[u8]) -> Option<bool> {
        match self {
            Self::Vp8(_) => vp8::key(data),
            Self::Vp9(_) => vp9::key(data),
            Self::Av1(_) => av1::key(data),
        }
    }
}
/// Codec and packets of an IVF file.
fn packets(b: &[u8]) -> (&[u8], Vec<&[u8]>) {
    let mut out = vec![];
    let mut at = 32;
    while let Some(head) = b.get(at..at + 12) {
        let n = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
        out.push(&b[at + 12..][..n]);
        at += 12 + n;
    }
    (&b[8..12], out)
}
/// Decode packets, returning the pictures.
fn play(d: &mut Any, m: &mut Media, packets: &[&[u8]]) -> Vec<Vec<u8>> {
    let mut out = vec![];
    for p in packets {
        let ok = d.packet(m, p).is_some();
        assert!(m.frames.len() <= 1);
        assert!(!ok || d.hidden() != (m.frames.len() == 1));
        out.extend(m.frames.drain(..).map(|f| f.to_vec()));
    }
    out
}
fn generator() -> impl FnMut(usize) -> usize {
    let mut seed = 1u32;
    move |n: usize| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize % n.max(1)
    }
}
fn damage_headers(bad: &mut [Vec<u8>], random: &mut impl FnMut(usize) -> usize) {
    // Mostly headers.
    let i = random(bad.len());
    let n = bad[i].len().min(24);
    for _ in 0..=random(3) {
        bad[i][random(n)] ^= 1 << random(8);
    }
}
fn damage_batch(
    round: u32,
    bad: &mut Vec<Vec<u8>>,
    random: &mut impl FnMut(usize) -> usize,
    d: &mut Any,
) {
    match round % 4 {
        0 => {
            let i = random(bad.len());
            let n = random(bad[i].len());
            bad[i].truncate(n);
        }
        1 => {
            bad.remove(0);
            if random(2) == 0 {
                d.reset();
            }
        }
        2 => damage_headers(bad, random),
        _ => {
            for p in bad {
                let n = p.len();
                p[random(n)] = random(256) as u8;
            }
        }
    }
}
/// Damage packets in many ways. Nothing may panic, and decoding from the
/// first packet again has to give the right pictures.
fn damage(file: &[u8], rounds: u32) {
    let (codec, good) = packets(file);
    let (mut d, mut m) = (Any::new(codec), Media::default());
    assert_eq!(d.key(good[0]), Some(true));
    let expected = play(&mut d, &mut m, &good);
    let mut random = generator();
    for round in 0..rounds {
        let mut bad: Vec<Vec<u8>> = good.iter().map(|p| p.to_vec()).collect();
        damage_batch(round, &mut bad, &mut random, &mut d);
        for p in &bad {
            let _ = d.packet(&mut m, p);
            let _ = d.key(p);
            m.frames.clear();
        }
        if round % 8 == 7 {
            assert!(play(&mut d, &mut m, &good) == expected, "round {round}");
        }
    }
}
pub(crate) fn fixture(text: &str) -> Vec<u8> {
    let digits = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let values: Vec<u32> = text
        .bytes()
        .filter_map(|c| digits.iter().position(|&d| d == c))
        .map(|v| v as u32)
        .collect();
    let mut out = vec![];
    for v in values.chunks(4) {
        let n = v.iter().fold(0, |n, v| n << 6 | v) << (6 * (4 - v.len()));
        out.extend_from_slice(&n.to_be_bytes()[1..v.len()]);
    }
    out
}
macro_rules! damaged {
    ($($test:ident $file:literal)*) => {$(
        #[test]
        fn $test() {
            damage(&fixture(include_str!(concat!("../tests/fixtures/", $file, ".ivf.b64"))), 40);
        }
    )*};
}
damaged! {
    damaged_vp8 "vp8"
    damaged_vp9 "vp9-realtime"
    damaged_vp9_440 "vp9-440"
    damaged_av1 "av1-svt"
    damaged_av1_tiles "av1-tiles"
    damaged_av1_superres "av1-superres"
}
#[test]
fn taps_keep_sums_small() {
    // Needed by `simd::sums8`.
    let all = vp8::taps().chain(vp9::taps()).chain(av1::taps());
    for f in all {
        assert_eq!(f.iter().sum::<i16>(), 128);
        assert!(f.iter().map(|v| v.abs()).sum::<i16>() < 255, "{f:?}");
    }
}
fn oversized_av1() -> Vec<u8> {
    // A reduced still picture header with sizes of 65536, then a frame.
    let bits = format!("000 1 1 00000 1111 1111 {:1<32} {:0<30}", "", "");
    let bits: Vec<bool> = bits
        .chars()
        .filter(|&c| c != ' ')
        .map(|c| c == '1')
        .collect();
    let mut one = vec![0x0a, bits.len().div_ceil(8) as u8];
    one.extend(bits.chunks(8).map(|v| {
        let byte = v.iter().fold(0, |n, &b| n << 1 | b as u8);
        byte << (8 - v.len())
    }));
    // Uniform tiles of zeroes, enough to get to the planes.
    one.extend([0x32, 0xb0, 9, 0x10]);
    one.resize(one.len() + 1199, 0);
    one
}
#[test]
fn refuses_enormous_pictures() {
    // VP8 with 16383x16383 and VP9 with 65536x65536 samples.
    let mut m = Media::default();
    let eight = [0x10, 2, 0, 157, 1, 42, 255, 63, 255, 63, 0, 0, 0, 0, 0, 0];
    let mut d = Any::new(b"VP80");
    assert_eq!(d.key(&eight), Some(true));
    assert!(d.packet(&mut m, &eight).is_none());
    // Marker, sync code, colour space 1, then both sizes.
    let nine = [
        0x82, 0x49, 0x83, 0x42, 0x2f, 0xff, 0xff, 0xff, 0xf0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let mut d = Any::new(b"VP90");
    assert_eq!(d.key(&nine), Some(true));
    assert!(d.packet(&mut m, &nine).is_none());
    let one = oversized_av1();
    let mut d = Any::new(b"AV01");
    assert_eq!(d.key(&one), Some(true));
    assert!(d.packet(&mut m, &one).is_none());
}
#[test]
fn starts_again_after_a_gap() {
    for text in [
        include_str!("../tests/fixtures/vp8.ivf.b64"),
        include_str!("../tests/fixtures/vp9-realtime.ivf.b64"),
        include_str!("../tests/fixtures/av1-svt.ivf.b64"),
    ] {
        let file = fixture(text);
        let (codec, list) = packets(&file);
        let (mut d, mut m) = (Any::new(codec), Media::default());
        // Nothing can be predicted without references.
        assert_eq!(d.key(list[1]), Some(false));
        assert!(d.packet(&mut m, list[1]).is_none());
        let expected = play(&mut d, &mut m, &list);
        d.reset();
        assert!(d.packet(&mut m, list[1]).is_none());
        assert!(m.frames.is_empty());
        assert!(play(&mut d, &mut m, &list) == expected);
    }
}
/// The video track of a small file with its packets.
pub(crate) fn movie(text: &str) -> (demux::Track, Vec<Vec<u8>>) {
    let file = std::io::Cursor::new(fixture(text));
    let mut input = demux::Input::new(Box::new(file)).unwrap();
    let mut layout = demux::open(&mut input, "a", false).unwrap().unwrap();
    let t = layout.tracks.remove(0);
    let list = t.packets.iter();
    let packets = list.map(|p| t.data(&mut input, p).unwrap()).collect();
    (t, packets)
}
fn start(t: &demux::Track, recovery: bool) -> (Media, codec::Picture) {
    let mut m = Media {
        w: t.size[0],
        h: t.size[1],
        recovery,
        ..Default::default()
    };
    let d = codec::Picture::new(&mut m, t).unwrap();
    (m, d)
}
fn hurt_packet(mut p: Vec<u8>, round: usize, random: &mut impl FnMut(usize) -> usize) -> Vec<u8> {
    match round % 3 {
        0 => p.truncate(random(p.len())),
        1 => {
            // Headers above all.
            let n = random(p.len().min(40));
            p[n] ^= 1 << random(8)
        }
        _ => {
            for _ in 0..4 {
                let n = random(p.len());
                p[n] = random(256) as u8
            }
        }
    }
    p
}
fn hurt_setup(t: &demux::Track, first: &[u8], random: &mut impl FnMut(usize) -> usize) {
    // The setup of the stream itself.
    let mut bad = t.clone();
    if !bad.private.is_empty() {
        let n = random(bad.private.len());
        bad.private[n] ^= 1 << random(8);
        let mut m = Media {
            w: t.size[0],
            h: t.size[1],
            ..Default::default()
        };
        if let Some(mut d) = codec::Picture::new(&mut m, &bad) {
            d.packet(&mut m, first);
        }
    }
}
/// Pictures of a small file. Damaged copies of it must not cause a panic.
pub(crate) fn hurt(text: &str, rounds: usize) -> Vec<Vec<u8>> {
    let (t, packets) = movie(text);
    let (mut m, mut d) = start(&t, false);
    for p in &packets {
        assert_eq!(d.packet(&mut m, p), Some(true))
    }
    let good = m.frames;
    let mut random = generator();
    for round in 0..rounds {
        let (mut m, mut d) = start(&t, round % 2 == 0);
        for p in &packets {
            let p = hurt_packet(p.clone(), round, &mut random);
            m.frames.clear();
            d.packet(&mut m, &p);
        }
        // Decoding recovers by itself.
        for (p, good) in packets.iter().zip(&good) {
            m.frames.clear();
            d.reset();
            if t.codec.intra() {
                assert_eq!(d.packet(&mut m, p), Some(true));
                assert_eq!(m.frames.last(), Some(good))
            }
        }
        hurt_setup(&t, &packets[0], &mut random);
    }
    good
}
#[test]
fn lossless_formats_agree() {
    let one = hurt(include_str!("../tests/fixtures/ffv1.avi.b64"), 120);
    let two = hurt(include_str!("../tests/fixtures/huff.avi.b64"), 120);
    assert_eq!(one.len(), 3);
    assert!(one == two && one[0].iter().any(|&v| v > 200));
    assert_eq!(
        hurt(include_str!("../tests/fixtures/golomb.avi.b64"), 120).len(),
        3
    )
}
#[test]
fn theora_survives_damage() {
    let list = hurt(include_str!("../tests/fixtures/theora.ogv.b64"), 200);
    assert_eq!(list.len(), 9);
    // The moving picture differs from one to the next.
    assert!(list.windows(2).all(|w| w[0] != w[1]))
}

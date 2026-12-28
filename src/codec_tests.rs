//! Tests of the VP8, VP9 and AV1 decoders with small streams.
use super::*;

/// The three decoders behind one interface.
enum Any {
    Vp8(vp8::Decoder),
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
/// Damage packets in many ways. Nothing may panic, and decoding from the
/// first packet again has to give the right pictures.
fn damage(file: &[u8], rounds: u32) {
    let (codec, good) = packets(file);
    let (mut d, mut m) = (Any::new(codec), Media::default());
    assert_eq!(d.key(good[0]), Some(true));
    let expected = play(&mut d, &mut m, &good);
    let mut seed = 1u32;
    let mut random = move |n: usize| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize % n.max(1)
    };
    for round in 0..rounds {
        let mut bad: Vec<Vec<u8>> = good.iter().map(|p| p.to_vec()).collect();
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
            2 => {
                // Mostly headers.
                let i = random(bad.len());
                let n = bad[i].len().min(24);
                for _ in 0..=random(3) {
                    bad[i][random(n)] ^= 1 << random(8);
                }
            }
            _ => {
                for p in &mut bad {
                    let n = p.len();
                    p[random(n)] = random(256) as u8;
                }
            }
        }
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
fn fixture(text: &str) -> Vec<u8> {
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
    // Needed by `mc::term8`.
    let all = vp8::taps().chain(vp9::taps()).chain(av1::taps());
    for f in all {
        assert_eq!(f.iter().sum::<i16>(), 128);
        assert!(f.iter().map(|v| v.abs()).sum::<i16>() < 255, "{f:?}");
    }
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

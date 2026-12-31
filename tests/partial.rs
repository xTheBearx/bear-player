// Files of which parts have not arrived yet: zeros in place of the data, or
// an end that is too early. tests/partial.py covers more formats.
use bear_player::Media;
use std::path::Path;

const W: usize = 64;
const H: usize = 48;
const FRAMES: usize = 100;
const FPS: usize = 25;
const RATE: usize = 8000;

fn level(i: usize) -> u8 {
    30 + 2 * i as u8
}
fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = tag.to_vec();
    v.extend((data.len() as u32).to_le_bytes());
    v.extend(data);
    v.extend(vec![0; data.len() % 2]);
    v
}
fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
}
fn sound() -> Vec<u8> {
    let step = RATE / FPS;
    let wave = |k| if k % 20 < 10 { 8000i16 } else { -8000 };
    (0..step).flat_map(|k| wave(k).to_le_bytes()).collect()
}
fn stream(
    kind: &[u8; 4],
    codec: &[u8; 4],
    [scale, rate, count, unit]: [u32; 4],
    format: &[u8],
) -> Vec<u8> {
    let mut h = [&kind[..], codec].concat();
    h.extend(words(&[0, 0, 0, scale, rate, 0, count, 0, !0, unit, 0, 0]));
    let list = [chunk(b"strh", &h), chunk(b"strf", format)].concat();
    chunk(b"LIST", &[&b"strl"[..], &list].concat())
}
fn avi_header(jpeg: Option<&[u8]>) -> Vec<u8> {
    let size = W * H * 3;
    let codec = jpeg.map_or(*b"DIB ", |_| *b"MJPG");
    let (w, h, bytes) = (W as u32, H as u32, size as u32);
    let mut picture = words(&[40, w, h, 1 | 24 << 16, 0, bytes]);
    if jpeg.is_some() {
        picture[16..20].copy_from_slice(&codec)
    }
    picture.extend([0; 16]);
    let rate = RATE as u32;
    let pcm = words(&[1 | 1 << 16, rate, rate * 2, 2 | 16 << 16]);
    let mut main = words(&[40000, 0, 0, 16, FRAMES as u32, 0, 2, bytes, w, h]);
    main.extend([0; 16]);
    [
        b"hdrl".to_vec(),
        chunk(b"avih", &main),
        stream(b"vids", &codec, [1, FPS as u32, FRAMES as u32, 0], &picture),
        stream(b"auds", &[0; 4], [2, rate * 2, 4 * rate, 2], &pcm),
    ]
    .concat()
}
fn avi(jpeg: Option<&[u8]>) -> Vec<u8> {
    let size = W * H * 3;
    let head = avi_header(jpeg);
    let mut movie = b"movi".to_vec();
    let mut index = vec![];
    for i in 0..FRAMES {
        let picture = jpeg.map_or_else(|| vec![level(i); size], <[u8]>::to_vec);
        for (tag, data) in [(b"00db", picture), (b"01wb", sound())] {
            index.extend(tag);
            index.extend(words(&[16, movie.len() as u32, data.len() as u32]));
            movie.extend(chunk(tag, &data))
        }
    }
    let body = [
        b"AVI ".to_vec(),
        chunk(b"LIST", &head),
        chunk(b"LIST", &movie),
        chunk(b"idx1", &index),
    ];
    chunk(b"RIFF", &body.concat())
}
fn element(id: u32, data: &[u8]) -> Vec<u8> {
    let id: Vec<u8> = id
        .to_be_bytes()
        .into_iter()
        .skip_while(|&b| b == 0)
        .collect();
    let size = (data.len() as u64 | 1 << 56).to_be_bytes();
    [&id[..], &size, data].concat()
}
fn number(id: u32, v: u64) -> Vec<u8> {
    element(id, &v.to_be_bytes())
}
fn tracks() -> Vec<u8> {
    let size = [number(0xb0, W as u64), number(0xba, H as u64)].concat();
    let video = [
        number(0xd7, 1),
        number(0x83, 1),
        number(0x23e383, 1_000_000_000 / FPS as u64),
        element(0x86, b"V_UNCOMPRESSED"),
        element(0xe0, &[size, element(0x2eb524, b"I420")].concat()),
    ];
    let rate = element(0xb5, &(RATE as f64).to_be_bytes());
    let audio = [
        number(0xd7, 2),
        number(0x83, 2),
        element(0x86, b"A_PCM/INT/LIT"),
        element(0xe1, &[rate, number(0x9f, 1), number(0x6264, 16)].concat()),
    ];
    let tracks = [
        element(0xae, &video.concat()),
        element(0xae, &audio.concat()),
    ];
    tracks.concat()
}
fn mkv() -> Vec<u8> {
    let head = element(0x1a45dfa3, &element(0x4282, b"matroska"));
    let length = (1000 * FRAMES / FPS) as f64;
    let info = [
        number(0x2ad7b1, 1_000_000),
        element(0x4489, &length.to_be_bytes()),
    ];
    let mut body = [
        element(0x1549a966, &info.concat()),
        element(0x1654ae6b, &tracks()),
    ]
    .concat();
    for start in (0..FRAMES).step_by(5) {
        let mut cluster = number(0xe7, (1000 * start / FPS) as u64);
        for i in start..start + 5 {
            let time = (1000 * (i - start) / FPS) as u16;
            let mut picture = vec![level(i); W * H];
            picture.extend(vec![128; W * H / 2]);
            for (track, data) in [(1, picture), (2, sound())] {
                let [a, b] = time.to_be_bytes();
                cluster.extend(element(
                    0xa3,
                    &[&[0x80 | track, a, b, 0x80], &data[..]].concat(),
                ))
            }
        }
        body.extend(element(0x1f43b675, &cluster))
    }
    [head, element(0x18538067, &body)].concat()
}
fn open(path: &Path) -> Media {
    let mut m = Media::playback(path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    m.enable_recovery();
    m
}

fn compare(m: &mut Media, whole: &mut Media, holes: &[(f64, f64)], what: &str) {
    assert!(
        !m.missing().is_empty() || m.notice().is_some(),
        "{what}: not noticed"
    );
    for i in 0..FRAMES {
        let t = (i as f64 + 0.5) / FPS as f64;
        let near = |&(a, b): &(f64, f64)| t / 4. > a - 0.06 && t / 4. < b + 0.06;
        if holes.iter().any(near) {
            continue;
        }
        let picture = |m: &mut Media| {
            let n = m.timeline.frame(t, m.fps);
            m.prepare(n)
                .unwrap_or_else(|e| panic!("{what} at {t}: {e}"));
            m.frames[n.saturating_sub(m.origin()).min(m.frames.len() - 1)][0]
        };
        assert_eq!(picture(m), picture(whole), "{what} at {t}");
        let n = (t * RATE as f64) as usize;
        assert!(m.sample(n).unwrap()[0].abs() > 0.1, "{what}: silent at {t}");
        let inside = m.missing().iter().any(|g| g.0 < t && t < g.1);
        assert!(!inside, "{what}: {t} is there");
    }
}

type Missing = (&'static str, Vec<(f64, f64)>, bool);
// Parts of the file without data. Nothing can tell what raw pictures
// without a header are, so that is there. The last case has an earlier end.
fn missing_ranges() -> [Missing; 5] {
    [
        ("start", vec![(0.003, 0.3)], false),
        ("middle", vec![(0.4, 0.6)], false),
        ("end", vec![(0.7, 1.)], false),
        (
            "everywhere",
            vec![(0.003, 0.2), (0.45, 0.6), (0.8, 1.)],
            false,
        ),
        ("cut", vec![(0.6, 1.)], true),
    ]
}

#[test]
fn missing_parts() {
    let dir = tempfile::tempdir().unwrap();
    for (name, data) in [("a.avi", avi(None)), ("a.mkv", mkv())] {
        let path = dir.path().join(name);
        std::fs::write(&path, &data).unwrap();
        let mut whole = open(&path);
        assert!(whole.missing().is_empty() && whole.notice().is_none());
        let length = whole.duration();
        assert!((length - 4.).abs() < 0.1, "{name} {length}");
        for (case, holes, cut) in missing_ranges() {
            let mut part = data.clone();
            let place = |v: f64| (data.len() as f64 * v) as usize;
            for &(a, b) in &holes {
                part[place(a)..place(b)].fill(0)
            }
            if cut {
                part.truncate(place(holes[0].0))
            }
            let path = dir.path().join(format!("{case}-{name}"));
            std::fs::write(&path, part).unwrap();
            let mut m = open(&path);
            let what = format!("{name}, {case} missing");
            compare(&mut m, &mut whole, &holes, &what);
        }
    }
}

#[test]
fn missing_header() {
    let text = include_str!("fixtures/restart.jpg.b64");
    let jpeg = base64(text);
    let still = Media::decode(&jpeg).unwrap();
    let mut data = avi(Some(&jpeg));
    let gone = data.len() * 3 / 10;
    data[..gone].fill(0);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.avi");
    std::fs::write(&path, data).unwrap();
    let mut m = open(&path);
    let first = m.missing().first().copied();
    assert!(first.is_some_and(|g| g.0 < 0.1 && g.1 > 1.), "{first:?}");
    assert_eq!((m.w, m.h), (still.w, still.h));
    let n = m.timeline.frame(m.duration() * 0.6, m.fps);
    m.prepare(n).unwrap();
    let k = n.saturating_sub(m.origin()).min(m.frames.len() - 1);
    assert_eq!(m.frames[k].len(), still.frames[0].len());
    assert!(m.frames[k].iter().any(|&v| v > 60))
}
fn base64(text: &str) -> Vec<u8> {
    let set = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut out, mut bits, mut n) = (vec![], 0u32, 0);
    for b in text.bytes() {
        let Some(v) = set.iter().position(|&s| s == b) else {
            continue;
        };
        bits = bits << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8)
        }
    }
    out
}

//! Digital Video frame geometry and sample extraction checks.

use super::*;

fn example(fifty: bool, source: u8) -> Vec<u8> {
    let mut b = vec![0; 576_000];
    b[..4].copy_from_slice(&[0x1f, 7, 0, 0x3f | (fifty as u8) << 7]);
    b[80 * 5 + 51] = source;
    b
}
#[test]
fn code_table_is_full() {
    assert_eq!(CODES.long.len(), 1 << 16);
    assert_eq!(CODES.short.len(), 1 << 10);
    const { assert!(DONE >= 64 + 62 && 127 + 1 >= DONE) }
}

fn check_places(s: System) {
    let mut seen = vec![0u8; s.chroma.samples(s.w, s.h)];
    let (y, rest) = seen.split_at_mut(s.w * s.h);
    let (u, v) = rest.split_at_mut(rest.len() / 2);
    let width = s.w / s.chroma.factors().unwrap().0;
    let mut c = Canvas {
        planes: [y, u, v],
        strides: [s.w, width, width],
    };
    let blocks = [[1; 64]; 8];
    for (_, places) in segments(s) {
        for (x, y) in places {
            c.macroblock(s, (x, y), &blocks, false)
        }
    }
    let empty = seen.iter().filter(|&&v| v == 0).count();
    assert_eq!(empty, 0, "{s:?}");
    let mut places: Vec<_> = segments(s).iter().flat_map(|s| s.1).collect();
    let count = places.len();
    places.sort();
    places.dedup();
    assert_eq!(count, places.len());
}
#[test]
fn every_place_is_used_once() {
    for (fifty, source) in [
        (false, 0),
        (true, 0),
        (false, 4),
        (true, 4),
        (false, 0x14),
        (true, 0x14),
        (false, 0x18),
        (true, 0x18),
    ] {
        for narrow in [0, 1] {
            let mut b = example(fifty, source);
            b[4] = narrow;
            let s = system(&b, None).unwrap();
            check_places(s);
        }
    }
}

fn audio_frame(fifty: bool) -> Vec<u8> {
    let mut b = example(fifty, 0);
    b.truncate(if fifty { 144_000 } else { 120_000 });
    for i in 0..if fifty { 12 } else { 10 } {
        for j in 0..9 {
            let at = i * 12000 + (6 + j * 16) * 80;
            b[at + 3] = 0x50;
            b[at + 4] = if fifty { 24 } else { 22 };
            b[at + 8..at + 80].fill(0x40)
        }
    }

    b
}
#[test]
fn sound_samples_have_places() {
    for fifty in [false, true] {
        let b = audio_frame(fifty);
        let mut out = crate::surround::Pcm::default();
        sound(&b, 0, &mut out).unwrap();
        assert_eq!(out.len(), if fifty { 1920 } else { 1602 });
        let level = 0x4040 as f32 / 32768.;
        assert!(out.iter().all(|v| *v == [level; 2]), "{:?}", &out[..90]);
    }
    assert_eq!(expand(0x800), 0);
    assert_eq!(
        [expand(0x1ff), expand(0x200), expand(0x7ff)],
        [511, 512, 32704]
    );
    assert_eq!([expand(0xfff), expand(0x801)], [-1, -32641]);
}

#[test]
fn lost_macroblocks_and_field_flags_survive_separate_retry() {
    for source in [0, 0x14, 0x18] {
        let s = system(&example(false, source), None).unwrap();
        let mut data = [0u8; 400];
        for (i, dif) in data.as_chunks_mut::<80>().0.iter_mut().enumerate() {
            dif[0] = 1;
            dif[3] = [0, 0x70, 0, 0xe0, 0][i];
            let sizes: &[usize] = if s.high() {
                &[10, 10, 10, 10, 10, 10, 8, 8]
            } else {
                &[14, 14, 14, 14, 10, 10]
            };
            let mut offset = 4;
            for &n in sizes {
                // DC=0, field transform in alternating macroblocks, EOB=0110.
                dif[offset + 1] = 6 | (((i & 1) as u8) << 6);
                offset += n;
            }
        }
        let result = segment(s, &factors(s), &data);
        assert_eq!(result.lost, [false, true, false, false, false]);
        assert_eq!(result.fields, [false, s.high(), false, s.high(), false]);
        assert_eq!(result.blocks.len(), 5 * s.blocks());
        assert!(result.blocks.iter().flatten().all(|&v| v == 128));
    }
}

#[test]
fn sound_channels_ignore_padding_and_missing_samples() {
    let mut out = vec![];
    unpack(&[0x01, 0x80, 0x20, 0xff], true, 1, |k, side, v| {
        out.push((k, side, v))
    });
    assert_eq!(out, [(0, 0, 0x12), (0, 1, 0)]);
    out.clear();
    unpack(&[0x80, 0, 0xff, 0xfe, 0x04], false, 1, |k, side, v| {
        out.push((k, side, v))
    });
    assert_eq!(out, [(0, 1, 0), (1, 1, -2)]);
}

//! MXF headers, timecode and track pairing regressions.

use super::*;

#[test]
fn headers() {
    let mut b = [0u8; 32];
    b[..16].copy_from_slice(&[6, 14, 43, 52, 1, 2, 1, 1, 13, 1, 3, 1, 21, 1, 5, 1]);
    b[16] = 0x83;
    b[17..20].copy_from_slice(&[1, 2, 3]);
    assert_eq!(header(&b), Some((Kind::Essence, 20, 0x10203)));
    b[16] = 5;
    assert_eq!(header(&b), Some((Kind::Essence, 17, 5)));
    b[16] = 0x80;
    assert_eq!(header(&b), None);
    b[..13].copy_from_slice(&PARTITION);
    b[13] = 2;
    assert_eq!(start(&b), Some(0));
    assert_eq!(kind(&b[..16]), Some(Kind::Partition));
}
#[test]
fn time_codes() {
    assert_eq!(timecode(90000, 25, false), "01:00:00:00");
    assert_eq!(timecode(1799, 30, true), "00:00:59;29");
    assert_eq!(timecode(1800, 30, true), "00:01:00;02");
    assert_eq!(timecode(17982, 30, true), "00:10:00;00");
}
#[test]
fn gaps_keep_the_time() {
    let mut b = Body::default();
    // Whole packages of 100 bytes with the counter in front and two streams.
    for i in 0..10u16 {
        let pos = i as u64 * 100;
        b.add(0, pos, Some(65530u16.wrapping_add(i)));
        b.add(1, pos + 10, None);
        b.add(2, pos + 80, None);
    }
    // The second element of the package 20, then whole ones without a counter.
    b.gap = Some(1000);
    b.add(2, 2080, None);
    for i in 21..23 {
        b.add(1, i * 100 + 10, None);
        b.add(2, i * 100 + 80, None);
    }
    // The counter is more exact than the size.
    b.gap = Some(2300);
    b.add(1, 3110, None);
    b.add(0, 3200, Some(65530u16.wrapping_add(33)));
    let units = b.units();
    assert_eq!(units[..10], [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(units[10..], [20, 21, 22, 32, 33]);
}
#[test]
fn intra_parameter_sets() {
    for (class, h) in [(50, 1080), (100, 1080), (50, 720), (100, 720)] {
        let sets = raw::sets(&Codec::Avc, &intra(class, h, true));
        assert_eq!(sets.len(), 2);
        assert_eq!((sets[0][0], sets[1][0]), (0x67, 0x68));
    }
}
/// A file without metadata: a counter and two voices of 16 bits for each of
/// `units` frames.
fn example(units: u16) -> Vec<u8> {
    fn put(out: &mut Vec<u8>, key: [u8; 8], more: [u8; 8], value: &[u8]) {
        out.extend(key);
        out.extend(more);
        out.push(0x83);
        out.extend(&(value.len() as u32).to_be_bytes()[1..]);
        out.extend(value)
    }
    let mut out = vec![];
    let partition = [6, 0x0e, 0x2b, 0x34, 2, 5, 1, 1];
    let mut value = [0; 88];
    value[63] = 1;
    let more = [0x0d, 1, 2, 1, 1, 2, 4, 0];
    put(&mut out, partition, more, &value);
    let essence = [6, 0x0e, 0x2b, 0x34, 1, 2, 1, 1];
    for i in 0..units {
        let [a, b] = i.to_be_bytes();
        let item = [0x5c, 4, 0, 0, 0, a, b];
        put(&mut out, partition, [0x0d, 1, 3, 1, 4, 1, 1, 0], &item);
        for voice in 0..2u8 {
            let sample = (i as i16 * 2 + voice as i16 + 1).to_le_bytes();
            let more = [0x0d, 1, 3, 1, 0x16, 2, 1, voice];
            put(&mut out, essence, more, &sample.repeat(1920))
        }
    }
    out
}
#[test]
fn voices_become_pairs_and_keep_time() {
    let good = example(20);
    let mut m = crate::Media::default();
    crate::movie::Movie::decode(&mut m, &good).unwrap();
    assert_eq!((m.rate, m.samples.len()), (48000, 20 * 1920));
    let value = |i: usize| (i / 1920 * 2 + 1) as f32 / 32768.;
    for (i, s) in m.samples.iter().enumerate() {
        assert_eq!(*s, [value(i), value(i) + 1. / 32768.])
    }
    // Lose the units six to eleven, but for the end of the last.
    let unit = (good.len() - 108) / 20;
    let mut bad = good.clone();
    bad[108 + 6 * unit..108 + 11 * unit + 100].fill(0);
    let mut input = Input::new(Box::new(std::io::Cursor::new(bad))).unwrap();
    let layout = parse(&mut input).unwrap();
    assert_eq!(layout.tracks.len(), 1);
    let times: Vec<_> = layout.tracks[0].packets.iter().map(|p| p.time).collect();
    assert!(times.iter().any(|t| (t - 12. / 25.).abs() < 1e-9));
    assert!((times.last().unwrap() - 19. / 25.).abs() < 1e-9);
}
#[test]
fn damage_is_harmless() {
    let good = example(12);
    let mut seed = 1u32;
    let mut random = |n: usize| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize % n
    };
    for round in 0..300 {
        let mut b = good.clone();
        match round % 3 {
            0 => b.truncate(random(good.len())),
            1 => {
                // Mostly keys and lengths.
                for _ in 0..8 {
                    let unit = random(12) * ((good.len() - 108) / 12);
                    b[108 + unit + random(24)] = random(256) as u8
                }
            }
            _ => {
                let at = random(good.len());
                b.drain(at..(at + random(9000)).min(good.len()));
            }
        }
        if let Some(mut input) = Input::new(Box::new(std::io::Cursor::new(b))) {
            let _ = parse(&mut input);
        }
    }
}
#[test]
fn headers_in_the_description() {
    let config = vec![0, 0, 1, 4, 0, 0, 1, 0x20, 5, 16, 64, 6];
    // The order of the properties changes from one map to the next.
    for _ in 0..32 {
        let values = HashMap::from([
            (0x3202, vec![0, 0, 1, 0x20]),
            (0x3203, vec![0, 0, 1, 0x60]),
            (0x8201, config.clone()),
        ]);
        let about = Set { kind: 0x28, values };
        let (codec, private, _) = pictures(Some(&about), &[0, 0, 1, 0xb5, 0, 0, 0, 1, 0xb6, 0]);
        assert_eq!(codec, Codec::Mpeg4(Flavour::Mpeg4([0; 4])));
        assert_eq!(private, config);
    }
}

// Exercise VVC picture decoding and recovery with reference streams.
use super::*;
fn streams() -> Vec<std::path::PathBuf> {
    let filter = std::env::var("BEAR_VVC_ONLY").unwrap_or_default();
    let mut list = vec![];
    for dir in std::env::var("BEAR_VVC_STREAMS")
        .unwrap_or_default()
        .split(':')
    {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            if path.extension().is_some_and(|e| e == "bit")
                && path.to_string_lossy().contains(&filter)
            {
                list.push(path)
            }
        }
    }
    list.sort();
    list
}
#[test]
#[ignore]
fn headers() {
    for path in streams() {
        let data = std::fs::read(&path).unwrap();
        let mut d = Decoder::default();
        let mut m = Media::default();
        let (mut good, mut bad) = (0, vec![]);
        for (i, u) in units(&data).enumerate() {
            if d.nal(&mut m, u).is_some() {
                good += 1
            } else {
                bad.push((i, u[1] >> 3))
            }
        }
        let s = d.sequences.iter().flatten().next();
        println!(
            "{} good {good} bad {} {:?} profile {:?} {:?}",
            path.file_name().unwrap().display(),
            bad.len(),
            &bad[..bad.len().min(6)],
            s.map(|s| (s.1.profile, s.1.format, s.1.depth)),
            d.shape()
        );
    }
}

fn check_units(d: &mut Decoder, m: &mut Media, data: &[u8], limit: Option<usize>) -> usize {
    let mut bad = 0;
    for u in units(data) {
        m.frames.clear();
        let run = std::panic::AssertUnwindSafe(|| d.nal(m, u));
        match std::panic::catch_unwind(run) {
            Ok(v) => bad += v.is_none() as usize,
            _ => {
                println!("panicked at picture {}", d.results.len());
                bad += 1;
                break;
            }
        }
        if limit.is_some_and(|n: usize| d.results.len() >= n) {
            break;
        }
    }
    d.finish(m);
    bad
}
fn report(d: &Decoder, bad: usize, path: &std::path::Path, time: std::time::Instant) -> bool {
    let r = &d.results;
    let sent = r.iter().filter(|r| r.equal.is_some()).count();
    let good = |r: &&hash::Outcome| r.equal.as_ref().is_some_and(|v| v.iter().all(|v| *v));
    let equal = r.iter().filter(good).count();
    let broken = r.iter().filter(|r| r.broken).count();
    let first = r
        .iter()
        .position(|r| r.broken || r.equal.as_ref().is_some_and(|v| v.contains(&false)));
    let ok = broken == 0 && bad == 0 && equal == sent && sent > 0;
    println!(
        "{} {} pictures {} sent {sent} equal {equal} \
                broken {broken} bad {bad} {:.1}s first {:?}",
        if ok { "ok  " } else { "FAIL" },
        path.file_name().unwrap().display(),
        r.len(),
        time.elapsed().as_secs_f64(),
        first.map(|i| (i, &r[i]))
    );
    ok
}
/// Decode the streams of a directory and compare the checksums they carry.
#[test]
#[ignore]
fn checksums() {
    let limit = std::env::var("BEAR_VVC_FRAMES")
        .ok()
        .and_then(|v| v.parse().ok());
    let (mut whole, mut all) = (0, 0);
    for path in streams() {
        let data = std::fs::read(&path).unwrap();
        let mut d = Decoder::default();
        let mut m = Media::default();
        let time = std::time::Instant::now();
        let bad = check_units(&mut d, &mut m, &data, limit);
        let ok = report(&d, bad, &path, time);
        whole += ok as usize;
        all += 1;
    }
    println!("{whole} of {all} streams equal");
}

/// Time to decode a file, without output.
#[test]
#[ignore]
fn speed() {
    let data = std::fs::read(std::env::var("BEAR_VVC_FILE").unwrap()).unwrap();
    let mut d = Decoder::default();
    let mut m = Media::default();
    let time = std::time::Instant::now();
    for u in units(&data) {
        m.frames.clear();
        d.nal(&mut m, u);
    }
    d.finish(&mut m);
    let n = d.results.len();
    let time = time.elapsed().as_secs_f64();
    let busy = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
    let busy: f64 = busy.split(' ').next().unwrap().parse().unwrap_or(0.) / 1e9;
    println!(
        "{n} pictures, {:.1} a second, {:.1} on one core",
        n as f64 / time,
        n as f64 / busy
    )
}

fn alter(u: &mut Vec<u8>, draw: &mut impl FnMut(usize) -> usize) -> bool {
    let headers = u[1] >> 3 > 10;
    match draw(if headers { 12 } else { 5 }) {
        0 => {
            for _ in 0..1 + draw(3) {
                // Mostly in the headers.
                let n = if draw(2) == 0 {
                    u.len()
                } else {
                    u.len().min(40)
                };
                let i = 2 + draw(n - 2);
                u[i] ^= 1 << draw(8)
            }
        }
        1 => u.truncate(2 + draw(u.len() - 2)),
        2 if draw(3) == 0 => return false,
        _ => (),
    }
    true
}
/// Decode damaged copies of a stream and count the units and panics.
fn harm(data: &[u8], rounds: usize, state: &mut u32) -> (usize, usize) {
    let mut draw = |n: usize| {
        *state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (*state >> 8) as usize % n.max(1)
    };
    let (mut runs, mut bad) = (0, 0);
    let list: Vec<&[u8]> = units(data).filter(|u| u.len() > 2).take(40).collect();
    for _ in 0..rounds {
        let mut d = Decoder::default();
        let mut m = Media::default();
        m.enable_recovery();
        for u in &list {
            let mut u = u.to_vec();
            if !alter(&mut u, &mut draw) {
                continue;
            }
            m.frames.clear();
            runs += 1;
            let run = std::panic::AssertUnwindSafe(|| d.nal(&mut m, &u));
            if std::panic::catch_unwind(run).is_err() {
                bad += 1;
                break;
            }
        }
        let finish = std::panic::AssertUnwindSafe(|| d.finish(&mut m));
        bad += std::panic::catch_unwind(finish).is_err() as usize
    }
    (runs, bad)
}
/// Decode damaged streams, which must neither panic nor take long.
#[test]
#[ignore]
fn damage() {
    let rounds = std::env::var("BEAR_VVC_ROUNDS").map_or(4, |v| v.parse().unwrap());
    let mut state: u32 = std::env::var("BEAR_VVC_SEED").map_or(1, |v| v.parse().unwrap());
    let (mut runs, mut bad) = (0, 0);
    for path in streams() {
        let data = std::fs::read(&path).unwrap();
        if data.len() > 200_000 {
            continue;
        }
        let time = std::time::Instant::now();
        let (r, b) = harm(&data, rounds, &mut state);
        runs += r;
        bad += b;
        let time = time.elapsed().as_secs_f64() / rounds as f64;
        if b > 0 || time > 20. {
            println!("{}: {b} panics, {time:.1}s a round", path.display())
        }
    }
    println!("{runs} units, {bad} panics");
    assert_eq!(bad, 0)
}

/// Small streams that carry checksums of their pictures: most inter tools,
/// screen content with wavefronts, and leading pictures of a CRA picture.
fn fixtures() -> [(Vec<u8>, usize); 3] {
    [
        (include_str!("../../tests/fixtures/tools.vvc.b64"), 17),
        (include_str!("../../tests/fixtures/screen.vvc.b64"), 5),
        (include_str!("../../tests/fixtures/zoom.vvc.b64"), 40),
    ]
    .map(|(text, count)| {
        let code = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let digits: Vec<u32> = text
            .bytes()
            .filter_map(|c| code.iter().position(|&v| v == c))
            .map(|v| v as u32)
            .collect();
        let mut out = vec![];
        for c in digits.chunks(4) {
            let v = c.iter().fold(0, |v, d| v << 6 | d) << (6 * (4 - c.len()));
            out.extend(&v.to_be_bytes()[1..c.len()])
        }
        (out, count)
    })
}
#[test]
fn pictures_equal_their_checksums() {
    for (data, count) in fixtures() {
        let (mut d, mut m) = (Decoder::default(), Media::default());
        for u in units(&data) {
            assert!(d.nal(&mut m, u).is_some())
        }
        d.finish(&mut m);
        assert_eq!(d.results.len(), count);
        for r in &d.results {
            let equal = r.equal.as_ref().is_some_and(|v| !v.contains(&false));
            assert!(!r.broken && equal, "picture {}", r.poc)
        }
        assert_eq!(m.frames.len(), count)
    }
}
#[test]
fn damaged_pictures_do_not_panic() {
    let mut state = 7;
    for (data, _) in fixtures() {
        assert_eq!(harm(&data, 25, &mut state).1, 0)
    }
}

/// Two tiles with two rows each. Tile traversal differs from raster order.
fn tiled() -> (Sequence, Parameters) {
    let s = Sequence {
        ctb: 5,
        depth: 8,
        bits: 4,
        subpictures: vec![Subpicture {
            area: [0, 0, 4, 2],
            alone: false,
            across: true,
        }],
        ..Sequence::default()
    };
    let p = Parameters {
        ctb: 5,
        w: 128,
        h: 64,
        qp: 26,
        partition: Some(Partition {
            cols: vec![2],
            rows: vec![2],
            rectangles: true,
            single: true,
            ..Partition::default()
        }),
        ..Parameters::default()
    };
    (s, p)
}

#[test]
fn tiles_repeat_the_last_width_and_reject_overlapping_slices() {
    let (s, mut p) = tiled();
    let l = Layout::new(&s, &p).unwrap();
    assert_eq!(l.col_edges, [0, 2, 4]);
    assert_eq!(l.slices, [vec![0, 1, 4, 5, 2, 3, 6, 7]]);
    assert_eq!(l.raster(1, 1), Some(vec![2, 3, 6, 7]));
    assert!(l.raster(1, 2).is_none());
    let t = p.partition.as_mut().unwrap();
    t.single = false;
    t.slices = vec![
        Rectangle {
            w: 1,
            h: 1,
            ..Rectangle::default()
        };
        2
    ];
    assert!(Layout::new(&s, &p).is_none());
}

#[test]
fn gradual_refresh_reads_recovery_distance_after_the_picture_number() {
    let (s, p) = tiled();
    // GDR, used, gradual, intra, PPS 0, POC 10, recovery distance 2.
    let bytes = [0xad, 0x3b];
    let mut bits = Bits::new(&bytes);
    let picture = Picture::parse(&mut bits, |i| (i == 0).then_some((&s, &p))).unwrap();
    assert!(picture.gradual && picture.shown && !picture.inter);
    assert_eq!((picture.low, picture.recovery), (10, 2));
    assert_eq!(bits.get(4), Some(11));
    for end in 0..12 {
        let mut short = Bits {
            end,
            ..Bits::new(&bytes)
        };
        assert!(
            Picture::parse(&mut short, |_| Some((&s, &p))).is_none(),
            "{end}"
        );
    }
}

#[test]
fn dependent_slice_skips_sign_hiding_and_aligns_before_the_first_tile() {
    let (mut s, p) = tiled();
    s.dependent = true;
    s.hide = true;
    s.skip = true;
    s.skip_rice = true;
    s.reverse_last = true;
    s.entries = true;
    let l = Layout::new(&s, &p).unwrap();
    let h = Picture::default();
    // IDR, QP delta 0, dependent, Rice 6, reverse, 3-bit entry point 6.
    let bytes = [0x76, 0xec, 0x53];
    let mut bits = Bits::new(&bytes);
    let sh = Slice::parse(&mut bits, (7, false), (&s, &p), (&l, &h)).unwrap();
    assert!(sh.dependent && !sh.hide && !sh.plain_skip && sh.reverse_last);
    assert_eq!((sh.qp, sh.skip_rice), (26, 6));
    assert_eq!(sh.parts, [6]);
    assert_eq!(sh.starts(&l, false).collect::<Vec<_>>(), [4]);
    assert_eq!(bits.get(8), Some(0x53));
    for end in 0..16 {
        let mut short = Bits {
            end,
            ..Bits::new(&bytes)
        };
        assert!(
            Slice::parse(&mut short, (7, false), (&s, &p), (&l, &h)).is_none(),
            "{end}"
        );
    }
}

#[test]
fn configuration_record_counts_whole_stream_and_parameter_units_differently() {
    let bytes = [0xfa, 2, 12, 0, 2, 1, 2, 15, 0, 1, 0, 1, 42];
    let (size, sets) = record(&bytes).unwrap();
    assert_eq!(size, 2);
    assert_eq!(sets, [&bytes[5..7], &bytes[12..]]);
    for end in 0..bytes.len() {
        assert!(record(&bytes[..end]).is_none(), "truncated at {end}");
    }
}

#[test]
fn fresh_cra_hides_only_leading_rasl_pictures_until_an_idr() {
    let (mut s, p) = tiled();
    (s.w, s.h) = (p.w, p.h);
    let mut d = Decoder::default();
    d.sequences[0] = Some((vec![], Arc::new(s)));
    d.parameters[0] = Some((vec![], Arc::new(p)));
    let picture = Picture::default();
    let point = d.place(CRA, &picture).unwrap();
    assert!(point.key && point.fresh);
    d.fresh = false;
    assert!(d.place(RASL, &picture).unwrap().lost);
    assert!(!d.place(RADL, &picture).unwrap().lost);
    assert!(d.place(7, &picture).unwrap().fresh);
    assert!(!d.place(RASL, &picture).unwrap().lost);
}

#[test]
fn picture_count_breaks_half_cycle_ties_toward_later_picture() {
    assert_eq!(count(0, 4, 8), 16);
    assert_eq!(count(8, 4, 0), 8);
    assert_eq!(count(9, 4, 0), -7);
    assert_eq!(count(15, 4, -16), -17);
}

#[test]
fn truncated_packets_remain_damaged_in_recovery_mode() {
    for recovery in [true, false] {
        let mut d = Decoder::default();
        let mut m = Media::default();
        if recovery {
            m.enable_recovery();
        }
        assert!(d.packet(&mut m, &[0, 7, 0, 21 << 3], 2).is_none());
        assert!(d.damaged);
        assert!(m.frames.is_empty());
    }
}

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
        let mut bad = 0;
        for u in units(&data) {
            m.frames.clear();
            let run = std::panic::AssertUnwindSafe(|| d.nal(&mut m, u));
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
        d.finish(&mut m);
        let r = &d.results;
        let sent = r.iter().filter(|r| r.equal.is_some()).count();
        let good = |r: &&hash::Outcome| r.equal.as_ref().is_some_and(|v| v.iter().all(|v| *v));
        let equal = r.iter().filter(good).count();
        let broken = r.iter().filter(|r| r.broken).count();
        let first = r
            .iter()
            .position(|r| r.broken || r.equal.as_ref().is_some_and(|v| v.contains(&false)));
        let ok = broken == 0 && bad == 0 && equal == sent && sent > 0;
        whole += ok as usize;
        all += 1;
        println!(
            "{} {} pictures {} sent {sent} equal {equal} broken {broken} bad {bad} {:.1}s first {:?}",
            if ok { "ok  " } else { "FAIL" },
            path.file_name().unwrap().display(),
            r.len(),
            time.elapsed().as_secs_f64(),
            first.map(|i| (i, &r[i]))
        );
    }
    println!("{whole} of {all} streams equal");
}

/// Write a picture and its units to look for the first difference.
pub fn dump(c: &Canvas, side: &Side) {
    let Ok(dir) = std::env::var("BEAR_VVC_DUMP") else {
        return;
    };
    let mut b = vec![];
    for p in &c.planes {
        b.extend(p.data.iter().flat_map(|v| v.to_le_bytes()))
    }
    std::fs::write(format!("{dir}/{}.yuv", c.poc), b).unwrap();
    let mut text = String::new();
    for tree in 0..2 {
        for (cell, &id) in side.owner[tree].iter().enumerate() {
            if id == Side::NONE {
                continue;
            }
            let u = &side.units[id as usize];
            if cell == side.cell(u.x as usize, u.y as usize) {
                if c.slice
                    .get((u.y as usize >> c.ctb) * c.ctbs + (u.x as usize >> c.ctb))
                    .is_none_or(|v| *v as usize >= c.slices.len())
                {
                    continue;
                }
                let block = (u.y as usize >> c.ctb) * c.ctbs + (u.x as usize >> c.ctb);
                text += &format!(
                    "{tree} {} {} {} {} {u:?} {:?} {:?} slice {} {:?}\n",
                    u.x,
                    u.y,
                    1 << u.w,
                    1 << u.h,
                    side.sao[block],
                    side.filters[block],
                    c.slice[block],
                    c.motion[cell]
                )
            }
        }
    }
    std::fs::write(format!("{dir}/{}.txt", c.poc), text).unwrap();
    for s in &c.slices {
        eprintln!("S {} {:?} {} {}", c.poc, s.deblock, s.mapped, s.kind)
    }
}
#[test]
#[ignore]
fn packets() {
    let path = std::env::var("BEAR_VVC_FILE").unwrap();
    let file = std::fs::File::open(&path).unwrap();
    let mut input = crate::demux::Input::new(Box::new(file)).unwrap();
    let l = crate::demux::open(&mut input, "", false).unwrap().unwrap();
    for t in &l.tracks {
        for p in &t.packets {
            println!(
                "{} {} {} {} {} {}",
                p.pos, p.size, p.time, p.key, p.hidden, p.broken
            )
        }
    }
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
/// Decode damaged streams, which must neither panic nor take long.
#[test]
#[ignore]
fn damage() {
    let rounds = std::env::var("BEAR_VVC_ROUNDS").map_or(4, |v| v.parse().unwrap());
    let mut state: u32 = std::env::var("BEAR_VVC_SEED").map_or(1, |v| v.parse().unwrap());
    let mut draw = |n: usize| {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 8) as usize % n.max(1)
    };
    let (mut runs, mut bad) = (0, 0);
    for path in streams() {
        let data = std::fs::read(&path).unwrap();
        if data.len() > 200_000 {
            continue;
        }
        let list: Vec<&[u8]> = units(&data).filter(|u| u.len() > 2).take(40).collect();
        for round in 0..rounds {
            let seed = round;
            let mut d = Decoder::default();
            let mut m = Media::default();
            m.enable_recovery();
            let time = std::time::Instant::now();
            for u in &list {
                let mut u = u.to_vec();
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
                    2 if draw(3) == 0 => continue,
                    _ => (),
                }
                m.frames.clear();
                runs += 1;
                let run = std::panic::AssertUnwindSafe(|| d.nal(&mut m, &u));
                if std::panic::catch_unwind(run).is_err() {
                    println!("panic in {} round {seed}", path.display());
                    bad += 1;
                    break;
                }
            }
            let finish = std::panic::AssertUnwindSafe(|| d.finish(&mut m));
            bad += std::panic::catch_unwind(finish).is_err() as usize;
            let time = time.elapsed().as_secs_f64();
            if time > 20. {
                println!("{} took {time:.1}s", path.display())
            }
        }
    }
    println!("{runs} units, {bad} panics");
    assert_eq!(bad, 0)
}

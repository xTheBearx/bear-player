// Print everything that playback of a file delivers, one line a picture:
// digests of the pixels and of the inspector's data, the field order and the
// number of passed over packets. tests/threads.py compares the lines of
// different numbers of threads.
//
// trace [--recover] [--native] [--card] [--jumps N] [--quiet] FILE
use bear_player::Media;
use sha2::{Digest, Sha256};
use std::time::Instant;
fn short(b: &[u8]) -> String {
    let d = Sha256::digest(b);
    d[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn frame_order(m: &Media, jumps: usize) -> Vec<usize> {
    let duration = m.duration();
    let mut count = 0;
    while !m.frames.is_empty() && m.timeline.start(count, m.fps) < duration - 1e-9 {
        count += 1
    }
    // Everything in order, or places as a viewer may choose them.
    let mut seed = 7usize;
    if jumps == 0 {
        (0..count).collect()
    } else {
        (0..jumps)
            .flat_map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223) & 0xffff_ffff;
                let at = (seed >> 8) % count.max(1);
                (at..count.min(at + seed % 5 + 1)).collect::<Vec<_>>()
            })
            .collect()
    }
}

fn report(m: &Media, i: usize) {
    let at = i.saturating_sub(m.origin()).min(m.frames.len() - 1);
    let info = m.info.as_ref().map(|v| short(format!("{v:?}").as_bytes()));
    println!(
        "{i} {} {} {:?} {}",
        short(&m.frames[at]),
        info.unwrap_or_default(),
        m.first_field,
        m.recovered
    )
}

fn playback(m: &mut Media, order: &[usize], recover: bool, quiet: bool) {
    let start = Instant::now();
    for &i in order {
        if let Err(e) = m.prepare(i) {
            println!("error frame {i}: {e}");
            if !recover {
                break;
            }
            continue;
        }
        if quiet {
            continue;
        }
        report(m, i);
    }
    if quiet {
        let time = start.elapsed().as_secs_f64();
        println!(
            "{} pictures, {:.1} ms each",
            order.len(),
            time * 1000. / order.len().max(1) as f64
        )
    }
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut flag = |name: &str| {
        let at = args.iter().position(|a| a == name);
        at.map(|i| args.remove(i)).is_some()
    };
    let (recover, native, quiet) = (flag("--recover"), flag("--native"), flag("--quiet"));
    let card = flag("--card");
    let jumps: usize = match args.iter().position(|a| a == "--jumps") {
        Some(i) => args.drain(i..i + 2).nth(1).unwrap().parse().unwrap(),
        None => 0,
    };
    if native {
        bear_player::native_pictures(true)
    }
    let mut m = match Media::playback(std::path::Path::new(&args[0])) {
        Ok(m) => m,
        Err(e) => return println!("error open: {e}"),
    };
    m.decode_on_card(card);
    if recover {
        m.enable_recovery()
    }
    let order = frame_order(&m, jumps);
    playback(&mut m, &order, recover, quiet);
}

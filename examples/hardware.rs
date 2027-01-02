// Decode videos on the graphics card and compare every picture with what the
// processor makes of it. Prints one line of JSON for each file.
//
// hardware [--limit N] [--once] FILE...
//
// --once leaves out the comparison and the jumps, and only plays. BEAR_CARD=2
// takes the second of several cards.
use bear_player::Media;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Instant;
fn open(path: &Path, card: bool) -> Result<Media, String> {
    let mut m = Media::playback(path)?;
    if m.frames.is_empty() {
        return Err("Expected a video track".into());
    }
    m.decode_on_card(card);
    Ok(m)
}
fn count(m: &Media, limit: usize) -> usize {
    let duration = m.duration();
    (0..limit)
        .take_while(|&i| m.timeline.start(i, m.fps) < duration - 1e-9)
        .count()
}
fn record_device(device: &mut Option<String>, name: String) -> Result<(), String> {
    if device.as_ref().is_some_and(|previous| previous != &name) {
        return Err("Decoder changed devices".into());
    }
    *device = Some(name);
    Ok(())
}
/// Play in order. Returns the milliseconds after the first picture, which the
/// processor always decodes, and the number of pictures made by the card.
fn play(path: &Path, card: bool, limit: usize) -> Result<(f64, usize, Option<String>), String> {
    let mut m = open(path, card)?;
    let n = count(&m, limit);
    if n < 2 {
        return Err("Need at least two pictures for timing".into());
    }
    let mut device = None;
    let mut start = Instant::now();
    let mut made = 0;
    for i in 0..n {
        if i == 1 {
            start = Instant::now()
        }
        m.prepare(i)?;
        if i > 0
            && let Some(name) = m.decoding_device()
        {
            record_device(&mut device, name)?;
            made += 1;
        }
    }
    Ok((start.elapsed().as_secs_f64() * 1000., made, device))
}
/// The largest difference of two samples.
fn difference(a: &[u8], b: &[u8], wide: bool) -> usize {
    if a.len() != b.len() {
        return usize::MAX;
    }
    if !wide {
        let steps = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
        return steps.max().unwrap_or(0) as usize;
    }
    let get = |v: &[u8]| u16::from_le_bytes([v[0], v[1]]);
    let pairs = a.as_chunks::<2>().0.iter().zip(b.as_chunks::<2>().0.iter());
    let steps = pairs.map(|(a, b)| get(a).abs_diff(get(b)));
    steps.max().unwrap_or(0) as usize
}

fn playback_order(n: usize) -> Vec<usize> {
    // Everything in order, then some jumps.
    let mut order: Vec<_> = (0..n).collect();
    let mut seed = 7usize;
    for _ in 0..6 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223) & 0xffff_ffff;
        let at = (seed >> 8) % n.max(1);
        order.extend(at..n.min(at + 3))
    }
    order
}

fn check_one(
    a: &mut Media,
    b: &mut Media,
    i: usize,
    size: usize,
) -> Result<(Option<String>, usize), String> {
    a.prepare(i)
        .map_err(|e| format!("card, picture {i}: {e}"))?;
    b.prepare(i)
        .map_err(|e| format!("processor, picture {i}: {e}"))?;
    let device = a.decoding_device();
    let a = a.frames.first().ok_or("Missing output picture")?;
    let b = b.frames.first().ok_or("Missing reference picture")?;
    let wide = b.len() > size * 2;
    let d = difference(a, b, wide);
    Ok((device, d))
}

fn check_frames(
    a: &mut Media,
    b: &mut Media,
    order: &[usize],
    out: &mut Value,
) -> Result<(), String> {
    let (mut differing, mut worst, mut first, mut by_card) = (0, 0, None, 0);
    let size = b.w * b.h;
    let mut device = None;
    for (k, i) in order.iter().copied().enumerate() {
        let (device_name, d) = check_one(a, b, i, size)?;
        if let Some(name) = device_name {
            record_device(&mut device, name)?;
            by_card += 1
        }
        if d > 0 {
            differing += 1;
            worst = worst.max(d);
            first.get_or_insert(k);
        }
    }
    out["device"] = json!(device);
    out["compared"] = json!(order.len());
    out["compared_from_card"] = json!(by_card);
    out["differing"] = json!(differing);
    out["largest_difference"] = json!(worst);
    out["first_differing"] = json!(first);
    Ok(())
}

fn compare(path: &Path, limit: usize, once: bool) -> Result<Value, String> {
    let (card, made, device) = play(path, true, limit)?;
    let mut a = open(path, true)?;
    let mut b = open(path, false)?;
    let n = count(&b, limit);
    let mut out = json!({
        "width": b.w, "height": b.h, "pictures": n,
        "decoded_by_card": made, "timed_device": device,
    });
    // A decoder request may silently fall back to the processor mid-stream.
    if made + 1 == n && device.is_some() {
        out["card_ms"] = json!(card);
    }
    if !once {
        let (processor, ..) = play(path, false, limit)?;
        check_frames(&mut a, &mut b, &playback_order(n), &mut out)?;
        out["processor_ms"] = json!(processor);
        let complete = out["compared_from_card"].as_u64().map(|n| n + 1);
        if complete != out["compared"].as_u64() || out["device"] != out["timed_device"] {
            out["card_ms"] = Value::Null;
        }
    }
    Ok(out)
}
fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut limit = usize::MAX;
    if let Some(i) = args.iter().position(|a| a == "--limit") {
        let parsed = args.get(i + 1).and_then(|v| v.parse().ok());
        let Some(value) = parsed.filter(|&n| n >= 2) else {
            eprintln!("--limit needs an integer of at least 2");
            std::process::exit(2);
        };
        limit = value;
        args.drain(i..i + 2);
    }
    let once = args.iter().position(|a| a == "--once");
    let once = once.map(|i| args.remove(i)).is_some();
    println!("{}", json!({"devices": bear_player::decoding_devices()}));
    bear_player::native_pictures(true);
    for file in &args {
        let path = Path::new(file);
        let mut out = match compare(path, limit, once) {
            Ok(v) => v,
            Err(e) => json!({"error": e}),
        };
        out["file"] = json!(path.file_name().map(|n| n.to_string_lossy()));
        println!("{out}")
    }
}

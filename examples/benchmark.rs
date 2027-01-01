// Measure the bounded playback path without window or device pacing.
use bear_player::Media;
use std::{hint::black_box, path::Path, time::Instant};

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn cpu() -> Option<f64> {
    unsafe extern "C" {
        fn clock_gettime(clock: i32, t: *mut i64) -> i32;
    }
    let mut t = [0i64; 2];
    // Linux LP64 timespec consists of two longs. CLOCK_PROCESS_CPUTIME_ID = 2.
    (unsafe { clock_gettime(2, t.as_mut_ptr()) } == 0).then(|| t[0] as f64 + t[1] as f64 / 1e9)
}
#[cfg(windows)]
fn cpu() -> Option<f64> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn GetProcessTimes(
            h: *mut std::ffi::c_void,
            c: *mut u64,
            e: *mut u64,
            k: *mut u64,
            u: *mut u64,
        ) -> i32;
    }
    let (mut c, mut e, mut k, mut u) = (0, 0, 0, 0);
    // Four distinct aligned eight-byte buffers receive FILETIME values.
    (unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) } != 0)
        .then(|| (k + u) as f64 / 1e7)
}
#[cfg(not(any(windows, all(target_os = "linux", target_pointer_width = "64"))))]
fn cpu() -> Option<f64> {
    None
}
fn main() -> Result<(), String> {
    let name = std::env::args_os().nth(1).ok_or("supply a media path")?;
    let start = Instant::now();
    let m = Media::playback(Path::new(&name))?;
    let tracks = m.audio_tracks();
    scan(m, start)?;
    for i in 1..tracks {
        println!("Audio track {}", i + 1);
        let start = Instant::now();
        scan(Media::playback_track(Path::new(&name), i)?, start)?;
    }
    Ok(())
}

fn read_sample(m: &mut Media, samples: usize) -> Result<(), String> {
    black_box(
        m.sample(samples)
            .map_err(|e| format!("Sample {samples} {e}"))?,
    );
    Ok(())
}

fn read_frame(m: &mut Media, frames: usize) -> Result<(), String> {
    m.prepare(frames)
        .map_err(|e| format!("Frame {frames} {e}"))?;
    black_box(&m.frames);
    Ok(())
}

fn decode(
    m: &mut Media,
    duration: f64,
    (audio, video): (bool, bool),
) -> Result<(usize, usize), String> {
    let (mut frames, mut samples) = (0, 0);
    loop {
        let next = if video {
            m.timeline.start(frames, m.fps)
        } else {
            f64::INFINITY
        };
        if audio
            && (samples as f64 / m.rate as f64) < next.min(duration) - 1e-9
            && samples < (duration * m.rate as f64).round() as usize
        {
            read_sample(m, samples)?;
            samples += 1;
        } else if video && next < duration - 1e-9 {
            read_frame(m, frames)?;
            frames += 1;
        } else {
            break;
        }
    }
    Ok((frames, samples))
}

fn scan(mut m: Media, start: Instant) -> Result<(), String> {
    let duration = m.duration();
    let audio = !m.samples.is_empty();
    let video = !m.frames.is_empty();
    println!(
        "Open {:.3}s, duration {:.3}s, streaming {}",
        start.elapsed().as_secs_f64(),
        duration,
        m.is_streaming()
    );
    let t = Instant::now();
    let c = cpu();
    let (frames, samples) = decode(&mut m, duration, (audio, video))?;
    let elapsed = t.elapsed().as_secs_f64();
    println!(
        "{frames} frames, {samples} sample pairs, {elapsed:.3}s elapsed, \
            {:.2} fps, {:.2}x real time",
        frames as f64 / elapsed,
        duration / elapsed
    );
    if let (Some(a), Some(b)) = (c, cpu()) {
        println!(
            "{:.3}s CPU, {:.1}% of one core",
            b - a,
            (b - a) * 100. / elapsed
        );
    }
    Ok(())
}

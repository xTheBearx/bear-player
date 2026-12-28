//! DV and DNxHD without a container. Frames of a fixed size follow each
//! other. The sound of DV stands inside its frames.
use super::*;
use crate::camera::{dv, vc3};
/// Size of the frame which begins with these bytes.
type Measure = fn(&[u8]) -> Option<usize>;
fn walk(input: &mut Input, layout: &mut Layout, t: &mut Track, measure: Measure) -> Option<()> {
    const HEAD: usize = 0x280;
    let first = input.find(0, input.len, HEAD, |b| measure(b).is_some())?;
    let usual = measure(input.peek(first, HEAD))? as u64;
    // An offset like that of a file cut somewhere is no gap.
    let (mut pos, mut count) = (first, first.div_ceil(usual));
    layout.damaged = first > 0;
    let mut broken = false;
    while pos + usual <= input.len {
        index::active()?;
        let Some(n) = measure(input.peek(pos, HEAD)) else {
            layout.damaged = true;
            broken = true;
            let next = input.find(pos + 1, input.len, HEAD, |b| measure(b).is_some());
            let Some(next) = next else {
                // The rest is missing.
                count += (input.len - pos) / usual;
                break;
            };
            count += (next - pos).div_ceil(usual);
            pos = next;
            continue;
        };
        if pos + n as u64 > input.len || t.packets.len() >= COUNT {
            break;
        }
        let mut p = Packet::new(pos, n, count as f64 / t.fps);
        p.key = true;
        p.length = (1. / t.fps) as f32;
        p.broken = std::mem::take(&mut broken);
        t.packets.push(p);
        count += 1;
        pos += n as u64
    }
    layout.duration = count as f64 / t.fps;
    if pos < input.len {
        // The last frame is not complete.
        layout.damaged = true
    }
    if first > 0 {
        layout.origin = Some(0.)
    }
    (!t.packets.is_empty()).then_some(())
}
pub fn tape(b: &[u8]) -> Option<usize> {
    let more = b.get(80..83).is_some_and(|b| b[0] >> 5 == 1);
    let s = dv::system(b, None).filter(|_| dv::begins(b) && more)?;
    Some(s.size)
}
pub fn avid(b: &[u8]) -> Option<usize> {
    vc3::header(b).map(|h| h.size)
}
pub fn parse(input: &mut Input) -> Option<Layout> {
    let at = input.find(0, input.len, dv::HEAD, |b| tape(b).is_some())?;
    let s = dv::system(input.peek(at, dv::HEAD), None)?;
    let mut layout = Layout::new("DV stream");
    let mut t = Track::new(Codec::Dv, "");
    t.size = [s.w, s.h];
    t.fps = s.fps;
    walk(input, &mut layout, &mut t, tape)?;
    if let Some(code) = dv::timecode(input.peek(at, dv::HEAD)) {
        layout.tag("Time code", code)
    }
    let sound = voices(input, &t)?;
    layout.tracks.push(t);
    layout.tracks.extend(sound);
    Some(layout)
}
pub fn dnx(input: &mut Input) -> Option<Layout> {
    let mut layout = Layout::new("DNxHD stream");
    let mut t = Track::new(Codec::Dnx, "");
    t.fps = 25.;
    walk(input, &mut layout, &mut t, avid)?;
    layout.tracks.push(t);
    Some(layout)
}
/// Tracks for the sound in the frames of a video track, one for each pair of
/// channels.
pub fn voices(input: &mut Input, t: &Track) -> Option<Vec<Track>> {
    let mut list: Vec<Track> = vec![];
    for p in &t.packets {
        index::active()?;
        let mut look = |p: &Packet| {
            let n = dv::VOICE.min(p.size as usize);
            let (s, v) = match &t.joined {
                Some(j) => {
                    let b = j.read(input, p.pos, n)?;
                    let s = dv::system(&b, Some(p.size as usize))?;
                    (s, dv::voice(&b, s).map(|v| (v, dv::half(&b, s))))
                }
                None => {
                    let b = input.peek(p.pos, n);
                    let s = dv::system(b, Some(p.size as usize))?;
                    (s, dv::voice(b, s).map(|v| (v, dv::half(b, s))))
                }
            };
            v.map(|v| (s, v.0, v.1))
        };
        let Some((s, v, half)) = look(p) else {
            continue;
        };
        for i in 0..v.pairs {
            if list.len() <= i {
                let mut t = Track::new(Codec::DvSound, "");
                t.private = vec![i as u8];
                (t.rate, t.channels) = (v.rate, 2);
                t.bits = v.bits();
                list.push(t)
            }
            if s.h == 720 && i / 2 != half || v.rate != list[i].rate {
                continue;
            }
            let mut p = *p;
            p.key = true;
            p.length = v.count as f32 / v.rate as f32;
            list[i].packets.push(p)
        }
    }
    list.retain(|t| !t.packets.is_empty());
    for l in &mut list {
        l.joined = t.joined.clone()
    }
    Some(list)
}

//! DV and DNxHD without a container. Frames of a fixed size follow each
//! other. The sound of DV stands inside its frames.
use super::*;
use crate::camera::{dv, vc3};
/// Size of the frame which begins with these bytes.
type Measure = fn(&[u8]) -> Option<usize>;

const HEAD: usize = 0x280;
struct Cursor {
    pos: u64,
    count: u64,
    usual: u64,
    broken: bool,
}
impl Cursor {
    fn new(first: u64, usual: u64) -> Self {
        // An offset like that of a file cut somewhere is no gap.
        Self {
            pos: first,
            count: first.div_ceil(usual),
            usual,
            broken: false,
        }
    }
    fn next(&mut self, input: &mut Input, layout: &mut Layout, measure: Measure) -> bool {
        layout.damaged = true;
        self.broken = true;
        let Some(next) = input.find(self.pos + 1, input.len, HEAD, |b| measure(b).is_some()) else {
            self.count += (input.len - self.pos) / self.usual;
            return false;
        };
        self.count += (next - self.pos).div_ceil(self.usual);
        self.pos = next;
        true
    }
    fn add(&mut self, t: &mut Track, n: usize) {
        let mut p = Packet::new(self.pos, n, self.count as f64 / t.fps);
        p.key = true;
        p.length = (1. / t.fps) as f32;
        p.broken = std::mem::take(&mut self.broken);
        t.packets.push(p);
        self.count += 1;
        self.pos += n as u64
    }
}
fn walk(input: &mut Input, layout: &mut Layout, t: &mut Track, measure: Measure) -> Option<()> {
    let first = input.find(0, input.len, HEAD, |b| measure(b).is_some())?;
    let usual = measure(input.peek(first, HEAD))? as u64;

    let mut c = Cursor::new(first, usual);
    layout.damaged = first > 0;
    while c.pos + usual <= input.len {
        index::active()?;
        let Some(n) = measure(input.peek(c.pos, HEAD)) else {
            if !c.next(input, layout, measure) {
                break;
            }
            continue;
        };
        if c.pos + n as u64 > input.len || t.packets.len() >= COUNT {
            break;
        }
        c.add(t, n)
    }
    layout.duration = c.count as f64 / t.fps;
    if c.pos < input.len {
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

fn embedded(input: &mut Input, t: &Track, p: &Packet) -> Option<(dv::System, dv::Voice, usize)> {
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
}
/// Tracks for the sound in the frames of a video track, one for each pair of
/// channels.
pub fn voices(input: &mut Input, t: &Track) -> Option<Vec<Track>> {
    let mut list: Vec<Track> = vec![];
    for p in &t.packets {
        index::active()?;
        let Some((s, v, half)) = embedded(input, t, p) else {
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

#[test]
fn recovered_frame_marks_only_the_first_packet_after_a_gap() {
    let mut t = Track::new(Codec::Dv, "");
    t.fps = 25.;
    let mut c = Cursor::new(61, 30);
    c.broken = true;
    c.add(&mut t, 30);
    c.add(&mut t, 30);
    assert!(t.packets[0].broken);
    assert!(!t.packets[1].broken);
    assert_eq!(t.packets[1].pos, 91);
    assert_eq!(t.packets[0].time, 3. / 25.);
}

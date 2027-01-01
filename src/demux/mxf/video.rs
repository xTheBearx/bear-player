//! Build MXF video packets from individual elements, fixed strides or picture headers.
use super::descriptors::{measure, signal};
use super::*;
/// Size of the picture that begins with these bytes, if they tell.
fn extent(codec: &Codec, b: &[u8]) -> Option<usize> {
    match codec {
        Codec::Dv => tape::system(b, None)
            .filter(|_| tape::begins(b))
            .map(|s| s.size),
        Codec::Dnx => vc3::header(b).map(|h| h.size),
        Codec::Prores => {
            prores::header(b).filter(|_| b[4..8] == *b"icpf")?;
            Some(number(&b[..4]) as usize)
        }
        _ => None,
    }
}

fn raw_size(t: &Track) -> Option<usize> {
    let [w, h] = t.size;
    match t.codec {
        Codec::Raw(four) => Some(measure(&four, w, h)),
        _ => None,
    }
}
/// The pictures of a track.
pub(super) fn video(input: &mut Input, layout: &mut Layout, f: &Found, e: &Entry) -> Option<Track> {
    let s = &f.streams[e.stream];
    let (mut t, rate) = describe(input, s, e)?;
    let (mut output, groups) = Pictures::new(f, e, s, &t);
    let own = matches!(t.codec, Codec::Dv | Codec::Dnx | Codec::Prores);

    let four = raw_size(&t);
    let end = input.len;
    if !output.clip && !own {
        output.individual(s, end)?;
    } else if own {
        for p in &s.pieces {
            output.scan(input, layout, &t.codec, p)?;
        }
    } else if let Some(size) = output.constant.or(four).filter(|&n| n > 0) {
        output.fixed(s, size, end)?;
    } else if let Some(framer) = frames::Framer::new(&t.codec) {
        framer
            .read_mxf(input, s, &mut t, groups)?
            .finish(&mut t, rate)?;
        return Some(t);
    }
    t.packets = output.packets;
    if t.codec.video() && !t.codec.intra() && frames::order(input, &mut t).is_none() {
        index::active()?
    }
    Some(t)
}

fn describe(input: &mut Input, s: &Stream, e: &Entry) -> Option<(Track, f64)> {
    let head = s.pieces.iter().take(64).find_map(|p| {
        let b = input.peek(p.pos, (p.size as usize).min(1 << 16));
        b.iter().take(64).any(|&v| v != 0).then(|| b.to_vec())
    });
    let head = head.unwrap_or_default();
    let (codec, private, tag) = if s.secret {
        (Codec::Other("Encrypted video".into()), vec![], "")
    } else {
        pictures(e.about, &head)
    };
    let mut t = Track::new(codec, tag);
    t.private = private;
    t.name = e.name.clone();

    dimensions(&mut t, e);
    let own = e.about.and_then(|a| a.ratio(0x3001));
    let rate = Some(e.rate).filter(|r| (1. ..=1000.).contains(r)).or(own);
    let rate = rate.filter(|r| (1. ..=1000.).contains(r)).unwrap_or(25.);
    t.fps = match t.codec {
        // Without a description only the pictures tell their rate.
        Codec::Dv if e.rate == 0. => tape::system(&head, None)?.fps,
        _ => rate,
    };

    parameters(&mut t, e, &head);
    Some((t, rate))
}
fn dimensions(t: &mut Track, e: &Entry) {
    let word = |tag| e.about.and_then(|a| a.word(tag)).unwrap_or(0);
    let (w, mut h) = (word(0x3203).min(1 << 16), word(0x3202).min(1 << 16));
    let scan = word(0x320c);
    t.interlaced = matches!(scan, 1 | 3);
    if scan == 1 {
        h *= 2
    }
    t.size = [w, h];
    t.signal = e.about.and_then(signal);
    // The shape of the shown picture.
    let shape = e.about.and_then(|a| a.ratio(0x320e));
    let shape = shape.filter(|_| w > 0).map(|v| v * h as f64 / w as f64);
    // Square pixels may only mean that nobody asked the stream.
    t.shape = shape.filter(|v| (v - 1.).abs() > 0.01);
}
fn parameters(t: &mut Track, e: &Entry, head: &[u8]) {
    let [w, h] = t.size;
    let scan = e.about.and_then(|a| a.word(0x320c)).unwrap_or(0);
    let coding = label(e.about, 0x3201);
    if t.codec == Codec::Avc && coding[..6] == [4, 1, 2, 2, 1, 0x32] {
        // Classes 50 and 100 differ in the seventh byte of the label.
        let class = if coding[6] == 0x21 || w < 1920 && w != 1280 {
            50
        } else {
            100
        };
        if !equipped(head) {
            t.private = intra(class, h, scan != 0)
        }
    }
}
struct Pictures {
    origin: f64,
    step: f64,
    key: bool,
    packets: Vec<Packet>,
    clip: bool,
    constant: Option<usize>,
    unit: u64,
}

struct Cursor {
    at: u64,
    stop: u64,
    broken: bool,
    usual: u64,
}
impl Cursor {
    fn resync(
        &mut self,
        input: &mut Input,
        layout: &mut Layout,
        codec: &Codec,
        output: &mut Pictures,
    ) -> bool {
        if !output.clip {
            return false;
        }
        layout.damaged = true;
        self.broken = true;
        let next = match output.constant {
            Some(n) => Some(self.at + n as u64),
            None => input.find(self.at + 1, self.stop, 640, |b| extent(codec, b).is_some()),
        };
        let Some(next) = next else {
            return false;
        };
        output.unit += (next - self.at).div_ceil(self.usual.max(1 << 14)).max(1);
        self.at = next;
        true
    }
}
impl Pictures {
    fn new(f: &Found, e: &Entry, s: &Stream, t: &Track) -> (Self, bool) {
        // Cameras of Sony put a group of pictures into one unit.
        let groups = matches!(t.codec, Codec::Mpeg4(_))
            && (s.pieces.len() as f64) < e.duration * e.rate * 0.9;
        let clip = clipped(e, s) || groups;
        let constant = f.sizes.get(&s.container).copied();
        let constant = constant.filter(|_| clip && !groups);

        let output = Pictures {
            origin: e.origin,
            step: 1. / t.fps,
            key: t.codec.intra() || !t.codec.video(),
            packets: vec![],
            clip,
            constant,
            unit: 0,
        };

        (output, groups)
    }
    fn put(&mut self, pos: u64, size: u64, unit: u64, broken: bool) -> Option<()> {
        let mut p = Packet::new(pos, size as usize, (unit as f64 - self.origin) * self.step);
        p.length = self.step as f32;
        p.key = self.key;
        p.broken = broken;
        self.packets.push(p);
        (self.packets.len() <= COUNT).then_some(())
    }
    fn individual(&mut self, s: &Stream, end: u64) -> Option<()> {
        for p in &s.pieces {
            if p.size > 0 && p.size < 1 << 28 && p.pos + p.size <= end {
                self.put(p.pos, p.size, p.unit, p.broken)?
            }
        }

        Some(())
    }

    fn cursor(&mut self, p: &Piece, end: u64) -> Cursor {
        if !self.clip {
            self.unit = p.unit;
        }
        Cursor {
            at: p.pos,
            stop: (p.pos + p.size).min(end),
            broken: p.broken,
            usual: self.constant.unwrap_or(0) as u64,
        }
    }
    fn scan(
        &mut self,
        input: &mut Input,
        layout: &mut Layout,
        codec: &Codec,
        p: &Piece,
    ) -> Option<()> {
        let mut c = self.cursor(p, input.len);
        while c.at + 640 <= c.stop {
            index::active()?;
            let size = extent(codec, input.peek(c.at, 640)).map(|n| n as u64);
            let Some(size) = size.filter(|&n| n >= 640) else {
                if !c.resync(input, layout, codec, self) {
                    break;
                }
                continue;
            };
            if c.at + size > c.stop && c.at + size > input.len {
                break;
            }
            self.put(c.at, size.min(c.stop - c.at), self.unit, c.broken)?;
            c.broken = false;
            self.unit += 1;
            c.usual = self.constant.map_or(size, |n| n as u64);
            c.at += c.usual;
        }
        Some(())
    }
    fn fixed(&mut self, s: &Stream, size: usize, end: u64) -> Option<()> {
        for p in &s.pieces {
            let stop = (p.pos + p.size).min(end);
            for at in (p.pos..stop).step_by(size) {
                if at + size as u64 <= stop {
                    self.put(at, size as u64, self.unit, false)?
                }
                self.unit += 1
            }
        }

        Some(())
    }
}

impl frames::Framer {
    fn read_mxf(
        mut self,
        input: &mut Input,
        s: &Stream,
        t: &mut Track,
        groups: bool,
    ) -> Option<Self> {
        let end = input.len;
        let mut chunks = vec![];
        let mut base = 0;
        if groups {
            base = self.prime(raw::sets(&t.codec, &t.private))?
        }
        for p in &s.pieces {
            let (mut at, stop) = (p.pos, (p.pos + p.size).min(end));
            while at < stop {
                index::active()?;
                let n = (stop - at).min(1 << 16);
                let b = input.get(at, n as usize)?;
                if n > 4096 && b.iter().all(|&v| v == 0) {
                    self.mark(f64::NAN, true)
                }
                self.push(b)?;
                chunks.push((base, at, n as u32));
                (at, base) = (at + n, base + n)
            }
        }
        t.joined = Some(Joined::Chunks(chunks));
        Some(self)
    }
}

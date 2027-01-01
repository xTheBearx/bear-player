//! Read program stream packs and DVD private substreams.
use super::*;
/// Sixteen bit sound of a DVD. The other sizes interleave their low bits.
fn lpcm(b: &[u8]) -> Option<Track> {
    let v = *b.get(5)?;
    let rate = [48000, 96000, 44100, 32000][(v >> 4 & 3) as usize];
    let channels = (v & 7) as usize + 1;
    let mut t = Track::new(Codec::Pcm, "DVD PCM");
    t.rate = rate;
    t.channels = channels;
    t.bits = [16, 20, 24, 0][(v >> 6) as usize];
    t.pcm = pcm::Encoding::new(16, 1, true).format(rate, mix::wave_order(channels));
    if v >> 6 != 0 || t.pcm.is_none() {
        t.codec = Codec::Other("DVD PCM with 20 or 24 bits".into())
    }
    Some(t)
}
/// Reads a program stream packet by packet, from any place on.
pub struct Program {
    layout: Layout,
    pos: u64,
    end: u64,
    streams: Vec<Stream>,
    clock: Clock,
    ended: bool,
}
impl Program {
    pub fn new(input: &Input) -> Self {
        let mut layout = Layout::new("MPEG-PS");
        layout.lead = false;
        Self {
            layout,
            pos: 0,
            end: input.len,
            streams: vec![],
            clock: Clock::default(),
            ended: false,
        }
    }
    fn search(input: &mut Input, pos: u64, end: u64) -> Option<u64> {
        input.find(pos, end, 64, |b| {
            b.starts_with(&[0, 0, 1, 0xba]) && b.get(4).is_some_and(|v| matches!(v >> 4, 2 | 4..=7))
        })
    }
    fn packet(&mut self, input: &mut Input) -> Option<()> {
        let pos = self.pos;
        let b = input.peek(pos, 512).to_vec();
        let id = if b.len() >= 4 && b[..3] == [0, 0, 1] {
            b[3]
        } else {
            0
        };
        let Some(n) = Self::packet_size(input, pos, id, &b) else {
            self.recover(input, &b);
            return Some(());
        };
        self.pos += n as u64;
        if !matches!(id, 0xbd | 0xc0..=0xef | 0xfd) {
            return Some(());
        }

        self.body(input, pos, n, &b)
    }
    fn body(&mut self, input: &mut Input, here: u64, n: usize, b: &[u8]) -> Option<()> {
        let id = b[3];
        let Some((mut from, pts, dts)) = header(b).filter(|h| h.0 > 0) else {
            return Some(());
        };

        let body = b.get(from..).unwrap_or_default();
        let bare = body.starts_with(&[0x0b, 0x77]) || crate::dts::sync(body).is_some();
        let (key, fresh) = if id == 0xbd && !bare {
            self.substream(body, &mut from)
        } else {
            self.identify(input, id, here + from as u64, n.saturating_sub(from))
        };
        let streams = &mut self.streams;
        if let Some(t) = fresh
            && streams.len() < 64
        {
            streams.push(Stream::new(key, t))
        }
        let Some(s) = streams.iter_mut().find(|s| s.id == key) else {
            return Some(());
        };
        if matches!(s.sink, Sink::None) || from >= n {
            return Some(());
        }
        let time = pts.map_or(f64::NAN, |p| self.clock.at(p, dts, s.lost));
        let size = (n - from).min((self.end - here).saturating_sub(from as u64) as usize);
        s.begin(here + from as u64, size, time);
        s.push(input.peek(here + from as u64, size))
    }

    fn identify(&self, input: &mut Input, id: u8, at: u64, n: usize) -> (usize, Option<Track>) {
        let key = id as usize;
        let fresh = if self.streams.iter().any(|s| s.id == key) {
            None
        } else {
            let more = input.peek(at, n);
            guess(id, more)
        };
        (key, fresh)
    }
    fn packet_size(input: &mut Input, pos: u64, id: u8, b: &[u8]) -> Option<usize> {
        match id {
            0xb9 => Some(4),
            0xba => match b.get(4).copied().unwrap_or(0) {
                0x40..=0x7f => b.get(13).map(|v| 14 + (*v as usize & 7)),
                0x20..=0x2f => Some(12),
                _ => None,
            },
            0xbb..=0xff => word(b, 4).map(|n| 6 + n).filter(|&n| {
                // A lost sector leaves something else behind a packet.
                let next = input.peek(pos + n as u64, 4);
                next.len() < 4 || next[..3] == [0, 0, 1] && next[3] >= 0xb9 || next == [0; 4]
            }),
            _ => None,
        }
    }
    fn recover(&mut self, input: &mut Input, b: &[u8]) {
        let (pos, end) = (self.pos, self.end);
        let Some(p) = Self::search(input, pos + 1, end) else {
            self.pos = end;
            return;
        };
        // Padding between sectors is not damage.
        if b.iter().take(4).any(|&v| v != 0) || p - pos > 4096 {
            self.layout.damaged = true;
            for s in &mut self.streams {
                s.lost |= s.length > 0
            }
        }
        self.pos = p;
    }
    fn substream(&self, body: &[u8], from: &mut usize) -> (usize, Option<Track>) {
        let sub = *body.first().unwrap_or(&0);
        let key = 0x100 + sub as usize;
        let known = self.streams.iter().any(|s| s.id == key);
        *from += match sub {
            0x80..=0x8f | 0xc0..=0xcf => 4,
            0xa0..=0xa7 => 7,
            _ => 0,
        };

        let fresh = if known {
            None
        } else {
            let name = format!("{sub:#04x}");
            match sub {
                0x80..=0x87 | 0xc0..=0xcf => Some(Track::new(Codec::Dolby, name)),
                0xa0..=0xa7 => lpcm(&body[1..]),
                0x88..=0x8f => Some(Track::new(Codec::Dts, name)),
                0x20..=0x3f => Some(Track::new(Codec::Other("DVD subtitles".into()), name)),
                _ => None,
            }
        };
        (key, fresh)
    }
    fn finish(self) -> Option<Layout> {
        let mut layout = self.layout;
        let streams = self.streams.into_iter();
        layout.tracks = streams
            .map(|s| s.finish(|entries, _| Joined::Chunks(entries)))
            .collect();
        // Titles without pictures are not program streams.
        arrange(layout)
    }
}
impl Walk for Program {
    fn step(&mut self, input: &mut Input) -> Option<bool> {
        index::active()?;
        for _ in 0..64 {
            if self.pos + 4 > self.end {
                if !std::mem::replace(&mut self.ended, true) {
                    self.streams.iter_mut().try_for_each(Stream::flush)?
                }
                return Some(false);
            }
            self.packet(input)?
        }
        Some(true)
    }
    fn last(&self) -> f64 {
        self.clock.seconds()
    }
    fn place(&self) -> u64 {
        self.pos
    }
    fn damaged(&self) -> bool {
        self.layout.damaged
    }
    fn steady(&self) -> bool {
        self.clock.steady()
    }
    fn layout(&self, _: &mut Input) -> Option<Layout> {
        Self {
            layout: self.layout.clone(),
            streams: self.streams.iter().map(Stream::part).collect(),
            clock: Clock::default(),
            ..*self
        }
        .finish()
    }
    fn enter(&self, input: &mut Input, pos: u64) -> Option<Box<dyn Walk>> {
        let pos = match pos {
            0 => 0,
            _ => Self::search(input, pos, self.end)?,
        };
        let mut layout = self.layout.clone();
        layout.damaged = false;
        Some(Box::new(Self {
            layout,
            pos,
            end: self.end,
            streams: self.streams.iter().map(|s| s.enter()).collect(),
            clock: self.clock.enter(),
            ended: false,
        }))
    }
}
pub fn program(input: &mut Input) -> Option<Layout> {
    let mut walk = Program::new(input);
    while walk.step(input)? {}
    walk.finish()
}
/// First picture of a menu on a DVD, with the video data from there on. Menus
/// may also contain sound and motion.
pub fn menu_picture(data: &[u8]) -> Option<(crate::Media, Vec<u8>)> {
    let mut input = Input::new(Box::new(std::io::Cursor::new(data.to_vec())))?;
    let layout = program(&mut input)?;
    let t = layout.tracks.iter().find(|t| t.codec == Codec::Mpeg)?;
    let first = t.packets.iter().find(|p| p.key && !p.broken)?;
    let joined = t.joined.as_ref()?;
    let video = joined.read(&mut input, first.pos, (joined.len() - first.pos) as usize)?;
    if t.size.contains(&0) || t.size[0] > 720 || t.size[1] > 576 {
        return None;
    }
    let mut m = crate::Media {
        w: t.size[0],
        h: t.size[1],
        fps: t.fps,
        ..Default::default()
    };
    let mut decoder = crate::codec::Picture::new(&mut m, t)?;
    decoder.packet(&mut m, video.get(..first.size as usize)?)?;
    (m.frames.len() == 1).then_some((m, video))
}

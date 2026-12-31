//! Read transport packets, recover synchronization and reassemble split PES headers.
use super::*;
/// Reads a transport stream packet by packet, from any place on.
pub struct Transport {
    layout: Layout,
    step: usize,
    pos: u64,
    end: u64,
    streams: Vec<Stream>,
    /// No table lists the streams.
    blind: bool,
    clock: Clock,
    /// Place of each identifier among the streams.
    map: Vec<u16>,
    ended: bool,
}
impl Transport {
    pub fn new(input: &mut Input, step: usize) -> Option<Self> {
        let mut layout = Layout::new(if step == 192 {
            "MPEG-TS (M2TS)"
        } else {
            "MPEG-TS"
        });
        layout.lead = false;
        let streams: Vec<Stream> = programs(input, step)?
            .into_iter()
            .map(|(pid, t)| Stream::new(pid, t))
            .collect();
        let mut map = vec![u16::MAX; 8192];
        for (i, s) in streams.iter().enumerate().rev() {
            map[s.id] = i as u16
        }
        Some(Self {
            layout,
            step,
            // A time code may come first.
            pos: Self::search(input, 0, step)
                .filter(|&p| p < step as u64)
                .unwrap_or(0),
            end: input.len,
            blind: streams.is_empty(),
            streams,
            clock: Clock::default(),
            map,
            ended: false,
        })
    }
    /// Not every byte with the value of a sync byte is one.
    fn search(input: &mut Input, pos: u64, step: usize) -> Option<u64> {
        input.find(pos, input.len, 5 * 204, |b| {
            (0..5).all(|i| b.get(i * step).is_none_or(|&v| v == 71))
        })
    }
    fn packet(&mut self, input: &mut Input) -> Option<()> {
        let b = input.peek(self.pos, 188);
        if b.len() < 188 || b[0] != 71 {
            return self.lost_sync(input);
        }
        let mut packet = [0; 188];
        packet.copy_from_slice(b);
        let here = self.pos;
        self.pos += self.step as u64;
        let c = cell(&packet)?;
        let Some(i) = self.lookup(&c) else {
            return Some(());
        };
        let s = &mut self.streams[i];
        if !s.accept(&c, here, &mut self.layout) {
            return Some(());
        }
        s.payload(c, here, &mut self.clock)
    }
    fn lost_sync(&mut self, input: &mut Input) -> Option<()> {
        self.pos = resync(input, self.pos, self.step)?;
        if self.pos + 188 > self.end {
            return Some(());
        }
        // Trailing or leading zeros alone are no loss.
        self.layout.damaged = true;
        for s in &mut self.streams {
            s.lost |= s.length > 0;
            s.open = false;
            s.head = None;
            s.count = None
        }
        Some(())
    }

    fn lookup(&mut self, c: &Cell<'_>) -> Option<usize> {
        if self.map[c.pid] == u16::MAX {
            if self.blind
                && c.start
                && self.streams.len() < 32
                && let Some((n, ..)) = header(c.data)
                && let Some(t) = guess(c.data[3], &c.data[n..])
            {
                self.map[c.pid] = self.streams.len() as u16;
                self.streams.push(Stream::new(c.pid, t))
            } else {
                return None;
            }
        }
        Some(self.map[c.pid] as usize)
    }
    fn finish(self) -> Option<Layout> {
        let (mut layout, step) = (self.layout, self.step);
        let streams = self.streams.into_iter();
        layout.tracks = streams
            .map(|s| {
                let pid = s.id;
                s.finish(|entries, length| Joined::Transport {
                    pid,
                    step,
                    entries,
                    length,
                })
            })
            .collect();
        arrange(layout)
    }
}
impl Walk for Transport {
    fn step(&mut self, input: &mut Input) -> Option<bool> {
        index::active()?;
        for _ in 0..512 {
            if self.pos + 188 > self.end {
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
            map: vec![],
            ..*self
        }
        .finish()
    }
    fn enter(&self, input: &mut Input, pos: u64) -> Option<Box<dyn Walk>> {
        let pos = Self::search(input, pos, self.step)?;
        let mut layout = self.layout.clone();
        layout.damaged = false;
        Some(Box::new(Self {
            layout,
            pos,
            streams: self.streams.iter().map(|s| s.enter()).collect(),
            clock: self.clock.enter(),
            map: self.map.clone(),
            ended: false,
            ..*self
        }))
    }
}
pub fn transport(input: &mut Input, step: usize) -> Option<Layout> {
    let mut walk = Transport::new(input, step)?;
    while walk.step(input)? {}
    walk.finish()
}

impl Stream {
    fn accept(&mut self, c: &Cell<'_>, here: u64, layout: &mut Layout) -> bool {
        if matches!(self.sink, Sink::None) || c.data.is_empty() {
            return false;
        }
        if c.scrambled {
            self.scrambled += 1;
            return false;
        }
        if let Some(last) = self.count.replace(c.count) {
            if last == c.count {
                return false;
            }
            if c.count != (last + 1) & 15 {
                layout.damaged = true;
                self.lost = true;
                self.head = None;
                if self.open {
                    // Later payload is still useful to a decoder.
                    self.begin(here, 0, f64::NAN)
                }
            }
        }
        true
    }

    fn begin_payload(&mut self, head: &[u8], at: u64, n: usize, time: f64) -> Option<()> {
        self.left = match word(head, 4)? {
            0 => None,
            size => Some((6 + size).saturating_sub(n)),
        };
        self.begin(at, n, time);

        Some(())
    }
    fn payload(&mut self, c: Cell<'_>, here: u64, clock: &mut Clock) -> Option<()> {
        if c.start {
            self.open = false;
            self.head = Some((here, vec![]))
        }
        let mut data = c.data;
        let gathered;
        if let Some((_, head)) = &mut self.head {
            head.extend_from_slice(data);
            let Some((n, pts, dts)) = header(head) else {
                if head.len() > 1024 {
                    self.head = None
                }
                return Some(());
            };
            let (at, head) = self.head.take()?;
            if n == 0 {
                self.lost = true;
                return Some(());
            }
            let time = pts.map_or(f64::NAN, |p| clock.at(p, dts, self.lost));
            self.begin_payload(&head, at, n, time)?;
            gathered = head;
            data = &gathered[n.min(gathered.len())..]
        }
        if self.open {
            self.push(data)?
        }
        Some(())
    }
}

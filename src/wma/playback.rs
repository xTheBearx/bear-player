//! Decode a seek range from the closest WMA Standard history checkpoint.
use super::*;
use std::ops::Range;

struct Playback {
    first: usize,
    frame: usize,
    end: usize,
    packet: usize,
    history: History,
    previous: Vec<[f64; 2]>,
}

impl Playback {
    fn new(track: &Track, frames: &Range<usize>) -> Option<Self> {
        if frames.start >= track.frames - 1 {
            return None;
        }
        let (packet, history) = track.checkpoint(frames.start);
        let frame = track.starts.get(packet).map_or(packet, |s| s.0);
        Some(Self {
            first: frames.start,
            packet,
            history,
            frame,
            end: (frames.end + 1).min(track.frames),
            previous: Vec::new(),
        })
    }

    fn feed(&mut self, track: &Track, bits: &mut Bits, next: usize, m: &mut Media) -> Option<()> {
        self.packet += 1;
        while self.frame < next && self.frame <= self.end {
            let current = if self.frame == track.frames {
                vec![[0.; 2]; track.n]
            } else {
                track.frame(bits, &mut self.history, self.frame > self.first)?
            };
            self.frame += 1;
            if self.frame <= self.first + 1 {
                continue;
            }
            if !self.previous.is_empty() {
                for (a, b) in self.previous[track.n..].iter().zip(&current) {
                    m.samples
                        .push(std::array::from_fn(|c| (a[c] + b[c]) as f32));
                }
            }
            self.previous = current;
        }
        Some(())
    }
}

impl Track {
    fn prepare_packet(
        &mut self,
        r: &mut (impl Read + Seek),
        base: u64,
        play: &mut Playback,
        partial: bool,
    ) -> Option<()> {
        let packet = play.packet;
        let history = &mut play.history;
        crate::index::active()?;
        if (self.size_bits > 0 || self.noise.is_some())
            && packet.is_multiple_of(128)
            && self.checkpoints.len() < 4096
            && partial
        {
            self.checkpoints
                .entry(packet)
                .or_insert_with(|| history.clone());
        }
        if self.probe_at == Some(packet) && play.frame < self.frames {
            let position = base.checked_add((packet * self.stride) as u64)?;
            self.select_layout(r, packet, history)?;
            r.seek(SeekFrom::Start(position)).ok()?;
        }
        if !self.starts.is_empty() {
            history.sizes = None
        }
        Some(())
    }

    pub(super) fn range(
        &mut self,
        r: &mut (impl Read + Seek),
        base: u64,
        m: &mut Media,
        frames: Range<usize>,
    ) -> Option<()> {
        let mut play = Playback::new(self, &frames)?;
        m.rate = self.rate as u32;
        m.origin = play.first * self.n;
        m.samples.clear();
        let mut bytes = vec![0; self.stride];
        let mut continuation = vec![0; self.stride];
        let offset = (play.packet * self.stride) as u64;
        r.seek(SeekFrom::Start(base.checked_add(offset)?)).ok()?;
        while play.frame <= play.end {
            self.prepare_packet(r, base, &mut play, frames.len() < self.frames)?;
            let (mut bits, next) = if play.frame < self.frames {
                self.read_packet(r, play.packet, &mut bytes, &mut continuation)?
            } else {
                (Bits::new(&[]), play.frame + 1)
            };
            play.feed(self, &mut bits, next, m)?;
        }
        Some(())
    }
}

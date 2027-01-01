//! Submit overlapping packet decodes and resume serial decoding after a failed job.
use super::*;

impl View {
    /// Go back to the state before the packets under way.
    pub(super) fn recall(&mut self, m: &mut Media) {
        if let Some(f) = self.flights.pop_front() {
            (m.w, m.h) = f.size;
            m.signal = f.signal;
            self.decoder = f.before;
            self.applied = f.applied;
            self.next = f.packet;
            self.flights.clear()
        }
    }

    fn limits(&self, m: &Media, t: &Track, (index, on): (usize, bool)) -> (usize, usize) {
        // Samples of two bytes and colours of one. Large pictures need much
        // memory, so there are only a few at a time.
        let room = (320 << 20) / (m.w * m.h * 6).max(1);
        let alone = self.crew.size() < 2;
        let limit = if self.card.is_some() {
            m.hardware.ahead()
        } else if alone {
            1
        } else {
            room.clamp(2, self.crew.size() + 1)
        };
        let end = if on && (!alone || self.card.is_some()) {
            t.packets.len()
        } else {
            self.places[index] as usize + 1
        };
        (limit, end)
    }

    /// Let other threads decode packets that are needed for a picture, and
    /// those after it when the pictures are shown one after the other.
    pub(super) fn hurry(
        &mut self,
        m: &mut Media,
        input: &mut Input,
        t: &Track,
        request: (usize, bool),
    ) {
        let (limit, end) = self.limits(m, t, request);
        while self.careful == 0 && self.flights.len() < limit && self.next < end {
            let i = self.next;
            if self.lost[i] {
                self.next += 1;
                continue;
            }

            let Some(job) = self.launch(m, input, t, request.0) else {
                break;
            };
            self.flights.push_back(job);
            self.next += 1;
        }
    }

    fn launch(
        &mut self,
        m: &mut Media,
        input: &mut Input,
        t: &Track,
        index: usize,
    ) -> Option<Flight> {
        let fps = m.fps;
        let before = self.decoder.save()?;
        let (applied, size, signal) = (self.applied, (m.w, m.h), m.signal);
        self.ready(m, t, self.next);
        let job = self.start_packet(m, input, t, index);
        m.fps = fps;
        let Some((shot, bytes)) = job else {
            self.decoder = before;
            self.applied = applied;
            (m.w, m.h) = size;
            m.signal = signal;
            return None;
        };
        Some(Flight {
            packet: self.next,
            bytes,
            shot,
            before,
            applied,
            size,
            signal,
        })
    }

    fn start_packet(
        &mut self,
        m: &mut Media,
        input: &mut Input,
        t: &Track,
        index: usize,
    ) -> Option<(Ticket<Shot>, usize)> {
        let i = self.next;
        let rank = self.ranks[i];
        let wanted = rank != NONE && rank as usize >= index;
        let data = t.data(input, &t.packets[i]);
        m.capture_info = true;
        let shot = data.as_ref().and_then(|d| {
            let crew = &self.crew;
            self.decoder.start(m, d, crew, wanted)
        });

        Some((shot?, data.map_or(0, |d| d.len())))
    }

    /// The result of the packet at the cursor. None if it is damaged.
    pub(super) fn land(&mut self, m: &mut Media, input: &mut Input, t: &Track) -> Option<Shot> {
        if let Some(f) = self.flights.front_mut() {
            let shot = std::mem::replace(&mut f.shot, Ticket::known(Shot::default()));
            if let Some(mut shot) = shot.wait() {
                if let Some(info) = &mut shot.info {
                    Arc::make_mut(info).bytes = f.bytes
                }
                self.flights.pop_front();
                return Some(shot);
            }
            if self.card.is_some() {
                self.fallen = true;
                return None;
            }
            // Decode it once more as it always was before there were jobs.
            // Damage seldom comes alone.
            self.recall(m);
            self.careful = 8
        }
        if self.card.is_some() {
            // What it has decoded is not in memory, so nobody else can go on.
            self.fallen = true;
            return None;
        }

        self.decode_serial(m, input, t)
    }

    fn decode_serial(&mut self, m: &mut Media, input: &mut Input, t: &Track) -> Option<Shot> {
        let i = self.cursor;
        self.careful = self.careful.saturating_sub(1);
        let fps = m.fps;
        self.ready(m, t, i);
        m.frames.clear();
        m.capture_info = true;
        m.info = None;
        let data = t.data(input, &t.packets[i]);
        let done = data.as_ref().and_then(|d| self.decoder.packet(m, d));
        m.fps = fps;
        let mut shot = Shot::default();
        if done? {
            if let Some(info) = m.info.as_mut() {
                Arc::make_mut(info).bytes = data.map_or(0, |d| d.len())
            }
            shot.info = m.info.take();
            shot.field = m.first_field;
            shot.pixels = Some(Pixels::Ready(Drawn {
                pixels: m.frames.pop()?,
                native: m.native,
            }))
        }
        self.next = i + 1;
        Some(shot)
    }
}

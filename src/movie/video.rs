//! Decode packets in parallel and present pictures in display order.

use super::*;

/// Width and height from the frame header of a JPEG picture.
fn jpeg_size(b: &[u8]) -> Option<(usize, usize)> {
    let mut i = 2;
    while b.get(i)? == &0xff {
        let kind = *b.get(i + 1)?;
        let word = |p: usize| Some((*b.get(p)? as usize) << 8 | *b.get(p + 1)? as usize);
        if matches!(kind, 0xc0..=0xcf) && !matches!(kind, 0xc4 | 0xc8 | 0xcc) {
            return Some((word(i + 7)?, word(i + 5)?));
        }
        i += if kind == 0xff { 1 } else { 2 + word(i + 2)? }
    }
    None
}

/// The picture requested and the closest substitute seen before it.
struct Search {
    index: usize,
    last: Option<Pixels>,
    absent: bool,
}

impl View {
    pub(super) fn recover_start(
        &mut self,
        m: &mut Media,
        input: &mut Input,
        t: &Track,
        clear_size: bool,
    ) -> Result<bool, String> {
        // A damaged beginning need not spoil the rest.

        let later: Vec<u32> = self.keys.iter().skip(1).take(8).copied().collect();
        for k in later {
            index::active().ok_or("Open cancelled")?;
            let rank = self.ranks[k as usize];
            if rank == NONE {
                continue;
            }
            if clear_size {
                (m.w, m.h) = (0, 0)
            }
            let done = self.show(m, input, t, rank as usize).is_some();
            if done && m.w > 0 && !self.failed.contains(&(rank as usize)) {
                return Ok(true);
            }
        }

        Ok(false)
    }
    /// Decoder and display order. Returns the times of the pictures as well.
    pub(super) fn new(
        m: &mut Media,
        input: &mut Input,
        t: &Track,
        holes: &Holes,
        track: usize,
    ) -> Option<(Self, Vec<f64>)> {
        let times = times(t, if t.fps > 0. { t.fps } else { 25. });
        let lost = lost(t, &times, holes);
        let mut order: Vec<u32> = (0..t.packets.len() as u32)
            .filter(|&i| !lost[i as usize] && !t.packets[i as usize].hidden)
            .collect();
        order.sort_by(|&a, &b| times[a as usize].total_cmp(&times[b as usize]));
        let mut ranks = vec![NONE; times.len()];
        let mut starts: Vec<f64> = Vec::with_capacity(order.len());
        for (rank, &i) in order.iter().enumerate() {
            ranks[i as usize] = rank as u32;
            let time = times[i as usize];
            // Equal times keep the order of the file.
            starts.push(starts.last().map_or(time, |&p| time.max(p + 1e-5)))
        }
        if order.is_empty() {
            return None;
        }
        let keys = (0..times.len() as u32)
            .filter(|&i| t.packets[i as usize].key && !lost[i as usize])
            .collect();
        m.fps = if t.fps > 0. {
            t.fps
        } else {
            pace(&starts).unwrap_or(25.)
        };
        (m.w, m.h) = (t.size[0], t.size[1]);
        if let Some(s) = t.signal {
            m.signal = s
        }
        match t.codec {
            // These describe the size in their own headers.
            Codec::Vp8 | Codec::Vp9 | Codec::Av1 | Codec::Prores | Codec::Dnx | Codec::Dv => {
                (m.w, m.h) = (0, 0)
            }
            Codec::Jpeg => {
                let first = order
                    .iter()
                    .find_map(|&i| t.data(input, &t.packets[i as usize]));
                if let Some((w, h)) = first.and_then(|b| jpeg_size(&b))
                    && (m.w == 0 || m.w != w || m.h != 2 * h)
                {
                    (m.w, m.h) = (w, h)
                }
            }
            _ => (),
        }
        // One side may be missing while the other is absurd.
        if m.w.max(m.h) > 16888 || m.w * m.h > 1 << 26 {
            return None;
        }
        let fps = m.fps;
        let decoder = Picture::new(m, t)?;
        m.fps = fps;
        let view = Self {
            track,
            decoder,
            ranks,
            places: order,
            keys,
            lost,
            cursor: 0,
            flights: Default::default(),
            crew: Crew::new(pool::threads()),
            entry: 0,
            next: 0,
            careful: 0,
            recovery: false,
            applied: 0,
            started: false,
            shown: None,
            pending: Default::default(),
            card: None,
            refusals: 0,
            fallen: false,
            resting: false,
            failed: Default::default(),
        };
        Some((view, starts))
    }
    /// Key packet from which a picture can be reached.
    fn key(&self, index: usize) -> usize {
        let packet = self.places[index];
        let n = self.keys.partition_point(|&k| k <= packet);
        let key = self.keys[..n].iter().rev().find(|&&k| {
            let rank = self.ranks[k as usize];
            rank == NONE || rank as usize <= index
        });
        *key.or(self.keys.first()).unwrap_or(&0) as usize
    }
    fn restart(&mut self, m: &mut Media, t: &Track, at: usize) {
        self.decoder.reset();
        // Records replace each other, single parameter sets add up.
        let n = t.changes.partition_point(|c| c.0 <= at);
        if t.private.is_empty() {
            for c in &t.changes[..n] {
                self.decoder.configure(m, &c.1)
            }
        } else {
            let data = t.changes[..n].last().map_or(&t.private, |c| &c.1);
            if n != self.applied || matches!(t.codec, Codec::Avc | Codec::Hevc | Codec::Vvc) {
                self.decoder.configure(m, data)
            }
        }
        self.applied = n
    }
    /// Go to a key packet.
    fn begin(&mut self, m: &mut Media, t: &Track, key: usize) {
        self.started = true;
        self.entry = key;
        self.cursor = key;
        self.next = key;
        self.careful = 0;
        self.flights.clear();
        self.pending.clear();
        let old = self.card.take();
        if m.hardware && self.refusals < REFUSALS && !self.resting {
            self.card = old.or_else(Session::new);
            if self.card.is_none() {
                self.refusals = REFUSALS
            }
        }
        if !self.decoder.equip(self.card.clone()) {
            self.card = None;
            self.refusals = REFUSALS
        }
        self.restart(m, t, key)
    }
    /// Bring the decoder up to date for a packet.
    fn ready(&mut self, m: &mut Media, t: &Track, i: usize) {
        // Pictures left out because they lead a key picture are no gap behind
        // it.
        let leads = |i: usize| {
            let n = self.keys.partition_point(|&k| (k as usize) < i);
            let key = self.keys[..n].last().map(|&k| t.packets[k as usize].time);
            key.is_some_and(|k| t.packets[i].time < k)
        };
        let mut before = (0..i).rev().take_while(|&i| self.lost[i]);
        if t.packets[i].key && before.any(|i| !leads(i)) {
            self.restart(m, t, i)
        }
        while let Some((from, data)) = t.changes.get(self.applied)
            && *from <= i
        {
            self.decoder.configure(m, data);
            self.applied += 1
        }
    }
    /// Go back to the state before the packets under way.
    fn recall(&mut self, m: &mut Media) {
        if let Some(f) = self.flights.pop_front() {
            (m.w, m.h) = f.size;
            m.signal = f.signal;
            self.decoder = f.before;
            self.applied = f.applied;
            self.next = f.packet;
            self.flights.clear()
        }
    }
    /// Let other threads decode packets that are needed for a picture, and
    /// those after it when the pictures are shown one after the other.
    fn hurry(&mut self, m: &mut Media, input: &mut Input, t: &Track, index: usize, on: bool) {
        // Samples of two bytes and colours of one. Large pictures need much
        // memory, so there are only a few at a time.
        let room = (320 << 20) / (m.w * m.h * 6).max(1);
        let alone = self.crew.size() < 2;
        let limit = if self.card.is_some() {
            hardware::AHEAD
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
        let fps = m.fps;
        while self.careful == 0 && self.flights.len() < limit && self.next < end {
            let i = self.next;
            if self.lost[i] {
                self.next += 1;
                continue;
            }
            let Some(before) = self.decoder.save() else {
                break;
            };
            let (applied, size, signal) = (self.applied, (m.w, m.h), m.signal);
            self.ready(m, t, i);
            let rank = self.ranks[i];
            let wanted = rank != NONE && rank as usize >= index;
            let data = t.data(input, &t.packets[i]);
            m.capture_info = true;
            let shot = data.as_ref().and_then(|d| {
                let crew = &self.crew;
                self.decoder.start(m, d, crew, wanted)
            });
            m.fps = fps;
            let Some(shot) = shot else {
                self.decoder = before;
                self.applied = applied;
                (m.w, m.h) = size;
                m.signal = signal;
                break;
            };
            self.flights.push_back(Flight {
                packet: i,
                bytes: data.map_or(0, |d| d.len()),
                shot,
                before,
                applied,
                size,
                signal,
            });
            self.next += 1
        }
    }
    /// The result of the packet at the cursor. None if it is damaged.
    fn land(&mut self, m: &mut Media, input: &mut Input, t: &Track) -> Option<Shot> {
        let i = self.cursor;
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
    pub(super) fn show(
        &mut self,
        m: &mut Media,
        input: &mut Input,
        t: &Track,
        index: usize,
    ) -> Option<()> {
        if self.shown == Some(index) && !m.frames.is_empty() {
            return Some(());
        }
        // Pictures shown in order let the threads work ahead.
        let on = self.shown.is_some_and(|s| s + 1 == index);
        if self.recovery != m.recovery {
            self.recall(m);
            self.recovery = m.recovery
        }
        if let Some((pixels, field, info)) = self.pending.remove(&index) {
            m.info = info;
            m.first_field = field;
            m.frames = vec![pixels];
            self.shown = Some(index);
            self.hurry(m, input, t, index, on);
            return Some(());
        }
        let mut last = std::mem::take(&mut m.frames).pop().map(|pixels| {
            Pixels::Ready(Drawn {
                pixels,
                native: m.native,
            })
        });
        if !on {
            last = None
        }
        if self.failed.contains(&index)
            && let Some(Pixels::Ready(d)) = last
        {
            m.frames = vec![d.pixels];
            self.shown = Some(index);
            return Some(());
        }

        let key = self.restart_if_needed(m, t, index);
        let mut search = Search {
            index,
            last,
            absent: false,
        };
        while self.cursor < t.packets.len() {
            let i = self.cursor;
            if self.lost[i] {
                // Later pictures may still use what it brings for them.
                if t.codec == Codec::Vvc
                    && let Some(data) = t.data(input, &t.packets[i])
                {
                    self.decoder.prepare(m, &data)
                }
                self.cursor += 1;
                self.next = self.next.max(self.cursor);
                continue;
            }
            self.hurry(m, input, t, index, on);
            let rank = self.ranks[i] as usize;
            let shot = self.land(m, input, t);
            if std::mem::take(&mut self.fallen) {
                // Begin again without the card.
                self.refusals += 1;
                self.resting = true;
                search.last = None;
                self.begin(m, t, key);
                continue;
            }
            if shot.is_none() {
                if !m.recovery {
                    return None;
                }
                m.recovered += 1;
                index::active()?
            }
            self.cursor += 1;
            self.next = self.next.max(self.cursor);
            if rank == NONE as usize {
                continue;
            }

            if self.store(m, &mut search, rank, shot.unwrap_or_default())? {
                self.hurry(m, input, t, index, on);
                return Some(());
            }
            if search.absent && search.last.is_some() {
                break;
            }
        }
        self.repeat_neighbour(m, index, search.last)
    }

    fn restart_if_needed(&mut self, m: &mut Media, t: &Track, index: usize) -> usize {
        let key = self.key(index);
        let wish = m.hardware && self.refusals < REFUSALS && !self.resting;
        if !self.started
            || wish != self.card.is_some()
            || self.shown.is_some_and(|s| index < s)
            || key > self.cursor
            || (self.places[index] as usize) < self.cursor
        {
            self.resting = false;
            self.begin(m, t, key)
        }
        self.pending.retain(|&k, _| k >= index);

        key
    }

    /// Returns true when this shot supplied the picture we want.
    fn store(
        &mut self,
        m: &mut Media,
        search: &mut Search,
        rank: usize,
        shot: Shot,
    ) -> Option<bool> {
        let index = search.index;
        m.info = None;
        if let Some(pixels) = shot.pixels {
            m.first_field = shot.field;
            if rank < index {
                m.info = shot.info;
                search.last = Some(pixels)
            } else {
                let d = pixels.draw()?;
                m.native = d.native;
                if rank == index {
                    m.frames = vec![d.pixels];
                    m.info = shot.info;
                    self.shown = Some(index);
                    return Some(true);
                }
                if search.absent && search.last.is_none() {
                    search.last = Some(Pixels::Ready(Drawn {
                        pixels: d.pixels.clone(),
                        ..d
                    }))
                }
                let room = LIMIT / (m.w * m.h * 3).max(1);
                if self.pending.len() >= room.clamp(2, 32) {
                    // Times that contradict the coding order.
                    if !m.recovery {
                        return None;
                    }
                    self.pending.pop_last();
                }
                self.pending
                    .insert(rank, (d.pixels, m.first_field, shot.info));
            }
        } else {
            // One that leads the key picture where decoding began only
            // lacks what comes before that.
            if rank >= self.ranks[self.entry] as usize || self.ranks[self.entry] == NONE {
                self.failed.insert(rank);
            }
            search.absent |= rank == index
        }

        Some(false)
    }

    fn repeat_neighbour(
        &mut self,
        m: &mut Media,
        index: usize,
        last: Option<Pixels>,
    ) -> Option<()> {
        let last = match last {
            Some(p) => {
                let d = p.draw()?;
                m.native = d.native;
                Some(d.pixels)
            }
            None => None,
        };
        // Nothing to show at this time: repeat a neighbour.
        let pixels = last.or_else(|| {
            let blank = m.recovery && m.w > 0 && !crate::containers::native();
            blank.then(|| vec![0; m.w * m.h * 3])
        });
        m.frames = vec![pixels?];
        self.shown = Some(index);
        Some(())
    }
}

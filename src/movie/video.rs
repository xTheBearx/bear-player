//! Decode packets in parallel and present pictures in display order.

use super::*;
use crate::codec::Queued;

mod jobs;
mod setup;

impl Media {
    /// Control inspection data for subsequent movie pictures. Movie readers
    /// enable it by default. After enabling, prepare the current picture again
    /// to request its block grid. Non-movie sources are unaffected.
    pub fn inspect_frames(&mut self, enabled: bool) {
        let Some(view) = self.movie.as_mut().and_then(|a| a.video.as_mut()) else {
            return;
        };
        if self.capture_info == enabled {
            return;
        }
        self.capture_info = enabled;
        self.info = None;
        if enabled {
            // A cached picture, including one decoded ahead in display order,
            // may lack a grid. Restart at the appropriate key packet on demand.
            view.started = false;
            view.shown = None;
            view.pending.clear();
        }
    }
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
        if m.hardware.enabled && self.refusals < REFUSALS && !self.resting {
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
}

impl View {
    /// Opening already decoded frame zero. Overlap its delivery with the
    /// dependencies of frame one, including references in decode order.
    /// Keep probes, direct surfaces and single-thread decoders synchronous.
    pub(super) fn prime_next(&mut self, m: &mut Media, input: &mut Input, t: &Track) {
        if self.crew.size() < 2
            || self.places.len() < 2
            || m.hardware.enabled
            || m.card != crate::Card::Nothing
            || self.card.is_some()
        {
            return;
        }
        if self.failed.contains(&0) || self.pending.contains_key(&1) || !self.flights.is_empty() {
            return;
        }
        // A strict probe switches to playback recovery before the cached
        // first picture is requested. Do not recall the new jobs on frame one.
        self.recovery = m.recovery;
        self.hurry(m, input, t, (1, false));
    }

    pub(super) fn show(
        &mut self,
        m: &mut Media,
        input: &mut Input,
        t: &Track,
        index: usize,
    ) -> Option<()> {
        if self.shown == Some(index) && !m.frames.is_empty() {
            return m.repeat_picture();
        }
        let last = m.previous_picture();
        // Pictures shown in order let the threads work ahead.
        let on = self.shown.is_some_and(|s| s + 1 == index);
        if self.recovery != m.recovery {
            self.recall(m);
            self.recovery = m.recovery
        }
        if let Some((pixels, field, info)) = self.pending.remove(&index) {
            m.info = info;
            m.first_field = field;
            m.show_picture(pixels.into_pixels())?;
            self.shown = Some(index);
            self.hurry(m, input, t, (index, on));
            return Some(());
        }
        self.uncached(m, (input, t), (index, on), last)
    }

    fn uncached(
        &mut self,
        m: &mut Media,
        (input, t): (&mut Input, &Track),
        (index, on): (usize, bool),
        last: Option<Pixels>,
    ) -> Option<()> {
        let mut last = last.filter(|_| on);
        if self.failed.contains(&index)
            && let Some(previous) = last.take()
        {
            m.frames = vec![previous.draw()?.pixels];
            self.shown = Some(index);
            return Some(());
        }

        let key = self.restart_if_needed(m, t, index);
        let search = Search {
            index,
            last,
            absent: false,
        };

        self.search(m, (input, t), (key, on), search)
    }

    fn skip_lost(&mut self, m: &mut Media, input: &mut Input, t: &Track) {
        let i = self.cursor;
        // Later pictures may still use what it brings for them.
        if t.codec == Codec::Vvc
            && let Some(data) = t.data(input, &t.packets[i])
        {
            self.decoder.prepare(m, &data)
        }
        self.cursor += 1;
        self.next = self.next.max(self.cursor);
    }

    fn retry_on_cpu(&mut self, m: &mut Media, t: &Track, key: usize, search: &mut Search) {
        // Begin again without the card.
        self.refusals += 1;
        self.resting = true;
        search.last = None;
        self.begin(m, t, key);
    }

    fn search(
        &mut self,
        m: &mut Media,
        (input, t): (&mut Input, &Track),
        (key, on): (usize, bool),
        mut search: Search,
    ) -> Option<()> {
        let index = search.index;
        while self.cursor < t.packets.len() {
            let i = self.cursor;
            if self.lost[i] {
                self.skip_lost(m, input, t);
                continue;
            }
            if self.try_packet(m, (input, t), (key, on), &mut search)? {
                self.hurry(m, input, t, (index, on));
                return Some(());
            }
            if search.absent && search.last.is_some() {
                break;
            }
        }

        self.repeat_neighbour(m, index, search.last)
    }

    fn try_packet(
        &mut self,
        m: &mut Media,
        (input, t): (&mut Input, &Track),
        (key, on): (usize, bool),
        search: &mut Search,
    ) -> Option<bool> {
        let index = search.index;
        self.hurry(m, input, t, (index, on));
        let rank = self.ranks[self.cursor] as usize;
        let shot = self.land(m, input, t);
        if std::mem::take(&mut self.fallen) {
            self.retry_on_cpu(m, t, key, search);
            return Some(false);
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
            return Some(false);
        }

        self.store(m, search, rank, shot.unwrap_or_default())
    }

    fn restart_if_needed(&mut self, m: &mut Media, t: &Track, index: usize) -> usize {
        let key = self.key(index);
        let available = self.refusals < REFUSALS && !self.resting;
        let wish = m.hardware.enabled && available;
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

        let Some(pixels) = shot.pixels else {
            self.note_missing(search, rank);
            return Some(false);
        };
        m.first_field = shot.field;
        if rank < index {
            m.info = shot.info;
            search.last = Some(pixels);
        } else if rank == index {
            m.show_picture(pixels)?;
            m.info = shot.info;
            self.shown = Some(index);
            return Some(true);
        } else {
            self.enqueue(m, search, rank, (pixels, shot.info))?;
        }
        Some(false)
    }

    fn note_missing(&mut self, search: &mut Search, rank: usize) {
        // One that leads the key picture where decoding began only
        // lacks what comes before that.
        if rank >= self.ranks[self.entry] as usize || self.ranks[self.entry] == NONE {
            self.failed.insert(rank);
        }
        search.absent |= rank == search.index;
    }

    fn enqueue(
        &mut self,
        m: &Media,
        search: &mut Search,
        rank: usize,
        (pixels, info): (Pixels, Option<Arc<FrameInfo>>),
    ) -> Option<()> {
        let queued = Queued::new(pixels, self.pending.len())?;
        if search.absent && search.last.is_none() {
            search.last = Some(queued.clone().into_pixels())
        }
        let room = LIMIT / (m.w * m.h * 3).max(1);
        if self.pending.len() >= room.clamp(2, 32) {
            // Times that contradict the coding order.
            if !m.recovery {
                return None;
            }
            self.pending.pop_last();
        }
        self.pending.insert(rank, (queued, m.first_field, info));

        Some(())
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

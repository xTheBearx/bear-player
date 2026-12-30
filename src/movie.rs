use crate::system::MediaFile as File;
// Playback of any container described by `demux`. Only packet positions and
// times stay in memory. Pictures and sound have independent cursors. Parts
// of a file that are missing or damaged are passed over: the last picture
// stays, the sound is silent, and decoding goes on at the next key picture.
use crate::{
    FrameInfo, LIMIT, Media, Timeline,
    codec::{Drawn, Picture, Pixels, Shot, Sound},
    demux::{self, Codec, Holes, Input, Layout, Track},
    dvd,
    hardware::{self, Session},
    index, network,
    pool::{self, Crew, Ticket},
    text,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
    sync::Arc,
};
/// Rank of packets which show nothing at a time of their own.
const NONE: u32 = u32::MAX;
/// How often a card may fail before it is left alone.
const REFUSALS: usize = 3;
pub(crate) mod quick;
type Waiting = (Vec<u8>, Option<usize>, Option<Arc<FrameInfo>>);
struct View {
    track: usize,
    decoder: Picture,
    /// Place of each packet in display order, and the packet at each place.
    ranks: Vec<u32>,
    places: Vec<u32>,
    keys: Vec<u32>,
    lost: Vec<bool>,
    cursor: usize,
    /// Packets being decoded by other threads, from the cursor on.
    flights: VecDeque<Flight>,
    crew: Crew,
    /// The key packet where decoding began.
    entry: usize,
    /// The next packet to start with.
    next: usize,
    /// Packets to decode one by one, after damage.
    careful: usize,
    /// How damage is dealt with in the packets under way.
    recovery: bool,
    /// Descriptions applied so far.
    applied: usize,
    started: bool,
    shown: Option<usize>,
    pending: BTreeMap<usize, Waiting>,
    /// The card that decodes, if it does so now.
    card: Option<Session>,
    /// How often it could not.
    refusals: usize,
    /// It cannot decode the packet at the cursor.
    fallen: bool,
    /// The processor decodes up to the next jump.
    resting: bool,
    /// Places whose packets gave no picture.
    failed: BTreeSet<usize>,
}
/// A packet that is being decoded.
struct Flight {
    packet: usize,
    bytes: usize,
    shot: Ticket<Shot>,
    /// The decoder and the count of descriptions before it.
    before: Picture,
    applied: usize,
    /// The picture size and colours before it, which headers may set.
    size: (usize, usize),
    signal: crate::color::Signal,
}
struct Ear {
    track: usize,
    decoder: Sound,
    /// First output sample and count of each packet.
    starts: Vec<i64>,
    counts: Vec<u32>,
    cursor: usize,
    total: usize,
}
pub(super) struct Movie {
    input: Input,
    layout: Layout,
    video: Option<View>,
    audio: Option<Ear>,
    tracks: usize,
    captions: Vec<Vec<text::Cue>>,
    languages: Vec<String>,
    chapters: Vec<(f64, String)>,
    /// Damage found by the parser is no reason to stop.
    tolerant: bool,
    missing: Vec<(f64, f64)>,
    notice: Option<String>,
    /// The time in the file that counts as the beginning.
    origin: f64,
    /// Only a part of the file is known so far.
    quick: Option<quick::Quick>,
}
/// Fill in unknown times from the ones before.
fn times(t: &Track, fps: f64) -> Vec<f64> {
    let mut next = 0.;
    t.packets
        .iter()
        .map(|p| {
            let time = if p.time.is_finite() { p.time } else { next };
            next = time
                + if p.length > 0. {
                    p.length as f64
                } else if fps > 0. && t.codec.video() {
                    1. / fps
                } else {
                    0.
                };
            time
        })
        .collect()
}
/// Packets that cannot be decoded because they or their references are gone.
fn lost(t: &Track, times: &[f64], holes: &Holes) -> Vec<bool> {
    let absent = |i: usize| t.joined.is_none() && holes.hit(t.packets[i].range());
    let last = (0..t.packets.len())
        .rev()
        .find(|&i| t.packets[i].key && !absent(i));
    let Some(last) = last else {
        return (0..t.packets.len()).map(absent).collect();
    };
    // H.264 to H.266 may also begin with gradually refreshed pictures.
    let mut waiting = !matches!(t.codec, Codec::Avc | Codec::Hevc | Codec::Vvc);
    // Pictures shown before a key picture but stored after it may need
    // pictures of the missing part.
    let mut lead = None;
    let mut out = vec![];
    for (i, p) in t.packets.iter().enumerate() {
        let mut gone = false;
        if absent(i) {
            waiting = true;
            gone = true
        } else if p.key {
            lead = (waiting && i > 0 || p.broken).then_some(times[i]);
            waiting = false
        } else if (p.broken || waiting) && i < last {
            waiting = true;
            gone = true
        } else {
            waiting = false;
            gone |= lead.is_some_and(|t| times[i] < t)
        }
        out.push(gone)
    }
    out
}
/// Average rate of regular steps between sorted times.
fn pace(starts: &[f64]) -> Option<f64> {
    let mut steps: Vec<f64> = starts.windows(2).map(|w| w[1] - w[0]).collect();
    if steps.is_empty() {
        return None;
    }
    steps.sort_by(f64::total_cmp);
    let middle = steps[steps.len() / 2];
    let regular: Vec<f64> = steps
        .into_iter()
        .filter(|s| (middle * 0.5..=middle * 1.5).contains(s))
        .collect();
    let fps = regular.len() as f64 / regular.iter().sum::<f64>();
    (0.001..=1000.).contains(&fps).then_some(fps)
}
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
impl View {
    /// Decoder and display order. Returns the times of the pictures as well.
    fn new(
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
    fn show(&mut self, m: &mut Media, input: &mut Input, t: &Track, index: usize) -> Option<()> {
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
        let mut absent = false;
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
                last = None;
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
            let shot = shot.unwrap_or_default();
            m.info = None;
            if let Some(pixels) = shot.pixels {
                m.first_field = shot.field;
                if rank < index {
                    m.info = shot.info;
                    last = Some(pixels)
                } else {
                    let d = pixels.draw()?;
                    m.native = d.native;
                    if rank == index {
                        m.frames = vec![d.pixels];
                        m.info = shot.info;
                        self.shown = Some(index);
                        self.hurry(m, input, t, index, on);
                        return Some(());
                    }
                    if absent && last.is_none() {
                        last = Some(Pixels::Ready(Drawn {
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
                absent |= rank == index
            }
            if absent && last.is_some() {
                break;
            }
        }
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
impl Ear {
    fn new(input: &mut Input, t: &Track, track: usize, open: bool) -> Option<(Self, usize)> {
        let some = t.packets.iter().take(8);
        let first: Vec<Vec<u8>> = some.filter_map(|p| t.data(input, p)).collect();
        let (mut decoder, rate) = Sound::new(t, &first)?;
        // Most codecs have packets of one length.
        let unit = first.iter().find_map(|b| {
            decoder.length(b).or_else(|| {
                let mut out = vec![];
                decoder.packet(b, &mut out)?;
                Some(out.len()).filter(|&n| n > 0)
            })
        });
        decoder.reset();
        let unit = unit.unwrap_or(1024);
        let mut before = 0;
        let mut counts = vec![];
        for (i, p) in t.packets.iter().enumerate() {
            let length = (p.length as f64 * rate as f64).round() as usize;
            let n = match (&t.codec, &t.pcm) {
                (Codec::Vorbis, _) => {
                    let Sound::Vorbis(d) = &decoder else {
                        return None;
                    };
                    let now = d.block(p.first).unwrap_or(before);
                    let n = if before > 0 { (before + now) / 4 } else { 0 };
                    before = now;
                    n
                }
                (Codec::Pcm, Some(f)) => p.size as usize / f.stride.max(1) * f.unit,
                (Codec::Opus | Codec::Flac | Codec::Alac | Codec::DvSound, _) if length > 0 => {
                    length
                }
                (Codec::Mpa | Codec::Dolby | Codec::Dts, _) if t.joined.is_some() && length > 0 => {
                    length
                }
                // The end of the last packet may be padding.
                _ if i + 1 == t.packets.len() && length > 0 && !open => length.min(unit),
                _ => unit,
            };
            counts.push(n.min(1 << 20) as u32)
        }
        let ear = Self {
            track,
            decoder,
            starts: vec![],
            counts,
            cursor: 0,
            total: 0,
        };
        Some((ear, rate))
    }
    /// Give every packet its place on the time line.
    fn place(&mut self, t: &Track, origin: f64, rate: usize) {
        // Rounded times and small gaps do not interrupt the sound.
        let slack = (rate as i64 * 60 / 1000).max(1);
        let mut pos = 0i64;
        // The first packet of some codecs only prepares the second one.
        let mut silent = true;
        for (i, p) in t.packets.iter().enumerate() {
            if p.time.is_finite() {
                let want = ((p.time - origin) * rate as f64).round() as i64;
                if silent {
                    pos = want
                } else if want - pos > slack || p.broken && want > pos {
                    pos = want
                }
            }
            self.starts.push(pos);
            pos += self.counts[i] as i64;
            silent &= self.counts[i] == 0
        }
        if t.end.is_finite() {
            pos = pos.min(((t.end - origin) * rate as f64).round() as i64)
        }
        self.total = pos.max(0) as usize
    }
    /// Decode a window that begins at `n` and ends with a packet.
    fn load(
        &mut self,
        m: &mut Media,
        input: &mut Input,
        t: &Track,
        n: usize,
        count: usize,
    ) -> Option<()> {
        let n = n as i64;
        let end = n + count as i64;
        // Ends of packets never decrease, unlike those of empty ones.
        let first = self.starts.partition_point(|&s| s <= n);
        let first = (0..first)
            .rev()
            .take_while(|&i| self.starts[i] + self.counts[i] as i64 > n)
            .last()
            .unwrap_or(first);
        if first != self.cursor {
            let unit = self.counts.get(first).copied().unwrap_or(1024) as usize;
            let mut from = first.saturating_sub(self.decoder.preroll(unit));
            // Nothing before a gap helps.
            if let Some(gap) = (from + 1..=first)
                .rev()
                .find(|&i| t.packets.get(i).is_some_and(|p| p.broken))
            {
                from = gap
            }
            self.decoder.reset();
            self.cursor = from
        }
        m.samples.clear();
        m.origin = n as usize;
        let mut out = vec![];
        while self.cursor < t.packets.len() {
            let i = self.cursor;
            let start = self.starts[i];
            if i >= first && start >= end {
                break;
            }
            let p = &t.packets[i];
            if p.broken {
                self.decoder.reset()
            }
            out.clear();
            let data = t.data(input, p);
            let done = data.and_then(|d| self.decoder.packet(&d, &mut out));
            self.cursor += 1;
            if done.is_none() {
                if !m.recovery {
                    self.cursor = usize::MAX;
                    return None;
                }
                m.recovered += u64::from(i >= first);
                out.clear();
                self.decoder.stumble()
            }
            if i < first {
                continue;
            }
            let count = self.counts[i] as usize;
            if out.len() < count && matches!(self.decoder, Sound::Vorbis(_)) {
                // Without its predecessor a block has no first half.
                let k = count - out.len();
                out.splice(..0, std::iter::repeat_n([0.; 2], k));
            }
            out.resize(count, [0.; 2]);
            let at = start - n;
            if at > m.samples.len() as i64 {
                m.samples.resize(at as usize, [0.; 2])
            }
            let skip = (-at).clamp(0, count as i64) as usize;
            m.samples.extend_from_slice(&out[skip..])
        }
        let left = self.total - n as usize;
        if m.samples.is_empty() {
            m.samples.resize(count, [0.; 2])
        }
        m.samples.truncate(left);
        Some(())
    }
}
impl Movie {
    fn new(
        m: &mut Media,
        mut input: Input,
        mut layout: Layout,
        selected: usize,
    ) -> Result<Self, String> {
        let tolerant = layout.damaged || layout.holes.any();
        m.recovery |= tolerant;
        let mut notice = None;
        let mut video = None;
        // A single picture beside sound is a cover rather than a film.
        let candidates = layout.tracks.iter().enumerate();
        let choice = candidates
            .filter(|(_, t)| t.codec.video() && !t.packets.is_empty())
            .min_by_key(|(_, t)| t.packets.len() == 1)
            .map(|v| v.0);
        let mut starts = vec![];
        if let Some(i) = choice {
            match View::new(m, &mut input, &layout.tracks[i], &layout.holes, i) {
                Some((v, s)) => (video, starts) = (Some(v), s),
                None => {
                    index::active().ok_or("Open cancelled")?;
                    notice = Some(format!(
                        "The {} video in this file is damaged",
                        layout.tracks[i].codec.name()
                    ))
                }
            }
        } else if let Some(t) = layout
            .tracks
            .iter()
            .find(|t| matches!(&t.codec, Codec::Other(_)) && t.size[0] > 0)
        {
            notice = Some(format!(
                "This file's video is {}, which cannot be decoded",
                t.codec.name()
            ))
        }
        let sounds: Vec<usize> = (0..layout.tracks.len())
            .filter(|&i| layout.tracks[i].codec.audio() && !layout.tracks[i].packets.is_empty())
            .collect();
        if selected >= sounds.len().max(1) {
            return Err("Could not open audio track".into());
        }
        let mut audio = None;
        if let Some(&i) = sounds.get(selected) {
            match Ear::new(&mut input, &layout.tracks[i], i, layout.open) {
                Some((e, rate)) => {
                    m.rate = rate as u32;
                    audio = Some(e)
                }
                None => {
                    index::active().ok_or("Open cancelled")?;
                    notice.get_or_insert(format!(
                        "The {} sound in this file cannot be decoded",
                        layout.tracks[i].codec.name()
                    ));
                }
            }
        } else if let Some(t) = layout
            .tracks
            .iter()
            .find(|t| matches!(&t.codec, Codec::Other(_)) && t.channels > 0)
        {
            notice.get_or_insert(format!(
                "This file's sound is {}, which cannot be decoded",
                t.codec.name()
            ));
        }
        if video.is_none() && audio.is_none() {
            return Err(notice.unwrap_or_else(|| "The file has no playable track".into()));
        }
        // Everything counts from the first picture or sound.
        let begin = audio.as_ref().and_then(|a| {
            let t = &layout.tracks[a.track];
            let mut heard = t.packets.iter().zip(&a.counts);
            let first = heard.find(|(p, n)| p.time.is_finite() && **n > 0)?.0;
            Some(first.time + t.skip)
        });
        let origin = layout.origin.unwrap_or_else(|| {
            let mut picture = starts.first().copied();
            if let Some(v) = video.as_ref().filter(|_| layout.damaged) {
                // The first picture counts even if it cannot be shown.
                let first = layout.tracks[v.track].packets.iter().take(32);
                let first = first.map(|p| p.time).fold(f64::NAN, f64::min);
                picture = picture.map(|t| t.min(first))
            }
            match (picture, begin) {
                (Some(v), Some(a)) if layout.lead => v.min(a),
                (Some(v), _) => v,
                (_, a) => a.unwrap_or(0.),
            }
        });
        if let Some(a) = &mut audio {
            a.place(&layout.tracks[a.track], origin, m.rate as usize);
            if a.total == 0 {
                audio = None
            }
        }
        if let Some(v) = &video {
            let t = &layout.tracks[v.track];
            for s in &mut starts {
                *s = (*s - origin).max(0.)
            }
            for i in 1..starts.len() {
                starts[i] = starts[i].max(starts[i - 1] + 1e-5)
            }
            let last = &t.packets[*v.places.last().unwrap_or(&0) as usize];
            let tail = Some(last.length as f64).filter(|&l| l > 0. && l < 10.);
            let end = starts.last().unwrap_or(&0.) + tail.unwrap_or(1. / m.fps);
            m.timeline = Timeline::new(starts, end)
        }
        let mut captions = vec![];
        let mut languages = vec![];
        for t in layout.tracks.iter_mut().filter(|t| t.codec.text()) {
            let mut cues = std::mem::take(&mut t.cues);
            for c in &mut cues {
                c.0 -= origin;
                c.1 -= origin
            }
            captions.push(cues);
            languages.push(t.language.clone())
        }
        let mut chapters = std::mem::take(&mut layout.chapters);
        for c in &mut chapters {
            c.0 = (c.0 - origin).max(0.)
        }
        let mut movie = Self {
            input,
            layout,
            video,
            audio,
            tracks: sounds.len(),
            captions,
            languages,
            chapters,
            tolerant,
            missing: vec![],
            notice,
            origin,
            quick: None,
        };
        if tolerant {
            movie.missing = movie.gaps(m, origin)
        }
        Ok(movie)
    }
    /// Parts of the time line without data.
    fn gaps(&self, m: &Media, origin: f64) -> Vec<(f64, f64)> {
        let mut out: Vec<(f64, f64)> = vec![];
        let mut end = 0f64;
        let mut add = |a: f64, b: f64| match out.last_mut() {
            Some(p) if a - p.1 < 0.05 => p.1 = p.1.max(b),
            _ => out.push((a, b)),
        };
        if let Some(v) = &self.video {
            let t = &self.layout.tracks[v.track];
            let times = times(t, m.fps);
            let mut order: Vec<usize> = (0..times.len()).collect();
            order.sort_by(|&a, &b| times[a].total_cmp(&times[b]));
            let step = 1. / m.fps;
            for i in order {
                let at = times[i] - origin;
                if v.lost[i] {
                    add(end.min(at), at + step)
                } else {
                    // Pictures may be far apart, unless data is known to be lost.
                    let least: f64 = if t.packets[i].broken { 0.2 } else { 1. };
                    if at - end > least.max(4. * step) {
                        add(end, at)
                    }
                }
                end = end.max(at + step)
            }
        } else if let Some(a) = &self.audio {
            let t = &self.layout.tracks[a.track];
            for (i, p) in t.packets.iter().enumerate() {
                let at = a.starts[i] as f64 / m.rate as f64;
                let stop = at + a.counts[i] as f64 / m.rate as f64;
                if t.joined.is_none() && self.layout.holes.hit(p.range()) {
                    add(end.min(at), stop)
                } else if at - end > 0.5 {
                    add(end, at)
                }
                end = end.max(stop)
            }
        }
        let total = self.duration(m);
        if total - end > if self.layout.damaged { 0.2 } else { 1. } {
            add(end, total)
        }
        // A frame here and there is no loss.
        out.retain(|r| r.1 - r.0 > 0.05);
        out
    }
    pub fn open(path: &Path, selected: usize) -> Result<Option<Media>, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (name, partial) = whole_name(&name);
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let mut chapters = vec![];
        let source: Box<dyn demux::Source> = if ext == "ifo" || ext == "dvd" {
            let (disc, c) = dvd::Disc::open(path).ok_or("Could not read this DVD title")?;
            chapters = c;
            Box::new(disc)
        } else {
            Box::new(File::open(path).map_err(|e| e.to_string())?)
        };
        let input = Input::new(source).ok_or("Could not read the file")?;
        let disc = !chapters.is_empty();
        let mut m = Media::default();
        let Some(mut a) = Self::read(&mut m, input, name, None, partial, selected)? else {
            return Ok(None);
        };
        if disc {
            // Chapters of a disc count pictures from the start of the title.
            a.chapters = chapters
        }
        Self::ready(m, a).map(Some)
    }
    fn ready(mut m: Media, mut a: Self) -> Result<Media, String> {
        a.begin(&mut m)?;
        if let Some(v) = &a.video {
            let t = &a.layout.tracks[v.track];
            let mut heads = vec![];
            let key = t.packets.iter().skip(3).find(|p| p.key);
            for p in t.packets.iter().take(3).chain(key) {
                heads.push(crate::details::read(&mut a.input, t, p))
            }
            m.pixel = crate::shape::pixel(t, &heads, [m.w, m.h])
        }
        m.movie = Some(Box::new(a));
        Ok(m)
    }
    fn read(
        m: &mut Media,
        mut input: Input,
        name: &str,
        origin: Option<f64>,
        partial: bool,
        selected: usize,
    ) -> Result<Option<Self>, String> {
        let Some(mut layout) = demux::open(&mut input, name, partial)? else {
            return Ok(None);
        };
        layout.origin = origin.or(layout.origin);
        for t in &mut layout.tracks {
            demux::frames::unshown(&mut input, t)
                .and_then(|_| demux::frames::lead(&mut input, t))
                .and_then(|_| demux::frames::reorder(&mut input, t))
                .ok_or("Open cancelled")?
        }
        Self::new(m, input, layout, selected).map(Some)
    }
    pub fn describe(&mut self, out: &mut crate::Details, m: &Media) {
        // The length needs the media with its movie, which is taken apart here.
        let length = self.duration(m);
        crate::details::layout(
            out,
            &mut self.input,
            &self.layout,
            Some((m, length)),
            &self.missing,
        )
    }
    /// Decode the first picture and sound.
    fn begin(&mut self, m: &mut Media) -> Result<(), String> {
        if self.audio.is_some() && self.sound(m, 0).is_none() {
            index::active().ok_or("Open cancelled")?;
            return Err("The sound in this file is damaged".into());
        }
        let Some(v) = &mut self.video else {
            return Ok(());
        };
        let t = &self.layout.tracks[v.track];
        let blank = m.w == 0;
        let mut ok = v.show(m, &mut self.input, t, 0).is_some() && m.w > 0 && m.h > 0;
        if (!ok || v.failed.contains(&0)) && (m.recovery || v.places.len() > 1) {
            // A damaged beginning need not spoil the rest.
            let recovery = std::mem::replace(&mut m.recovery, true);
            let later: Vec<u32> = v.keys.iter().skip(1).take(8).copied().collect();
            for k in later {
                index::active().ok_or("Open cancelled")?;
                let rank = v.ranks[k as usize];
                if rank == NONE {
                    continue;
                }
                if blank && !ok {
                    (m.w, m.h) = (0, 0)
                }
                let done = v.show(m, &mut self.input, t, rank as usize).is_some();
                if done && m.w > 0 && !v.failed.contains(&(rank as usize)) {
                    self.tolerant = true;
                    ok = true;
                    break;
                }
            }
            m.recovery = recovery | (self.tolerant && ok);
            if ok {
                v.shown = None
            }
        }
        if !ok || m.frames.is_empty() {
            index::active().ok_or("Open cancelled")?;
            if self.layout.holes.hit(0..1) {
                return Err(demux::START.into());
            }
            return Err(format!(
                "The {} video in this file is damaged or uses an unsupported feature",
                t.codec.name()
            ));
        }
        Ok(())
    }
    /// Decode a whole file from memory.
    pub fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
        let input = Input::new(Box::new(std::io::Cursor::new(b.to_vec())))?;
        let mut a = Self::read(m, input, "", None, false, 0).ok()??;
        if let Some(e) = &a.audio {
            if e.total > LIMIT / 8 {
                return None;
            }
            let mut all = Vec::with_capacity(e.total);
            while all.len() < a.audio.as_ref()?.total {
                a.sound(m, all.len())?;
                all.append(&mut m.samples)
            }
            m.samples = all;
            m.origin = 0
        }
        if let Some(v) = &mut a.video {
            let t = &a.layout.tracks[v.track];
            let mut all: Vec<Vec<u8>> = vec![];
            for i in 0..v.places.len() {
                v.show(m, &mut a.input, t, i)?;
                if (all.len() + 1) * m.frames[0].len() > LIMIT {
                    return None;
                }
                all.push(m.frames[0].clone())
            }
            m.frames = all
        }
        Some(())
    }
    /// The graphics card that decodes the video now, if one does.
    pub fn device(&self) -> Option<String> {
        self.video.as_ref()?.card.as_ref()?.device()
    }
    pub fn frame_count(&self) -> usize {
        self.video.as_ref().map_or(0, |v| v.places.len())
    }
    pub fn duration(&self, m: &Media) -> f64 {
        let sound = self.audio.as_ref().map_or(0., |a| a.total as f64);
        let known = (sound / m.rate as f64).max(m.timeline.duration(self.frame_count(), m.fps));
        if let Some(q) = &self.quick {
            q.duration(known)
        } else if self.tolerant {
            known.max(self.layout.duration)
        } else {
            known
        }
    }
    fn sound(&mut self, m: &mut Media, n: usize) -> Option<()> {
        let Some(a) = &mut self.audio else {
            m.samples.clear();
            return Some(());
        };
        if n >= a.total {
            return Some(());
        }
        let t = &self.layout.tracks[a.track];
        a.load(m, &mut self.input, t, n, 12288)
    }
}
/// The name a file will have when its download is complete, and whether its
/// present name says that it is not.
pub(crate) fn whole_name(name: &str) -> (&str, bool) {
    let mut name = name;
    let mut partial = false;
    while let Some((stem, end)) = name.rsplit_once('.')
        && [
            "part",
            "partial",
            "crdownload",
            "download",
            "opdownload",
            "!qb",
            "!ut",
            "bc!",
            "incomplete",
            "aria2",
            "tmp",
            "ytdl",
        ]
        .contains(&&*end.to_ascii_lowercase())
    {
        name = stem;
        partial = true
    }
    (name, partial)
}
impl Media {
    pub(super) fn movie_update(&mut self, n: usize, video: bool) -> Result<(), String> {
        let Some(mut a) = self.movie.take() else {
            return Ok(());
        };
        let ok = if !video {
            a.sound(self, n)
        } else if let Some(v) = &mut a.video {
            let n = n.min(v.places.len() - 1);
            v.show(self, &mut a.input, &a.layout.tracks[v.track], n)
        } else {
            Some(())
        };
        self.movie = Some(a);
        ok.ok_or_else(|| "Unsupported or damaged movie packet".into())
    }
    pub fn audio_tracks(&self) -> usize {
        self.movie
            .as_ref()
            .map_or(0, |m| m.tracks)
            .max(usize::from(!self.samples.is_empty()))
    }
    pub fn languages(&self) -> &[String] {
        self.movie.as_ref().map_or(&[], |m| m.languages.as_slice())
    }
    pub fn take_fonts(&mut self) -> Vec<Vec<u8>> {
        self.movie
            .as_mut()
            .map_or_else(Vec::new, |m| std::mem::take(&mut m.layout.fonts))
    }
    pub fn chapters(&self) -> &[(f64, String)] {
        self.movie.as_ref().map_or(&[], |m| m.chapters.as_slice())
    }
    pub fn subtitle_tracks(&self) -> &[Vec<text::Cue>] {
        self.movie.as_ref().map_or(&[], |m| m.captions.as_slice())
    }
    /// Time ranges in seconds for which a partly downloaded or damaged file
    /// has no pictures.
    pub fn missing(&self) -> &[(f64, f64)] {
        self.movie.as_ref().map_or(&[], |m| m.missing.as_slice())
    }
    /// Width of a pixel over its height.
    pub fn pixel(&self) -> f64 {
        if self.pixel > 0. { self.pixel } else { 1. }
    }
    /// Quarter turns to the right for display.
    pub fn turns(&self) -> usize {
        let video = self
            .movie
            .as_ref()
            .and_then(|a| Some((a, a.video.as_ref()?)));
        let angle = video.map_or(0, |(a, v)| a.layout.tracks[v.track].rotation);
        (angle.rem_euclid(360) as usize + 45) / 90 % 4
    }
    /// Why part of the file does not play, if so.
    pub fn notice(&self) -> Option<&str> {
        self.movie.as_ref()?.notice.as_deref()
    }
    pub fn playback_track(path: &Path, index: usize) -> Result<Self, String> {
        if network::remote(path) {
            return network::open(path, index);
        }
        if index == 0 {
            Self::playback(path)
        } else {
            Movie::open(path, index)?.ok_or_else(|| "Could not open audio track".to_owned())
        }
    }
}
#[test]
fn names_of_partial_files() {
    assert_eq!(whole_name("a.mkv"), ("a.mkv", false));
    assert_eq!(whole_name("a.mkv.part"), ("a.mkv", true));
    assert_eq!(whole_name("b.mp4.crdownload"), ("b.mp4", true));
    assert_eq!(whole_name("c.avi.!qB"), ("c.avi", true));
}
#[test]
fn pictures_after_a_gap_wait_for_a_key() {
    let mut t = Track::new(Codec::Avc, "");
    // Key, three pictures, key with a leading picture, one more.
    for (i, (time, key)) in [
        (0., true),
        (1., false),
        (2., false),
        (3., false),
        (5., true),
        (4., false),
        (6., false),
    ]
    .into_iter()
    .enumerate()
    {
        let mut p = demux::Packet::new(100 * i as u64, 100, time);
        p.key = key;
        t.packets.push(p)
    }
    let clocks = times(&t, 1.);
    let mut holes = Holes::default();
    assert_eq!(lost(&t, &clocks, &holes), [false; 7]);
    holes.add(150..160);
    assert_eq!(
        lost(&t, &clocks, &holes),
        [false, true, true, true, false, true, false]
    );
    holes.add(0..1);
    assert_eq!(
        lost(&t, &clocks, &holes),
        [true, true, true, true, false, true, false]
    );
}

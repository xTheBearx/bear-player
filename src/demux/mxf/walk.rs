//! Walk KLV elements and reconstruct content packages after damaged partitions.
use super::*;
impl Body {
    /// Add an element and return the number of its package.
    pub(super) fn add(&mut self, first: usize, pos: u64, count: Option<u16>) -> usize {
        let gap = self.gap.take();
        if first == 0 || gap.is_some() || self.packages.is_empty() || self.seen.contains(&first) {
            self.seen.clear();
            self.packages.push(Package {
                pos,
                count,
                first,
                gap,
            })
        }
        self.seen.push(first);
        let n = self.packages.len() - 1;
        let p = &self.packages[n];
        if p.gap.is_none() {
            let place = self.places.entry(first).or_default();
            place.0 += pos - p.pos;
            place.1 += 1
        }
        n
    }
    /// Bytes between packages that follow each other.
    fn pace(&self) -> f64 {
        let whole = self.packages.windows(2).filter(|w| w[1].gap.is_none());
        let sum = whole.fold((0, 0), |s, w| (s.0 + w[1].pos - w[0].pos, s.1 + 1));
        if sum.1 > 0 {
            sum.0 as f64 / sum.1 as f64
        } else {
            f64::INFINITY
        }
    }

    fn gap_unit(&self, i: usize, guess: u64, counter: Option<(u64, u16)>) -> u64 {
        // The first counter after the gap is exact.
        let run = self.packages[i..].iter().enumerate();
        let mut run = run.take_while(|(k, p)| *k == 0 || p.gap.is_none());
        let next = run.find_map(|(k, p)| p.count.map(|c| (k as u64, c)));
        match (next, counter) {
            (Some((k, now)), Some((unit, before))) => {
                // It starts again after 65536 units.
                let near = unit + now.wrapping_sub(before) as u64;
                let turns = (guess + k).saturating_sub(near).saturating_add(32768) >> 16;
                (near + (turns << 16)).saturating_sub(k)
            }
            // Most counters start with zero.
            (Some((k, now)), None) if now as u64 >= k => {
                let exact = now as u64 - k;
                let near = exact.abs_diff(guess) <= 50 + guess / 10;
                if near { exact } else { guess }
            }
            _ => guess,
        }
    }
    /// The edit unit of each package. Counters tell how many are missing in
    /// a gap, otherwise its size.
    pub(super) fn units(&self) -> Vec<u64> {
        let pace = self.pace();
        let start = |p: &Package| {
            let (sum, n) = self.places.get(&p.first).copied().unwrap_or_default();
            p.pos as f64 - sum as f64 / n.max(1) as f64
        };
        let mut out: Vec<u64> = Vec::with_capacity(self.packages.len());
        // Unit and value of the last counter.
        let mut counter: Option<(u64, u16)> = None;
        for (i, p) in self.packages.iter().enumerate() {
            let last = out.last().copied();
            let mut unit = last.map_or(0, |n| n + 1);
            if let Some(gap) = p.gap {
                let from = if i > 0 {
                    start(&self.packages[i - 1])
                } else {
                    gap as f64
                };
                let more = ((start(p) - from) / pace).round().max(0.) as u64;
                let guess = last.unwrap_or(0) + more;

                unit = self.gap_unit(i, guess, counter).max(last.unwrap_or(0))
            }
            if let Some(c) = p.count {
                counter = Some((unit, c))
            }
            out.push(unit)
        }
        out
    }
}

struct Element {
    kind: Kind,
    key: [u8; 16],
    pos: u64,
    from: u64,
    size: u64,
}
impl Element {
    fn system(&self) -> bool {
        let key = self.key;
        matches!(key[12], 4 | 0x14) && key[13] == 1 && key[14] == 1
    }
    fn at(b: &[u8], pos: u64, end: u64) -> Option<Self> {
        let key: Option<[u8; 16]> = b.get(..16).and_then(|b| b.try_into().ok());
        // A length beyond the end is that of the last value, or damage.
        let known = header(b).filter(|h| match h.0 {
            Kind::Essence | Kind::Secret => true,
            _ => pos + h.1 + h.2 <= end,
        });

        let ((kind, head, size), key) = known.zip(key)?;
        Some(Self {
            kind,
            key,
            pos,
            from: pos + head,
            size,
        })
    }
    fn read(&self, input: &mut Input, budget: &mut usize, most: usize) -> Option<Vec<u8>> {
        let n = (self.size as usize).min(most);
        *budget = budget.checked_sub(n)?;
        input.get(self.from, n).map(<[u8]>::to_vec)
    }
}
#[derive(Default)]
struct Scan {
    found: Found,
    container: usize,
    budget: usize,
    total: usize,
    // A gap in front of all essence.
    gap: Option<u64>,
}
pub(super) fn walk(input: &mut Input, layout: &mut Layout) -> Option<Found> {
    let mut scan = Scan {
        budget: 256 << 20,
        ..Default::default()
    };
    let head = input.peek(0, RUN_IN + 32);
    let run = start(head).unwrap_or(0) as u64;
    let mut pos = run;
    while pos + 17 <= input.len {
        index::active()?;
        let len = input.len;
        let b = input.peek(pos, 32);

        let end = len.max(scan.found.footer + run);
        let Some(value) = Element::at(b, pos, end) else {
            let Some(next) = scan.recover(input, layout, pos)? else {
                break;
            };
            pos = next;
            continue;
        };
        scan.process(input, layout, &value)?;
        pos = value.from + value.size
    }

    Some(scan.finish(layout, pos, run, input.len))
}
impl Scan {
    fn finish(self, layout: &mut Layout, pos: u64, run: u64, len: u64) -> Found {
        let mut f = self.found;
        f.place();
        let end = pos.max(if f.footer > 0 { f.footer + run + 17 } else { 0 });
        if end > len {
            layout.truncated(len, end)
        }
        f
    }
    fn recover(&mut self, input: &mut Input, layout: &mut Layout, pos: u64) -> Option<Option<u64>> {
        let b = input.peek(pos, 32);
        // Avid adds sets with keys of its own.
        if let Some(next) = foreign(b).map(|n| pos + n)
            && header(input.peek(next, 32)).is_some()
        {
            return Some(Some(next));
        }
        layout.damaged = true;
        self.found.bodies.iter_mut().for_each(|b| {
            b.gap.get_or_insert(pos);
        });
        self.gap.get_or_insert(pos);
        let next = input.find(pos + 1, input.len, 32, |b| {
            let sure = |k| !matches!(k, Kind::Other);
            header(b).is_some_and(|h| sure(h.0) && h.2 < 1 << 40)
        });
        index::active()?;

        Some(next)
    }

    fn system(&mut self, value: &Element, data: Option<Vec<u8>>) {
        let count = data.filter(|b| value.key[12] == 4 && b.len() == 7);
        let count = count.map(|b| u16::from_be_bytes([b[5], b[6]]));
        body(&mut self.found, self.container, &mut self.gap).add(0, value.pos, count);
    }
    fn process(&mut self, input: &mut Input, layout: &mut Layout, value: &Element) -> Option<()> {
        let mut read = |n| value.read(input, &mut self.budget, n);
        match value.kind {
            Kind::Partition => {
                if let Some(b) = read(88).filter(|b| b.len() >= 64) {
                    self.partition(&b)
                }
            }
            Kind::Metadata => {
                if let Some(b) = read(1 << 20) {
                    self.found.metadata(&b, value.key[14])
                }
            }
            Kind::Index => {
                if let Some(b) = read(1 << 16) {
                    self.found.index(&b)
                }
            }
            Kind::System if value.system() => {
                let data = read(7);
                self.system(value, data);
            }
            Kind::Essence | Kind::Secret => self.essence(value)?,
            Kind::Fill if value.size > 8192 => {
                layout.padding.push(value.from..value.from + value.size)
            }
            _ => (),
        }
        (self.total <= COUNT).then_some(())
    }
    fn partition(&mut self, b: &[u8]) {
        let f = &mut self.found;
        f.footer = f.footer.max(number(&b[24..32]));
        let id = number(&b[60..64]) as usize;
        if id > 0 {
            // Essence after a lost partition has no container.
            if self.container == 0 {
                f.streams.iter_mut().for_each(|s| s.container = id);
                f.bodies.iter_mut().for_each(|b| b.container = id)
            }
            self.container = id
        }
    }
    fn essence(&mut self, value: &Element) -> Option<()> {
        self.total += 1;
        let container = self.container;
        let f = &mut self.found;
        let place = f.stream_id(container, value.key, value.kind == Kind::Secret)?;
        let (pos, from, size) = (value.pos, value.from, value.size);
        let body = body(f, container, &mut self.gap);
        let unit = body.add(place + 1, pos, None);
        f.streams[place].pieces.push(Piece {
            pos: from,
            size,
            unit: unit as u64,
            broken: false,
        });
        Some(())
    }
}
impl Found {
    fn stream_id(&mut self, container: usize, key: [u8; 16], secret: bool) -> Option<usize> {
        let streams = &mut self.streams;
        let place = streams
            .iter()
            .position(|s| s.container == container && s.key == key);
        let place = place.unwrap_or(streams.len());
        if place == 256 {
            return None;
        }
        if place == streams.len() {
            streams.push(Stream {
                container,
                key,
                secret,
                pieces: vec![],
            })
        }

        Some(place)
    }
    fn metadata(&mut self, b: &[u8], kind: u8) {
        let set = Set {
            kind,
            values: values(b),
        };
        // Later copies of the metadata are more complete.
        if let Some(id) = set.get(0x3c0a).map(<[u8]>::to_vec) {
            if set.kind == 0x30 && !self.makers.contains(&id) {
                self.makers.push(id.clone())
            }
            if self.sets.len() < 1 << 16 {
                self.sets.insert(id, set);
            }
        }
    }
    fn index(&mut self, b: &[u8]) {
        let set = Set {
            kind: 0,
            values: values(b),
        };
        if let (Some(id), Some(n)) = (set.word(0x3f07), set.word(0x3f05))
            && n > 0
        {
            self.sizes.entry(id).or_insert(n);
        }
        let length = |tag| set.long(tag).filter(|v| (0..1 << 40).contains(v));
        if let (Some(a), Some(n)) = (length(0x3f0c), length(0x3f0d)) {
            self.units = self.units.max((a + n) as u64);
            if let Some(rate) = set.ratio(0x3f0b) {
                self.rate = rate;
                self.seconds = self.seconds.max((a + n) as f64 / rate)
            }
        }
    }
    fn place(&mut self) {
        for b in &self.bodies {
            let units = b.units();
            // Without counters a gap may have taken more than its size tells.
            let vague = b.packages.iter().all(|p| p.count.is_none());
            let streams = self.streams.iter_mut();
            for s in streams.filter(|s| s.container == b.container) {
                for p in &mut s.pieces {
                    let package = p.unit as usize;
                    p.broken = vague && b.packages[package].gap.is_some();
                    p.unit = units[package]
                }
                for i in 1..s.pieces.len() {
                    s.pieces[i].broken |= s.pieces[i].unit > s.pieces[i - 1].unit + 1
                }
            }
        }
    }
}
/// The container with this number. A gap at the start belongs to the first.
fn body<'a>(f: &'a mut Found, container: usize, gap: &mut Option<u64>) -> &'a mut Body {
    let list = &mut f.bodies;
    let i = list.iter().position(|b| b.container == container);
    let i = i.unwrap_or_else(|| {
        list.push(Body {
            container,
            gap: *gap,
            ..Default::default()
        });
        list.len() - 1
    });
    *gap = None;
    &mut list[i]
}

#[test]
fn package_counter_rollover_and_missing_counter_estimates() {
    let mut body = Body::default();
    body.add(0, 10, Some(0xffff));
    body.gap = Some(20);
    body.add(0, 40, Some(2));
    assert_eq!(body.gap_unit(1, 3, Some((0, 0xffff))), 3);
    assert_eq!(body.gap_unit(1, 65539, Some((0, 0xffff))), 65539);
    body.packages[1].count = None;
    assert_eq!(body.gap_unit(1, 123, None), 123);
}

//! Read AAC block elements, apply coupling and mix their channels.

use super::*;

/// Coupling channel: a spectrum or signal added to other elements.
struct Coupling {
    /// Before noise shaping, before the transform, or 3 for after it.
    point: usize,
    /// Kind, tag and channel selection of each target.
    targets: Vec<(usize, usize, usize)>,
    gains: Vec<Vec<f64>>,
    source: Channel,
    signal: Vec<f32>,
}
impl Coupling {
    fn parse(r: &mut Bits, c: Context, rng: &mut u32) -> Option<Self> {
        let independent = r.flag()?;
        let mut targets = vec![];
        let mut lists = 0;
        for _ in 0..=r.get(3)? {
            let kind = r.get(1)?;
            let tag = r.get(4)?;
            let select = if kind == PAIR { r.get(2)? } else { 2 };
            lists += if select == 3 { 2 } else { 1 };
            targets.push((kind, tag, select));
        }
        let late = r.flag()?;
        let point = match (independent, late) {
            (true, _) => 3,
            (_, late) => late as usize,
        };
        let sign = r.flag()?;
        let scale = [0.125, 0.25, 0.5, 1.][r.get(2)?];
        let source = Channel::parse(r, c, None, rng)?;
        let gains = Self::gains(r, &source.books, (lists, point), (sign, scale))?;
        Some(Self {
            point,
            targets,
            gains,
            source,
            signal: vec![],
        })
    }
    fn gains(
        r: &mut Bits,
        books: &[usize],
        layout: (usize, usize),
        coding: (bool, f64),
    ) -> Option<Vec<Vec<f64>>> {
        let (lists, point) = layout;
        let (sign, scale) = coding;
        let mut gains = vec![];
        for list in 0..lists {
            let common = list == 0 || point == 3 || r.flag()?;
            let len = books.len().max(1);
            let bands = if list == 0 {
                vec![1.; len]
            } else if common {
                let gain = r.code(17)? as i32 - 60;
                vec![2f64.powf(-scale * gain as f64); len]
            } else {
                Self::band_gains(r, books, sign, scale)?
            };
            gains.push(bands)
        }

        Some(gains)
    }
    fn signed_gain(gain: i32, sign: bool) -> (i32, f64) {
        if sign {
            (gain >> 1, if gain & 1 != 0 { -1. } else { 1. })
        } else {
            (gain, 1.)
        }
    }
    fn band_gains(r: &mut Bits, books: &[usize], sign: bool, scale: f64) -> Option<Vec<f64>> {
        let mut bands = vec![1.; books.len().max(1)];
        let mut gain = 0;
        let mut value = 1.;
        for (band, &book) in bands.iter_mut().zip(books) {
            let delta = if book == 0 {
                0
            } else {
                r.code(17)? as i32 - 60
            };
            if delta != 0 {
                gain += delta;
                let (t, s) = Self::signed_gain(gain, sign);
                value = s * 2f64.powf(-scale * t as f64)
            }

            *band = value;
        }
        Some(bands)
    }
    /// Gains for one channel of an element.
    fn lists(&self, kind: usize, tag: usize, ch: usize) -> Vec<&Vec<f64>> {
        let mut v = vec![];
        let mut i = 0;
        for &(k, t, select) in &self.targets {
            if (k, t) == (kind, tag) {
                let own = match select {
                    0 => true,
                    3 => true,
                    1 => ch == 1,
                    _ => ch == 0,
                };
                if own {
                    v.extend(self.gains.get(i + usize::from(select == 3 && ch == 1)))
                }
            }
            i += if select == 3 { 2 } else { 1 }
        }
        v
    }
    fn spectrum(&self, lists: &[&Vec<f64>], x: &mut [f64; 1024]) {
        for gain in lists {
            for (i, start, end) in self.source.w.bands() {
                if self.source.books[i] == 0 {
                    continue;
                }
                for j in start..end {
                    x[j] += gain[i] * self.source.x[j]
                }
            }
        }
    }
}
impl Decoder {
    fn setup(&mut self, idx: usize, nc: usize) -> Option<(Context, bool)> {
        if self.setup.as_ref().is_none_or(|s| s.0 != nc) {
            let setup = Setup::of(nc)?;
            self.enhanced = setup.replicated == Some(true) && !setup.half;
            self.basic = setup.replicated == Some(false);
            self.setup = Some((nc, setup));
            self.tracks.clear();
        }
        let setup = &mut self.setup.as_mut()?.1;
        let c = Context {
            idx,
            object: setup.object,
            frame: setup.frame,
        };
        let half = setup.half;
        Some((c, half))
    }
    pub(super) fn block(
        &mut self,
        r: &mut Bits,
        idx: usize,
        nc: usize,
        out: &mut Pcm,
    ) -> Option<()> {
        if idx >= 13 || out.len() + 1024 > LIMIT / 8 {
            return None;
        }
        let (c, half) = self.setup(idx, nc)?;
        // Make perceptual noise reproducible across seeks without storing RNG checkpoints.
        self.rng = r.data[r.pos / 8..]
            .iter()
            .fold(0x72154b7du32, |v, &b| v.rotate_left(5) ^ b as u32);

        let mut block = Block {
            c,
            half,
            elements: vec![],
            couplings: vec![],
        };
        block.read(self, r)?;
        block.render(self, out)
    }
}
struct Block {
    c: Context,
    half: bool,
    elements: Vec<Parsed>,
    couplings: Vec<(usize, Coupling)>,
}

fn skip_data(r: &mut Bits) -> Option<()> {
    // Data stream element.
    r.skip(4)?;
    let align = r.flag()?;
    let mut n = r.get(8)?;
    if n == 255 {
        n += r.get(8)?
    }
    if align {
        r.pos = r.pos.next_multiple_of(8)
    }
    r.skip(8 * n)
}

impl Block {
    fn read(&mut self, decoder: &mut Decoder, r: &mut Bits) -> Option<()> {
        while let Some(id) = r.get(3) {
            match id {
                SINGLE | PAIR | LOW => self.audio(decoder, r, id)?,
                COUPLING => {
                    let tag = r.get(4)?;
                    if self.couplings.len() >= 16 {
                        return None;
                    }
                    self.couplings
                        .push((tag, Coupling::parse(r, self.c, &mut decoder.rng)?));
                }
                4 => skip_data(r)?,
                5 => {
                    let places = program(r)?;
                    if self.elements.is_empty() {
                        decoder.setup.as_mut()?.1.places = places
                    }
                }
                6 => {
                    if !self.fill(decoder, r)? {
                        break;
                    }
                }
                _ => break,
            }
        }
        // Some streams omit the final marker or truncate a trailing fill.
        (!self.elements.is_empty()).then_some(())
    }

    fn audio(&mut self, decoder: &mut Decoder, r: &mut Bits, id: usize) -> Option<()> {
        let elements = &mut self.elements;
        let tag = r.get(4)?;
        let ch = decoder.element(r, self.c, id, tag)?;
        if elements.len() >= 64 || elements.iter().any(|e| (e.kind, e.tag) == (id, tag)) {
            return None;
        }
        elements.push(Parsed {
            kind: id,
            tag,
            ch,
            sbr: None,
        });
        Some(())
    }
    fn fill(&mut self, decoder: &mut Decoder, r: &mut Bits) -> Option<bool> {
        let count = r.get(4)?;
        let n = if count == 15 { 14 + r.get(8)? } else { count };
        let end = r.pos + n * 8;
        if end > r.end {
            return Some(false);
        }
        if n > 0
            && self.c.frame == 1024
            && !decoder.basic
            && let Some(e) = self.elements.last_mut().filter(|e| e.kind < 2)
        {
            let ty = r.get(4)?;
            if matches!(ty, 13 | 14) {
                if ty == 14 {
                    r.skip(10)?
                }
                let mut payload = r.clone();
                payload.end = end;
                decoder.enhanced |= !self.half;
                let track = decoder.track(e.kind, e.tag);
                e.sbr = track
                    .sbr
                    .parse(&mut payload, 2 * RATES[self.c.idx], e.kind + 1);
            }
        }
        r.pos = end;
        Some(true)
    }
    fn prepare_couplings(&mut self, decoder: &mut Decoder) {
        let c = self.c;
        let couplings = &mut self.couplings;
        for (tag, k) in couplings {
            let mut x = k.source.x;
            k.source.filter(&mut x, false);
            k.source.x = x;
            if k.point == 3 {
                k.signal = decoder.track(COUPLING, *tag).ch[0].render(&k.source, c)
            }
        }
    }
    fn render(mut self, decoder: &mut Decoder, out: &mut Pcm) -> Option<()> {
        let c = self.c;
        let half = self.half;

        let count = |e: &Parsed| 1 + (e.kind == PAIR) as usize;
        decoder.channels = self.elements.iter().map(count).sum();
        decoder.basic |= !decoder.enhanced && !half;
        self.prepare_couplings(decoder);
        let elements = &self.elements;
        let weights = arrange(&decoder.setup.as_ref()?.1.places, elements);
        let (enhanced, count) = (decoder.enhanced, elements.len());
        let mut all = vec![Mixed::default(); c.frame * if enhanced { 2 } else { 1 }];
        let wide = weights.iter().any(|w| mix::wide(w));

        for (e, gain) in self.elements.into_iter().zip(weights) {
            let track = decoder.track(e.kind, e.tag);
            let plan = Mix {
                c,
                half,
                enhanced,
                count,
                couplings: &self.couplings,
            };
            plan.add(track, e, gain, &mut all);
        }
        out.add(wide, all);
        Some(())
    }
}

struct Mix<'a> {
    c: Context,
    half: bool,
    enhanced: bool,
    count: usize,
    couplings: &'a [(usize, Coupling)],
}
impl Mix<'_> {
    fn add(&self, track: &mut Track, mut e: Parsed, mut gain: [Gains; 2], all: &mut [Mixed]) {
        let (c, enhanced, half, count) = (self.c, self.enhanced, self.half, self.count);
        let mut pcm = vec![[0.; 2]; c.frame];
        for (i, ch) in e.ch.iter_mut().enumerate() {
            let state = &mut track.ch[i];

            let target = (e.kind, e.tag, i);
            let y = self.channel(ch, state, target);
            for (p, v) in pcm.iter_mut().zip(y) {
                p[i] = v
            }
        }
        if enhanced || half {
            let stereo;
            let output = sbr::Output {
                pair: e.kind == PAIR,
                spread: e.kind == SINGLE && count == 1,
                half,
            };
            (pcm, stereo) = track.sbr.apply(e.sbr, &pcm, output);
            if stereo {
                gain = [mix::LEFT, mix::RIGHT]
            }
        }
        for (o, p) in all.iter_mut().zip(&pcm) {
            for (i, o) in o.iter_mut().enumerate() {
                *o += p[0] * gain[0][i] + p[1] * gain[1][i]
            }
        }
    }
    fn channel(
        &self,
        ch: &mut Channel,
        state: &mut State,
        target: (usize, usize, usize),
    ) -> Vec<f32> {
        let (kind, tag, i) = target;
        let couplings = self.couplings;
        let couple = |x: &mut [f64; 1024], point| {
            for (_, k) in couplings.iter().filter(|k| k.1.point == point) {
                k.spectrum(&k.lists(kind, tag, i), x)
            }
        };
        couple(&mut ch.x, 0);
        state.long_term(ch, self.c.frame);
        let mut x = ch.x;
        ch.filter(&mut x, false);
        couple(&mut x, 1);
        ch.x = x;
        let mut y = state.render(ch, self.c);
        for (_, k) in couplings.iter().filter(|k| k.1.point == 3) {
            for g in k.lists(kind, tag, i) {
                for (y, v) in y.iter_mut().zip(&k.signal) {
                    *y += v * g[0] as f32
                }
            }
        }

        y
    }
}
type SharedWindows = (Option<Windows>, Option<Ltp>, Vec<bool>);
impl Decoder {
    fn shared_windows(r: &mut Bits, c: Context, id: usize) -> Option<SharedWindows> {
        let mut mask = vec![];
        let mut common = None;
        let mut second = None;
        if id == PAIR && r.flag()? {
            let w = Windows::parse(r, c)?;
            // The second channel has prediction parameters of its own.
            if w.predicted && r.flag()? {
                second = Some(Ltp::parse(r, w.max)?)
            }
            let mode = r.get(2)?;
            if mode == 3 {
                return None;
            }
            for _ in 0..w.max * w.groups.len() {
                mask.push(mode == 2 || mode == 1 && r.flag()?)
            }
            common = Some(w)
        }
        Some((common, second, mask))
    }
    fn mid_side(w: &Windows, mask: &[bool], a: &mut Channel, b: &mut Channel) {
        for (i, start, end) in w.bands() {
            if mask[i] && a.books[i] < 13 && b.books[i] < 13 {
                for j in start..end {
                    let (x, y) = (a.x[j], b.x[j]);
                    a.x[j] = x + y;
                    b.x[j] = x - y
                }
            }
        }
    }
    /// Spectra of a single channel or a channel pair element.
    fn element(&mut self, r: &mut Bits, c: Context, id: usize, tag: usize) -> Option<Vec<Channel>> {
        let (mut common, second, mask) = Self::shared_windows(r, c, id)?;
        let mut a = Channel::parse(r, c, common.as_ref(), &mut self.rng)?;
        if id != PAIR {
            self.track(id, tag).ch[0].predict(&mut a, c);
            return Some(vec![a]);
        }
        if let Some(w) = &mut common {
            w.ltp = second
        }
        let mut b = Channel::parse(r, c, common.as_ref(), &mut self.rng)?;
        if let Some(w) = &common {
            Self::mid_side(w, &mask, &mut a, &mut b);
        }
        let [p, q] = &mut self.track(id, tag).ch;
        p.predict(&mut a, c);
        q.predict(&mut b, c);
        for (i, start, end) in b.w.bands() {
            if b.books[i] >= 14 {
                let flip = common.is_some() && mask[i];
                let gain = b.gain[i] * if (b.books[i] == 14) ^ flip { -1. } else { 1. };
                for j in start..end {
                    b.x[j] = a.x[j] * gain
                }
            }
        }
        Some(vec![a, b])
    }
}

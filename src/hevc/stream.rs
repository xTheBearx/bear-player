//! Manage HEVC decoder state, access units and picture output.

use super::*;

impl Decoder {
    /// The state between two packets, to go back to.
    pub fn save(&self) -> Self {
        Self {
            sequences: self.sequences.clone(),
            parameters: self.parameters.clone(),
            refs: self.refs.clone(),
            shop: self.shop.clone(),
            unescaped: vec![],
            current: None,
            mode: Mode::Direct,
            card: self.card.clone(),
            raw: vec![],
            ..*self
        }
    }
    /// Start a job that decodes an access unit. None if the unit needs
    /// `packet`, which the caller must then apply to the state before.
    pub fn start(
        &mut self,
        m: &mut Media,
        (b, size): (&[u8], usize),
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        self.mode = Mode::Collect(None);
        let done = self.packet(m, b, size);
        let mode = std::mem::take(&mut self.mode);
        done?;
        let Mode::Collect(work) = mode else {
            return None;
        };
        let Some(work) = work else {
            return self.hidden.then(|| Ticket::known(Shot::default()));
        };
        let (shop, m) = (self.shop.clone(), m.apart());
        if let Some(card) = &self.card {
            return work.send(card, m, crew, wanted);
        }
        Some(crew.run(move |stop| work.run(m, &shop, stop, wanted)))
    }
    /// Note something that a job cannot deal with.
    pub(super) fn refuse(&mut self) {
        if !matches!(self.mode, Mode::Direct) {
            self.mode = Mode::Refuse
        }
    }
    /// Forget pictures but keep parameter sets, before a jump.
    pub fn reset(&mut self) {
        self.current = None;
        self.refs.clear();
        self.fresh = true;
        self.skip = false;
        self.prev = 0
    }
    /// Picture size and rate, once a sequence is known.
    pub fn shape(&self) -> Option<([usize; 2], Option<f64>)> {
        let s = &self.sequences.iter().flatten().next()?.1;
        Some(([s.window[2], s.window[3]], s.fps))
    }
    pub(super) fn sequence(&mut self, body: &[u8]) -> Option<()> {
        let (id, s) = Sequence::parse(&mut Bits::new(body))?;
        if !matches!(&self.sequences[id], Some((old, _)) if old == body) {
            self.sequences[id] = Some((body.to_vec(), Arc::new(s)));
            // Picture parameters are read in the light of their sequence.
            for i in 0..64 {
                if matches!(&self.parameters[i], Some((_, p)) if p.sequence == id)
                    && let Some((old, _)) = self.parameters[i].take()
                {
                    self.parameter(&old);
                }
            }
        }
        Some(())
    }
    pub(super) fn parameter(&mut self, body: &[u8]) -> Option<()> {
        let (id, p) = Parameters::parse(&mut Bits::new(body), |id| {
            self.sequences[id]
                .as_ref()
                .map_or((1, true), |(_, s)| (s.format, s.extends()))
        })?;
        if !matches!(&self.parameters[id], Some((old, _)) if old == body) {
            self.parameters[id] = Some((body.to_vec(), Arc::new(p)))
        }
        Some(())
    }
    pub(super) fn active(&self, id: usize) -> Option<(&Sequence, &Parameters)> {
        let p = &self.parameters.get(id)?.as_ref()?.1;
        Some((&self.sequences[p.sequence].as_ref()?.1, p))
    }
    /// Follow parameter sets and picture counts without decoding samples.
    pub fn scan(&mut self, b: &[u8]) -> Option<Position> {
        let ty = base_type(b)?;
        let mut body = vec![];
        match ty {
            33 => {
                unescape(&b[2..], &mut body);
                self.sequence(&body);
            }
            34 => {
                unescape(&b[2..], &mut body);
                self.parameter(&body);
            }
            36 | 37 => self.fresh = true,
            0..=9 | 16..=21 => {
                return self.scan_picture(ty, b);
            }
            _ => (),
        }
        None
    }
    fn scan_picture(&mut self, ty: usize, b: &[u8]) -> Option<Position> {
        if b.get(2)? & 128 == 0 {
            return Some(Position {
                start: false,
                key: false,
                fresh: false,
                poc: self.poc,
                hidden: false,
            });
        }
        let mut body = vec![];
        unescape(&b[2..b.len().min(64)], &mut body);
        let key = ty >= 16;
        let fresh = key && (self.fresh || ty < 21);
        let prev = if fresh { 0 } else { self.prev };
        let h = Slice::parse(
            &mut Bits::new(&body),
            (ty, prev, true),
            |id| self.active(id),
            None,
        )?;
        Some(self.note_position(ty, b[1], key, (fresh, h)))
    }
    fn note_position(
        &mut self,
        ty: usize,
        layer: u8,
        key: bool,
        (fresh, h): (bool, Slice),
    ) -> Position {
        if key {
            self.skip = fresh && ty >= 16 && !matches!(ty, 19 | 20)
        }
        self.fresh = false;
        self.poc = h.poc;
        if layer & 7 == 1 && (ty > 9 || ty % 2 == 1) && !(6..=9).contains(&ty) {
            self.prev = h.poc
        }
        Position {
            start: true,
            key,
            fresh,
            poc: h.poc,
            hidden: !h.shown || self.skip && matches!(ty, 8 | 9),
        }
    }
    /// Take one NAL unit without its start code. Pictures end with `finish`.
    pub fn nal(&mut self, m: &mut Media, b: &[u8]) -> Option<()> {
        // Tolerate empty units and skip layers above the base layer.
        if b.len() < 2 || b[0] & 1 != 0 || b[1] & 248 != 0 {
            return Some(());
        }
        if b[0] & 128 != 0 {
            return None;
        }
        let ty = (b[0] >> 1) as usize & 63;
        let mut body = std::mem::take(&mut self.unescaped);
        let result = self.read_nal(m, b, ty, &mut body);
        self.unescaped = body;
        result
    }
    fn read_nal(&mut self, m: &mut Media, b: &[u8], ty: usize, body: &mut Vec<u8>) -> Option<()> {
        let mut result = Some(());
        match ty {
            33 | 34 => {
                unescape(&b[2..], body);
                if self.current.is_some() {
                    result = self.finish(m)
                }
                // Unused sets of enhancement layers may be unreadable.
                if ty == 33 {
                    self.sequence(body);
                } else {
                    self.parameter(body);
                }
            }
            36 | 37 => {
                result = self.finish(m);
                self.fresh = true
            }
            0..=9 | 16..=21 => {
                unescape(&b[2..], body);
                if self.card.is_some() {
                    self.raw = crate::hardware::trimmed(b)
                }
                result = self.slice(m, ty, b[1] & 7, body)
            }
            _ => (),
        }
        result
    }
    /// Filter, show and store the picture being decoded, if any. In strict
    /// mode a picture with missing blocks is an error.
    pub fn finish(&mut self, m: &mut Media) -> Option<()> {
        let Some(c) = self.current.take() else {
            return Some(());
        };
        if c.tasks.is_empty() && !matches!(self.mode, Mode::Direct) {
            self.mode = Mode::Refuse
        }
        match &mut self.mode {
            Mode::Direct => (),
            // One packet has one picture.
            Mode::Collect(work @ None) if !c.broken => {
                let _ = c.pic.image.slices.set(c.pic.slices.clone());
                self.hidden |= !c.shown;
                self.refs.push(Reference {
                    pic: c.pic.image.clone(),
                    long: false,
                });
                *work = Some(Box::new(c));
                return Some(());
            }
            mode => {
                *mode = Mode::Refuse;
                return None;
            }
        }
        self.finish_direct(m, c)
    }
    fn finish_direct(&mut self, m: &mut Media, mut c: Current) -> Option<()> {
        let missing = c.pic.slice.all().contains(&Canvas::NONE);
        let broken = c.broken || missing;
        self.damaged |= broken;
        if missing {
            c.conceal(&self.refs)
        }
        let mut buffers = self.shop.tools.take::<Buffers>();
        filter::apply(&c.s, &c.p, &mut c.pic, &mut buffers.copies);
        self.shop.tools.give(buffers);
        let mut result = Some(());
        if broken && !m.recovery {
            result = None
        } else if c.shown {
            if m.capture_info {
                m.info = Some(c.info())
            }
            result = output(&c.s, &c.pic.planes, |p| p.data.all(), m)
        } else {
            self.hidden = true
        }
        self.refs.push(Reference {
            pic: c.pic.image.clone(),
            long: false,
        });
        self.shop.tools.give(Box::new(c.pic.close()));
        result
    }
}
/// Queue the visible part of a picture for display.
pub(super) fn output<D>(
    s: &Sequence,
    planes: &[Plane<D>],
    samples: impl Fn(&Plane<D>) -> &[u16],
    m: &mut Media,
) -> Option<()> {
    use crate::color::Chroma;
    let depth = s.depth[0].max(s.depth[1]);
    let depth = if s.format == 0 { s.depth[0] } else { depth };
    let [_, _, w, h] = s.window;
    let mut signal = s.signal.unwrap_or(m.signal);
    let chroma = match s.format {
        0 => Chroma::Mono,
        1 => Chroma::C420,
        2 => Chroma::C422,
        _ if signal.matrix == usize::MAX => Chroma::Rgb,
        _ => Chroma::C444,
    };
    if signal.matrix == usize::MAX {
        signal.matrix = 0
    }
    let bytes = output_bytes(s, planes, samples, (depth, chroma));
    m.picture_sized(bytes.into(), (depth, chroma), signal, (w, h))
}

fn output_bytes<D>(
    s: &Sequence,
    planes: &[Plane<D>],
    samples: impl Fn(&Plane<D>) -> &[u16],
    (depth, chroma): (usize, crate::color::Chroma),
) -> Vec<u8> {
    let [x, y, w, h] = s.window;
    let (dx, dy) = s.sub();

    let mut bytes = crate::planar::packed(chroma, depth, (w, h));
    let mut tail = bytes.as_mut_slice();
    for (c, plane) in planes.iter().enumerate() {
        let (dx, dy) = if c == 0 { (1, 1) } else { (dx, dy) };
        // Planes of unequal depth are shown at the greater one.
        let shift = depth - s.depth[c.min(1)];
        let start = y / dy * plane.stride + x / dx;
        let src = &samples(plane)[start..];
        let pitch = w / dx * if depth == 8 { 1 } else { 2 };
        let (dest, next) = tail.split_at_mut(pitch * (h / dy));
        pack_rows(dest, pitch, src, plane.stride, depth, shift);
        tail = next;
    }
    bytes
}

wide! {
    fn pack_rows(
        dest: &mut [u8], pitch: usize, src: &[u16], stride: usize, depth: usize, shift: usize,
    ) {
        for (out, row) in dest.chunks_exact_mut(pitch).zip(src.chunks(stride)) {
            if depth == 8 {
                for (o, &v) in out.iter_mut().zip(row) {
                    *o = v as u8;
                }
            } else {
                for (o, &v) in out.as_chunks_mut::<2>().0.iter_mut().zip(row) {
                    *o = (v << shift).to_le_bytes();
                }
            }
        }
    }
}

#[test]
fn cropped_planes_share_the_higher_bit_depth() {
    let s = Sequence {
        format: 1,
        window: [2, 0, 2, 2],
        depth: [8, 10],
        ..Default::default()
    };
    let planes = [
        Plane {
            data: vec![1, 2, 3, 255, 4, 5, 6, 128],
            stride: 4,
            w: 4,
            h: 2,
        },
        Plane {
            data: vec![0, 768],
            stride: 2,
            w: 2,
            h: 1,
        },
        Plane {
            data: vec![1, 1023],
            stride: 2,
            w: 2,
            h: 1,
        },
    ];
    let bytes = output_bytes(&s, &planes, |p| &p.data, (10, crate::color::Chroma::C420));
    assert_eq!(bytes, [12, 0, 252, 3, 24, 0, 0, 2, 0, 3, 255, 3]);
}

#[test]
fn packing_matches_visible_bytes_across_vector_boundaries() {
    for w in [1, 7, 8, 15, 16, 17, 31, 32, 33, 67] {
        let stride = w + 6;
        let samples: Vec<u16> = (0..2 * stride + w).map(|i| (i * 131) as u16).collect();
        for (depth, shift) in [(8, 0), (10, 0), (12, 4), (16, 0)] {
            let pitch = w * if depth == 8 { 1 } else { 2 };
            let mut bytes = vec![0; pitch * 3];
            pack_rows(&mut bytes, pitch, &samples, stride, depth, shift);
            let mut want = Vec::new();
            for &v in samples.chunks(stride).flat_map(|line| &line[..w]) {
                let word = (v << shift).to_le_bytes();
                want.extend_from_slice(&word[..pitch / w]);
            }
            assert_eq!(bytes, want, "w={w} depth={depth} shift={shift}");
        }
    }
}

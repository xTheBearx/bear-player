//! Assemble packets and fields in coding order and retain their references.
use super::*;

type Unit = (u8, Vec<u8>);
type Slices<'a> = Vec<(usize, Bits<'a>)>;
/// Units of a packet with their type. A packet may lack the start code
/// of the frame in front.
pub(super) fn units(data: &[u8]) -> Vec<Unit> {
    let end = data.len().saturating_sub(3);
    let next = |from: usize| (from..end).find(|&i| data[i..i + 3] == [0, 0, 1]);
    let mut out = vec![];
    let mut add = |kind, data: &[u8]| {
        let unit = unescape(data);
        out.push((kind, unit))
    };
    let mut at = next(0);
    let lead = &data[..at.unwrap_or(data.len())];
    if lead.iter().any(|&v| v != 0) {
        add(13, lead)
    }
    while let Some(p) = at {
        at = next(p + 3);
        add(
            data[p + 3],
            &data[p + 4..at.unwrap_or(data.len()).max(p + 4)],
        )
    }
    out
}

impl Decoder {
    /// Decode one picture without showing it.
    pub(super) fn decode(&mut self, data: &[u8]) -> Option<()> {
        if !self.s.advanced {
            return self.simple(data);
        }
        let mut units = units(data).into_iter().peekable();
        while let Some((kind, unit)) = units.next_if(|u| u.0 != 13) {
            self.header(kind, &unit)?
        }
        if !self.usable() {
            return None;
        }
        let unit = units.next()?.1;
        let mut b = Bits::new(&unit);
        let mut p = self.advanced_header(&mut b)?;
        if p.skipped {
            return self.repeat_reference();
        }
        let light = self.common(&mut p, &mut b)?;
        let rest: Vec<_> = units.collect();
        self.fields(p, b, light, &rest)
    }

    fn simple(&mut self, data: &[u8]) -> Option<()> {
        if data.is_empty() {
            return self.last.as_ref().map(|_| ());
        }
        let mut b = Bits::new(data);
        let (p, light) = self.simple_header(&mut b)?;
        if self.small != p.small && p.kind == P {
            return None;
        }
        self.small = p.small;
        let w = self.s.w.div_ceil(1 + usize::from(p.small[0]));
        let h = self.s.h.div_ceil(1 + usize::from(p.small[1]));
        let mut frame = Frame::new(w, h, false);
        frame.reduced = p.reduced;
        self.picture((&p, light), &mut frame, None, vec![(0, b)])?;
        self.store(p.kind, frame);
        Some(())
    }
    fn repeat_reference(&mut self) -> Option<()> {
        let last = self.refs[1].clone()?;
        let mut copy = Frame::clone(&last);
        copy.planes = last.shown.clone().unwrap_or_else(|| last.planes.clone());
        copy.shown = None;
        copy.motion.fill(Default::default());
        copy.fields = Default::default();
        self.store(P, copy);
        Some(())
    }
    fn fields<'a>(&mut self, p: Params, b: Bits<'a>, light: Light, rest: &'a [Unit]) -> Option<()> {
        let mut frame = Frame::new(self.s.w, self.s.h, self.s.interlace);
        frame.interlaced = p.interlaced || p.field();
        let split = rest.iter().position(|u| u.0 == 12).unwrap_or(rest.len());
        let reference = p.kind;
        let mh = self.blocks(&p).1;

        let slices = self.slice_rows(&p, b, &rest[..split], mh)?;
        self.picture((&p, light), &mut frame, None, slices)?;
        if let Some(pair) = p.pair {
            let next = other_field(&p, pair[1]);
            self.second_field(next, &mut frame, &rest[split..], mh)?;
        }
        self.store(reference, frame);
        Some(())
    }

    fn second_field(
        &mut self,
        mut p: Params,
        frame: &mut Frame,
        part: &[Unit],
        mh: usize,
    ) -> Option<()> {
        let Some((_, unit)) = part.first() else {
            repeat_field(frame, p.bottom);
            self.concealed += 1;
            return Some(());
        };
        let mut b = Bits::new(unit);
        let light = self.common(&mut p, &mut b)?;
        let mut first = frame.clone();
        let slices = self.slice_rows(&p, b, part, mh)?;
        self.picture((&p, light), frame, Some(&mut first), slices)?;
        if first.shown.is_some() {
            retain_light(frame, &first, p.bottom);
        }
        Some(())
    }

    fn slice_rows<'a>(
        &self,
        p: &Params,
        b: Bits<'a>,
        part: &'a [Unit],
        mh: usize,
    ) -> Option<Slices<'a>> {
        let mut slices = vec![(0, b)];
        for (_, unit) in part.iter().filter(|u| u.0 == 11) {
            let mut b = Bits::new(unit);
            let row = b.get(9)? % mh;
            if b.flag()? {
                self.slice_header(p, &mut b)?;
            }
            if row > slices.last()?.0 {
                slices.push((row, b))
            }
        }
        Some(slices)
    }
    fn slice_header(&self, p: &Params, b: &mut Bits) -> Option<()> {
        // The headers of slices repeat that of the picture.
        let mut copy = self.clone();
        if !p.second {
            copy.advanced_header(b)?;
        }
        let mut q = Params {
            kind: p.kind,
            interlaced: p.interlaced,
            pair: p.pair,
            ..Default::default()
        };
        self.common(&mut q, b)?;
        Some(())
    }
    fn store(&mut self, kind: usize, frame: Frame) {
        let frame = Arc::new(frame);
        if matches!(kind, I | P) {
            self.refs.swap(0, 1);
            self.refs[1] = Some(frame.clone())
        }
        self.last = Some(frame)
    }

    fn prepare_refs(&mut self, p: &Params, frame: &Frame) -> Option<()> {
        if !matches!(p.kind, P | B) {
            return Some(());
        }
        for (i, old) in self.refs.iter_mut().enumerate() {
            if p.kind == P && (i == 0 || old.is_none() && p.second) {
                continue;
            }
            let old = old.as_mut()?;
            if (old.w, old.h) != (frame.w, frame.h) {
                return None;
            }
            if old.reduced != p.reduced {
                Arc::make_mut(old).rescale(p.reduced)
            }
        }
        Some(())
    }
    fn light(&mut self, p: &Params, light: Light, first: Option<&mut Frame>) {
        let mut first = first;
        for (parity, change) in light.into_iter().enumerate() {
            let Some(change) = change else { continue };
            if p.second
                && parity != usize::from(p.bottom)
                && let Some(first) = first.as_deref_mut()
            {
                first.relight(Some(parity), change)
            } else if let Some(old) = &mut self.refs[1] {
                Arc::make_mut(old).relight(p.field().then_some(parity), change)
            }
        }
    }
    // Decode a frame or one field. `first` is the field decoded before.
    fn picture(
        &mut self,
        (p, light): (&Params, Light),
        frame: &mut Frame,
        mut first: Option<&mut Frame>,
        slices: Slices,
    ) -> Option<()> {
        self.prepare_refs(p, frame)?;
        self.light(p, light, first.as_deref_mut());
        let mut w = self.start_picture(p, frame, first.as_deref());
        if p.overlap {
            w.wide = w.frame.planes.each_ref().map(|v| vec![i16::MIN; v.len()]);
        }
        let lost = w.decode_slices(slices);
        let own = usize::from(p.bottom);
        let (mw, mh) = (w.mw, w.mh);
        let motion = std::mem::take(&mut w.motion);
        if p.field() {
            frame.fields[own] = (0..mw * mh)
                .map(|k| (motion[k][0], motion[k][1] == [0; 2]))
                .collect();
        } else {
            for (a, b) in frame.motion.iter_mut().zip(motion) {
                *a = b
            }
        }
        self.concealed += lost;
        Some(())
    }

    fn start_picture<'a>(
        &'a self,
        p: &'a Params,
        frame: &'a mut Frame,
        first: Option<&'a Frame>,
    ) -> Work<'a> {
        let refs = if p.kind == B {
            [self.refs[0].as_deref(), self.refs[1].as_deref()]
        } else {
            [self.refs[1].as_deref(), None]
        };

        Work::new(Picture {
            s: &self.s,
            p,
            frame,
            refs,
            first,
            size: self.blocks(p),
        })
    }
}

/// All borrowed inputs of a single frame or field. Work owns its
/// scratch arrays and borrows just this set of references.
struct Picture<'a> {
    s: &'a Sequence,
    p: &'a Params,
    frame: &'a mut Frame,
    refs: [Option<&'a Frame>; 2],
    first: Option<&'a Frame>,
    size: (usize, usize),
}

impl<'a> Work<'a> {
    fn new(input: Picture<'a>) -> Self {
        let ((mw, mh), p) = (input.size, input.p);
        Self {
            s: input.s,
            p,
            quant: p.quant.unwrap_or(QuantMap::Fixed),
            mw,
            mh,
            top: 0,
            refs: input.refs,
            pair: input.first,
            wide: Default::default(),
            cells: [4, 1, 1].map(|n| vec![Cell::default(); n * mw * mh]),
            coded: vec![false; 4 * mw * mh],
            mv: std::array::from_fn(|_| vec![[0; 2]; 4 * mw * mh]),
            same: std::array::from_fn(|_| vec![None; 4 * mw * mh]),
            intra: vec![0; mw * mh],
            paired: vec![false; mw * mh],
            fields: vec![false; mw * mh],
            splits: vec![[0; 6]; if p.interlaced { mw * mh } else { 0 }],
            edges: [4, 1, 1].map(|n| vec![Edge::default(); n * mw * mh]),
            motion: vec![Default::default(); mw * mh],
            escape: [0; 2],
            shape: None,
            whole: None,
            offset: if p.field() { usize::from(p.bottom) } else { 0 },
            step: if p.field() { 2 } else { 1 },
            frame: input.frame,
        }
    }
}

fn other_field(p: &Params, kind: usize) -> Params {
    Params {
        kind,
        pair: p.pair,
        second: true,
        bottom: !p.bottom,
        top_first: p.top_first,
        rounding: p.rounding,
        fraction: p.fraction,
        distances: p.distances,
        ..Default::default()
    }
}

fn repeat_field(frame: &mut Frame, bottom: bool) {
    // Show the other field twice.
    let own = usize::from(bottom);
    for (plane, &n) in frame.planes.iter_mut().zip(&frame.strides) {
        for pair in plane.chunks_exact_mut(2 * n) {
            let (a, b) = pair.split_at_mut(n);
            if own == 0 {
                a.copy_from_slice(b)
            } else {
                b.copy_from_slice(a)
            }
        }
    }
}

fn retain_light(frame: &mut Frame, first: &Frame, bottom: bool) {
    // The changed light of the first field stays for prediction.
    let own = usize::from(!bottom);
    frame.shown = Some(frame.planes.clone());
    for (i, plane) in frame.planes.iter_mut().enumerate() {
        let n = frame.strides[i];
        for (a, b) in plane
            .chunks_exact_mut(n)
            .zip(first.planes[i].chunks_exact(n))
            .skip(own)
            .step_by(2)
        {
            a.copy_from_slice(b)
        }
    }
}

impl Work<'_> {
    fn decode_run(&mut self, b: &mut Bits, start: usize, end: usize) -> usize {
        for k in start..end {
            if self.macroblock(b, k).is_none() {
                for lost in k..end {
                    self.conceal(lost);
                }
                return end - k;
            }
        }
        0
    }

    fn decode_slices(&mut self, slices: Slices) -> usize {
        let (mw, mh) = (self.mw, self.mh);
        let starts: Vec<_> = slices.iter().map(|s| s.0).collect();
        let ends = starts.iter().skip(1).copied().chain([mh]);
        let mut lost = 0;
        for ((start, mut b), end) in slices.into_iter().zip(ends) {
            self.top = start;
            self.escape = [0; 2];
            lost += self.decode_run(&mut b, start * mw, end * mw);
        }
        self.smooth(&starts);
        if self.s.filter {
            self.deblock(&starts)
        }

        lost
    }
}

fn unescape(data: &[u8]) -> Vec<u8> {
    let mut unit = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for (i, &v) in data.iter().enumerate() {
        if zeros >= 2 && v == 3 && data.get(i + 1).is_none_or(|&n| n <= 3) {
            zeros = 0;
            continue;
        }
        zeros = if v == 0 { zeros + 1 } else { 0 };
        unit.push(v)
    }
    unit
}

#[test]
fn field_neighbours_stop_at_slice_boundaries_and_scale_by_distance() {
    let d = Decoder::new(&[0x46, 0xa1, 0x80, 0x0d], 48, 64).unwrap();
    let mut frame = Frame::new(48, 64, true);
    let p = Params {
        kind: P,
        pair: Some([P, P]),
        fraction: 128,
        ..Default::default()
    };
    let mut w = d.start_picture(&p, &mut frame, None);
    assert_eq!(w.neighbours(5, 0, false), [Some(10), Some(17), Some(6)]);
    assert_eq!(w.neighbours(5, 0, true), [Some(10), Some(17), Some(7)]);
    w.top = 1;
    assert_eq!(w.neighbours(5, 0, true), [None, Some(17), None]);
    assert_eq!(w.scale(31, 0, true, 0), 62);
    assert_eq!(w.scale(32, 0, true, 0), 64);
    assert_eq!(w.scale(300, 0, true, 0), 255);
    assert_eq!(w.scale(-31, 0, false, 0), -16);
    assert_eq!([w.direct(3, 0), w.direct(3, 1)], [2, -1]);
}

#[test]
fn smoothing_never_crosses_a_slice_or_separate_field() {
    let d = Decoder::new(&[0x46, 0xa1, 0x80, 0x0d], 16, 32).unwrap();
    let boundary = |interlaced, starts: &[usize]| {
        let p = Params {
            overlap: true,
            interlaced,
            ..Default::default()
        };
        let mut frame = Frame::new(16, 32, true);
        let mut w = d.start_picture(&p, &mut frame, None);
        w.intra.fill(63);
        w.wide = w.frame.planes.each_ref().map(|v| vec![0; v.len()]);
        w.wide[0][256..].fill(8);
        w.smooth(starts);
        [frame.planes[0][240], frame.planes[0][256]]
    };
    assert_eq!(boundary(false, &[0]), [130, 134]);
    assert_eq!(boundary(false, &[0, 1]), [128, 136]);
    assert_eq!(boundary(true, &[0]), [128, 136]);
}

//! Collect AV1 frame units and publish references only after successful submission.
use super::*;
type Run<'a> = dyn FnMut(Task) -> Option<()> + 'a;

impl Decoder {
    fn accepts(&self, obu: &Obu) -> bool {
        let layers = self.sequence.as_ref().map_or(0, |s| s.points[0].0);
        let extended = obu.temporal_id != 0 || obu.spatial_id != 0;
        let inside = layers >> obu.temporal_id & 1 != 0 && layers >> (obu.spatial_id + 8) & 1 != 0;
        obu.kind == 1 || layers == 0 || !extended || inside
    }
    /// Give the tasks of a temporal unit to `run`, and find the last picture
    /// it shows.
    pub(super) fn frames(&mut self, data: &[u8], run: &mut Run<'_>) -> Option<Shown> {
        self.hidden = false;
        let mut pending: Option<Pending> = None;
        let mut shown: Shown = None;
        for obu in split(data)? {
            if !self.accepts(&obu) {
                continue;
            }
            match obu.kind {
                1 => {
                    let s = Sequence::parse(obu.payload)?;
                    if self.sequence.as_deref() != Some(&s) {
                        self.sequence = Some(Arc::new(s));
                    }
                }
                3 | 6 if pending.is_none() => self.begin(obu, &mut pending, &mut shown, run)?,
                4 => self.submit_group(obu.payload, &mut pending, &mut shown, run)?,
                _ => {}
            }
        }
        if pending.is_some() {
            return None;
        }
        Some(shown)
    }

    fn existing(&mut self, i: usize) -> Shown {
        let f = self.refs[i].clone().filter(|f| f.header.showable)?;
        if f.header.kind == KEY {
            self.refs.fill(Some(f.clone()));
        }
        let grain = f.header.grain.clone();
        Some((f, grain))
    }
    fn begin<'a>(
        &mut self,
        obu: Obu<'a>,
        pending: &mut Option<Pending<'a>>,
        shown: &mut Shown,
        run: &mut Run<'_>,
    ) -> Option<()> {
        let s = self.sequence.clone()?;
        let mut b = Bits::new(obu.payload);
        let layer = [obu.temporal_id, obu.spatial_id];
        let h = Header::parse(&mut b, &s, &self.refs, layer)?;
        if let Some(i) = h.show_existing {
            *shown = Some(self.existing(i)?);
            return Some(());
        }
        self.replace_missing(&s, &h)?;

        *pending = Some(Pending {
            header: h,
            tiles: vec![],
        });
        if obu.kind == 6 {
            let rest = obu.payload.get(b.pos.div_ceil(8)..)?;
            self.submit_group(rest, pending, shown, run)?;
        }
        Some(())
    }

    fn submit_group<'a>(
        &mut self,
        data: &'a [u8],
        pending: &mut Option<Pending<'a>>,
        shown: &mut Shown,
        run: &mut Run<'_>,
    ) -> Option<()> {
        if pending.as_mut()?.group(data)? {
            let f = self.finish(pending.take()?, run)?;
            if f.header.show {
                let grain = f.header.grain.clone();
                *shown = Some((f, grain));
            }
        }

        Some(())
    }
    /// References announced with another order hint were lost.
    fn replace_missing(&mut self, s: &Arc<Sequence>, h: &Header) -> Option<()> {
        let Some(expected) = h.expected else {
            return Some(());
        };
        for (slot, order) in self.refs.iter_mut().zip(expected) {
            if slot.as_ref().is_none_or(|f| f.header.order != order) {
                if s.width.max(s.height) > header::MAX_SIZE {
                    return None;
                }
                *slot = Some(Arc::new(Frame::grey(s, order, &self.shop)));
            }
        }
        Some(())
    }

    fn references(&self, h: &Header) -> [Option<Arc<Frame>>; 7] {
        std::array::from_fn(|i| {
            if h.intra {
                None
            } else {
                self.refs[h.ref_idx[i]].clone()
            }
        })
    }
    fn prepare_task(&self, p: Pending) -> Option<(Task, Later<Box<Cdfs>>)> {
        let s = self.sequence.clone()?;
        let h = p.header;
        let refs = self.references(&h);
        let (scales, sources) = prediction(&s, &h, &refs)?;
        let primary = match h.primary {
            Some(i) => Some(self.refs[h.ref_idx[i]].clone()?),
            None => None,
        };
        let planes = std::array::from_fn(|i| self.shop.plane(&s, i, h.upscaled, h.height));
        let (after, cdf) = promise();
        let (previous, segments, motion) = self.shop.fields(&h, primary.as_deref());
        let task = Task {
            s,
            h,
            tiles: p.tiles.into_iter().map(<[u8]>::to_vec).collect(),
            refs,
            scales,
            sources,
            cdf: primary.map(|f| f.cdf.clone()),
            after,
            previous,
            segments,
            motion,
            planes,
            order: None,
            lines: Finish(Default::default()),
        };
        Some((task, cdf))
    }
    /// Let `run` decode a frame and update the references.
    fn finish(&mut self, p: Pending, run: &mut Run<'_>) -> Option<Arc<Frame>> {
        let (mut task, cdf) = self.prepare_task(p)?;
        let refresh = task.h.refresh;
        let f = task.frame(cdf);
        task.order = self.card.as_ref().map(|_| hardware::Order {
            frame: f.clone(),
            refs: self.refs.clone(),
        });
        run(task)?;
        for (i, slot) in self.refs.iter_mut().enumerate() {
            if refresh >> i & 1 == 1 {
                *slot = Some(f.clone())
            }
        }
        Some(f)
    }
}

fn prediction(
    s: &Sequence,
    h: &Header,
    refs: &[Option<Arc<Frame>>; 7],
) -> Option<([inter::Scale; 7], Vec<mvpred::Source>)> {
    let mut scales: [inter::Scale; 7] = Default::default();
    let mut sources = vec![];
    if !h.intra {
        for (scale, r) in scales.iter_mut().zip(refs) {
            *scale = inter::usable(s, h, r.as_ref()?)?;
        }
        if h.ref_mvs {
            sources = mvpred::sources(s, h, refs)?;
        }
    }
    Some((scales, sources))
}

type Fields = (
    Option<Field<u8>>,
    Option<FieldWriter<u8>>,
    Option<FieldWriter<Saved>>,
);
impl Shop {
    fn fields(&self, h: &Header, primary: Option<&Frame>) -> Fields {
        let previous = primary.filter(|f| {
            h.seg_enabled && (f.header.mi_cols, f.header.mi_rows) == (h.mi_cols, h.mi_rows)
        });
        let previous = previous.and_then(|f| f.segments.clone());
        let segments = (h.seg_enabled && h.seg_update_map)
            .then(|| FieldWriter::new(self.segments.writer(h.mi_rows * h.mi_cols, 0)));
        let motion = (!h.intra).then(|| {
            let cells = h.mi_rows * h.mi_cols / 4;
            FieldWriter::new(self.motion.writer(cells, Saved::default()))
        });

        (previous, segments, motion)
    }
}

impl Task {
    fn frame(&mut self, cdf: Later<Box<Cdfs>>) -> Arc<Frame> {
        let h = &mut self.h;
        let tile_cols = std::mem::take(&mut h.tile_cols);
        let tile_rows = std::mem::take(&mut h.tile_rows);
        let f = Arc::new(Frame {
            // Later frames do not need the geometry of the tiles.
            header: h.clone(),
            sequence: self.s.clone(),
            planes: self.planes.each_ref().map(Plane::share),
            lines: self.lines.0.clone(),
            motion: self.motion.as_ref().map(FieldWriter::field),
            segments: match &self.segments {
                Some(w) => Some(w.field()),
                None => self.previous.clone(),
            },
            cdf,
            surface: Default::default(),
        });
        (h.tile_cols, h.tile_rows) = (tile_cols, tile_rows);
        f
    }
}

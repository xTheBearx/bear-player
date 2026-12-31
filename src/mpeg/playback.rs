//! Submit MPEG access units and publish completed pictures in display order.

use super::*;

impl Decoder {
    /// Decode one access unit without showing it.
    pub(super) fn unit(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        let mut current = None;
        let mut shown = None;
        let mut pos = start_code(data, 0)?;
        loop {
            let end = start_code(data, pos + 3).unwrap_or(data.len());
            let id = *data.get(pos + 3)?;
            // The next start code can begin with this one's last byte.
            let mut b = Bits::new(data.get(pos + 4..end).unwrap_or_default());
            match id {
                1..=175 => {
                    if current.is_none() {
                        current = Some(self.begin(data.len())?)
                    }
                    let c = current.as_mut()?;
                    let coded = self.coded()?;
                    let row = coded.s.row(id, &mut b);
                    if row * coded.s.columns < c.filled.len() {
                        // The rest of a damaged slice is concealed.
                        let _ = coded.slice(c, &mut b, row);
                    }
                }
                _ => {
                    // Other headers may change the size or the structure of
                    // the picture, which its remaining slices would not fit.
                    if !matches!(id, 178 | 183)
                        && let Some(c) = current.take()
                    {
                        self.finish(c);
                        shown = Some(())
                    }
                    let known = self.header(m, id, &mut b);
                    if matches!(id, 0 | 179) {
                        known?
                    }
                }
            }
            pos = end;
            if pos >= data.len() {
                break;
            }
        }
        if let Some(c) = current {
            self.finish(c);
            shown = Some(())
        }
        shown
    }
    pub(super) fn present(&self, m: &mut Media, p: &Picture) -> Option<()> {
        let s = self.sequence.as_ref()?;
        if (m.w, m.h) != (s.w, s.h) {
            return None;
        }
        m.picture(&Self::visible(s, p), 8, s.layout(), m.signal)
    }
    pub(super) fn visible(s: &Sequence, p: &Picture) -> Vec<u8> {
        let mut data = Vec::with_capacity(s.w * s.h * 3);
        p.lines.wait(usize::MAX);
        for (i, plane) in p.planes().iter().enumerate() {
            let (sx, sy) = if i == 0 { (0, 0) } else { s.shifts() };
            let (w, h) = ((s.w + sx) >> sx, (s.h + sy) >> sy);
            for row in plane.chunks_exact(p.strides[i]).take(h) {
                data.extend_from_slice(&row[..w])
            }
        }
        data
    }
    /// Decode one frame or both of its fields, with any headers in front,
    /// and queue exactly this picture. Units arrive in decoding order. A
    /// single first field is shown line doubled until the second completes
    /// it. Pictures without their references give None and are skipped.
    #[allow(dead_code)]
    pub(crate) fn picture(&mut self, m: &mut Media, unit: &[u8]) -> Option<()> {
        let before = self.concealed;
        self.unit(m, unit)?;
        m.recovered += u64::from(self.concealed > before);
        let last = self.last.clone()?;
        self.present(m, &last)
    }
    /// The state between two packets, to go back to. None between two fields.
    pub(crate) fn save(&self) -> Option<Self> {
        self.current.is_none().then(|| Self {
            sequence: self.sequence.clone(),
            p: self.p.clone(),
            matrix: self.matrix.clone(),
            refs: self.refs.clone(),
            current: None,
            last: self.last.clone(),
            shelves: self.shelves.clone(),
            closed: self.closed,
            sized: self.sized,
            concealed: self.concealed,
        })
    }
    /// Start a job that decodes one frame or both of its fields. None if the
    /// unit needs `picture`, which the caller must then apply to the state
    /// before.
    pub(crate) fn start(
        &mut self,
        m: &mut Media,
        data: &[u8],
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        let mut refs = Default::default();
        let mut parts: Vec<Part> = vec![];
        let mut frame: Option<Current> = None;
        // Whether slices may follow.
        let mut open = false;
        let mut pos = start_code(data, 0)?;
        while pos < data.len() {
            let end = start_code(data, pos + 3).unwrap_or(data.len());
            let id = *data.get(pos + 3)?;
            let mut b = Bits::new(data.get(pos + 4..end).unwrap_or_default());
            if let 1..=175 = id {
                if !open {
                    // The second field continues the frame of the first one.
                    self.current = frame.take();
                    let more = self.current.is_some();
                    let c = self.begin(data.len())?;
                    refs = self.refs.clone();
                    if more != (c.fields != 0) {
                        return None;
                    }
                    frame = Some(c);
                    parts.push(Part {
                        p: self.p.clone(),
                        s: self.sequence.clone()?,
                        matrix: self.matrix.clone()?,
                        slices: vec![],
                    });
                    open = true
                }
                let row = self.sequence.as_ref()?.row(id, &mut b);
                parts.last_mut()?.slices.push((row, pos + 4..end))
            } else {
                if open && !matches!(id, 0 | 178 | 183) {
                    return None;
                }
                if id == 0
                    && let Some(c) = &mut frame
                {
                    c.fields |= parts.last()?.p.structure;
                    if c.fields == FRAME {
                        return None;
                    }
                    self.sized = true;
                    open = false
                }
                self.header(m, id, &mut b)?
            }
            pos = end
        }
        let c = frame?;
        let s = self.sequence.clone()?;
        if c.fields | parts.last()?.p.structure != FRAME || (m.w, m.h) != (s.w, s.h) {
            return None;
        }
        self.sized = true;
        self.complete(&c);
        let picture = self.last.clone()?;
        let (data, mut m) = (data.to_vec(), m.apart());
        Some(crew.run(move |stop| {
            Part::run(&parts, &data, c, &refs, stop)?;
            let mut shot = Shot::default();
            shot.show(wanted, move || {
                m.picture(&Self::visible(&s, &picture), 8, s.layout(), m.signal)?;
                Some(m)
            })?;
            Some(shot)
        }))
    }
    /// Forget all pictures but not the sequence parameters.
    pub(crate) fn reset(&mut self) {
        self.refs = Default::default();
        self.current = None;
        self.last = None;
        self.closed = false;
    }
}

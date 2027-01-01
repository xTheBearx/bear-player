// Description of frames for decoding by a graphics card. Film grain is added
// afterwards by the program.
use super::*;
use crate::hardware::{Api, Buffer, Bytes, Format, Session, Shape, Surface, deliver, pack};

mod dxva;
mod va;
fn write_deltas(b: &mut Bytes, h: &Header) {
    for &v in h.lf_ref.iter().chain(&h.lf_mode) {
        b.i(v as i32);
    }
}

/// What a card needs of a frame besides the work itself.
pub(super) struct Order {
    pub frame: Arc<Frame>,
    /// All kept frames, before this one takes the place of some.
    pub refs: Refs,
}
impl Frame {
    fn name(&self) -> u32 {
        self.surface.get().map_or(u32::MAX, Surface::name)
    }
}
impl Decoder {
    /// Have a card decode the frames of a temporal unit.
    pub(super) fn send(
        &mut self,
        card: &Session,
        m: &mut Media,
        data: &[u8],
        (crew, wanted): (&Crew, bool),
    ) -> Option<Ticket<Shot>> {
        let Some((f, grain)) = self.frames(data, &mut |task| task.send(card))? else {
            self.hidden = true;
            return Some(Ticket::known(Shot::default()));
        };
        let (w, h) = (f.planes[0].w, f.planes[0].h);
        let mut m = m.surface_target((w, h));
        let surface = f.surface.get()?.clone();
        let (signal, chroma) = signal(&m, &f.sequence);
        let offer = m.offer((w, h), signal, !grain.apply);
        let request = (wanted, Shot::default(), offer);
        deliver(surface, crew, request, move |sheet| {
            let s = &f.sequence;
            if grain.apply {
                let mut planes = sheet.planes(w, h);
                grain::apply(&grain, s, &mut planes, [w, h]);
                planar::show(&mut m, &planes, (s.depth, chroma), signal)?
            } else {
                sheet.show(&mut m, (w, h), signal)?
            }
            Some(m)
        })
    }
}
impl Task {
    fn send(mut self, card: &Session) -> Option<()> {
        let order = self.order.take();
        let (s, h) = (&*self.s, &self.h);
        let mut order = order?;
        if s.profile != 0 || s.mono || (s.sx, s.sy) != (1, 1) {
            return None;
        }
        let target = card.surface(Shape {
            format: Format::Av1,
            // Room for all sizes, which spatial layers use in turn.
            w: s.width.max(h.upscaled),
            h: s.height.max(h.height),
            depth: s.depth,
            kept: 9,
        })?;
        let known = |f: &Arc<Frame>| f.surface.get().is_some_and(|s| card.owns(s));
        if !self.refs.iter().flatten().all(known) {
            return None;
        }
        // Later pictures could use these, but not with this decoder.
        for r in &mut order.refs {
            r.take_if(|f| !known(f));
        }
        order.frame.surface.set(target.clone()).ok()?;
        target.submit(&match card.api() {
            Api::Va => self.va(&order),
            Api::Dxva => self.dxva(&order),
        })
    }
    /// Widths and heights of the tiles in superblocks.
    fn tile_sizes(&self) -> [Vec<usize>; 2] {
        let shift = 4 + self.s.sb128 as usize;
        [&self.h.tile_cols, &self.h.tile_rows].map(|v| {
            let size = |v: &[usize]| (v[1] - v[0]).div_ceil(1 << shift);
            v.windows(2).map(size).collect()
        })
    }
    /// The tiles one after the other, and the position of each.
    fn tile_data(&self) -> (Vec<u8>, Vec<usize>) {
        let mut data = vec![];
        let place = |t: &Vec<u8>| {
            let at = data.len();
            data.extend(t);
            at
        };
        let places = self.tiles.iter().map(place).collect();
        (data, places)
    }
    /// Zero for only the smallest transforms, one for the largest, two if the
    /// blocks tell.
    fn transforms(&self) -> usize {
        match (self.h.all_coded_lossless, self.h.tx_select) {
            (true, _) => 0,
            (_, false) => 1,
            _ => 2,
        }
    }
    /// Strengths of the directional filter as they were sent.
    fn strengths(&self, plane: usize) -> [[usize; 2]; 8] {
        self.h.cdef_strength.map(|s| {
            let [first, second] = s[plane];
            [first as usize, second.min(3) as usize]
        })
    }
    fn warps(&self) -> impl Iterator<Item = (usize, &[i32; 6], bool)> {
        self.h.gm[1..].iter().map(|(kind, m)| {
            let bad = *kind > 1 && warp::shear(m).is_none();
            (*kind as usize, m, bad)
        })
    }
    /// Values and presence of the features of all segments.
    fn features(&self, b: &mut Bytes, first: bool) {
        let masks = |b: &mut Bytes| {
            for s in &self.h.seg {
                b.b((0..8).fold(0, |m, i| m | (s[i].is_some() as usize) << i));
            }
        };
        if first {
            masks(b)
        }
        for v in self.h.seg.iter().flatten() {
            b.w(v.unwrap_or(0) as i32);
        }
        if !first {
            masks(b)
        }
    }
}

#[test]
fn signed_filter_deltas_keep_reference_then_mode_order() {
    let h = Header {
        lf_ref: [-1, 2, -3, 4, -5, 6, -7, 8],
        lf_mode: [-9, 10],
        ..Header::default()
    };
    let mut bytes = Bytes::default();
    write_deltas(&mut bytes, &h);
    assert_eq!(bytes.0, [255, 2, 253, 4, 251, 6, 249, 8, 247, 10]);
}

#[test]
fn tile_descriptors_preserve_data_sizes_and_surface_order() {
    let data = [0x0a, 5, 24, 12, 254, 16, 208, 0x32, 3, 0x10, 0x00, 0xab];
    let mut decoder = Decoder::default();
    let mut task = None;
    let (frame, _) = decoder
        .frames(&data, &mut |t| {
            task = Some(t);
            Some(())
        })
        .unwrap()
        .unwrap();
    let order = Order {
        frame,
        refs: Default::default(),
    };
    let task = task.unwrap();
    let dxva = task.dxva(&order);
    assert_eq!(dxva[0].data.len(), 912);
    assert_eq!(dxva[1].data.len(), 16);
    assert_eq!(&dxva[1].data[4..8], &1u32.to_le_bytes());
    assert_eq!(dxva[2].data.len(), 128);
    assert_eq!(dxva[2].data[0], 0xab);
    let va = task.va(&order);
    assert_eq!(va[0].data.len(), 1160);
    assert_eq!(va[1].data.len(), 40);
    assert_eq!(&va[1].data[..4], &1u32.to_le_bytes());
    assert_eq!(va[2].data, [0xab]);
}

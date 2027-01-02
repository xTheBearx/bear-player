//! Allocate HEVC planes and share read handles with dependent pictures.
use super::*;

impl Canvas {
    pub(super) const NONE: u16 = u16::MAX;
    /// Left edge of a coding or transform unit. The next bit is its top.
    pub(super) const UNITS: u8 = 1;
    /// Left and top edges of prediction units.
    pub(super) const PARTS: u8 = 4;
    pub(super) const CODED: u8 = 16;
    pub(super) const INTRA: u8 = 32;
    /// Samples no filter may change.
    pub(super) const EXACT: u8 = 64;
    pub(super) const SKIP: u8 = 128;
    pub(super) fn new(s: &Sequence, poc: i32, shop: &Shop) -> Self {
        let cols = s.w.div_ceil(4);
        let cells = cols * s.h.div_ceil(4);
        let ctbs = s.w.div_ceil(1 << s.ctb);
        let blocks = ctbs * s.h.div_ceil(1 << s.ctb);
        let planes = Self::make_planes(s, shop);
        let motion = shop.motion.writer(cells, Motion::INTRA);
        let slice = shop.slice.writer(blocks, Self::NONE);

        let image = Image::shared(&planes, (s, poc), (cols, ctbs), (&motion, &slice));
        Self {
            planes,
            cols,
            ctbs,
            info: vec![],
            depth: vec![],
            modes: vec![],
            qp: vec![],
            motion,
            slice,
            tile: vec![],
            sao: vec![],
            slices: vec![],
            _ends: [&image.rows, &image.lines].map(|p| Finish(p.clone())),
            image,
        }
    }
    fn make_planes(s: &Sequence, shop: &Shop) -> Vec<Plane<Writer<u16>>> {
        let (dx, dy) = s.sub();
        let count = if s.format == 0 { 1 } else { 3 };
        (0..count)
            .map(|i| {
                let (w, h) = if i == 0 {
                    (s.w, s.h)
                } else {
                    (s.w / dx, s.h / dy)
                };
                Plane {
                    data: shop.samples[i.min(1)].writer(w * h, 0),
                    stride: w,
                    w,
                    h,
                }
            })
            .collect()
    }
    /// Get ready for the first block.
    pub(super) fn equip(&mut self, side: Side) {
        let (cells, blocks) = (self.motion.rows().len(), self.slice.rows().len());
        // Every cell is written before it is read, except the block tables.
        (self.info, self.depth, self.modes) = (side.info, side.depth, side.modes);
        (self.qp, self.tile, self.sao) = (side.qp, side.tile, side.sao);
        self.info.resize(cells, 0);
        self.depth.resize(cells, 0);
        self.modes.resize(cells, 1);
        self.qp.resize(cells, 0);
        self.tile.resize(blocks, 0);
        self.sao.clear();
        self.sao.resize(blocks, Default::default());
        self.slice.from(0).fill(Self::NONE)
    }
    /// End decoding and return the memory of the side information.
    pub(super) fn close(self) -> Side {
        if !self.slices.is_empty() {
            let _ = self.image.slices.set(self.slices);
        }
        Side {
            info: self.info,
            depth: self.depth,
            modes: self.modes,
            qp: self.qp,
            tile: self.tile,
            sao: self.sao,
        }
    }
    pub(super) fn cell(&self, x: usize, y: usize) -> usize {
        y / 4 * self.cols + x / 4
    }
    pub(super) fn fill(&mut self, x: usize, y: usize, n: usize, f: impl Fn(&mut Self, usize)) {
        let start = self.cell(x, y);
        for j in 0..n / 4 {
            for i in 0..n / 4 {
                f(self, start + j * self.cols + i)
            }
        }
    }
    /// Mark the left and top edges of a block.
    pub(super) fn mark(&mut self, [x, y, w, h]: [usize; 4], edge: u8) {
        let start = self.cell(x, y);
        for i in 0..h / 4 {
            self.info[start + i * self.cols] |= edge
        }
        for v in &mut self.info[start..start + w / 4] {
            *v |= edge << 1
        }
    }
}
impl Image {
    fn shared(
        planes: &[Plane<Writer<u16>>],
        (s, poc): (&Sequence, i32),
        (cols, ctbs): (usize, usize),
        (motion, slice): (&Writer<Motion>, &Writer<u16>),
    ) -> Arc<Image> {
        Arc::new(Image {
            planes: planes
                .iter()
                .map(|p| Plane {
                    data: p.data.rows().clone(),
                    stride: p.stride,
                    w: p.w,
                    h: p.h,
                })
                .collect(),
            depth: s.depth,
            poc,
            cols,
            ctbs,
            ctb: s.ctb,
            motion: motion.rows().clone(),
            slice: slice.rows().clone(),
            slices: OnceLock::new(),
            rows: Default::default(),
            lines: Default::default(),
            surface: Default::default(),
        })
    }
    pub(super) fn cell(&self, x: usize, y: usize) -> usize {
        y / 4 * self.cols + x / 4
    }
    pub(super) fn slice_at(&self, x: usize, y: usize) -> Option<&SliceInfo> {
        let i = (y >> self.ctb) * self.ctbs + (x >> self.ctb);
        self.slices.get()?.get(*self.slice.get(i) as usize)
    }
}

//! Convert decoded pictures, publish inspector data and run queued frames.
use super::*;

impl Current {
    /// The field that is shown first, for interlaced sequences.
    pub(super) fn first_field(&self) -> Option<usize> {
        (!self.sps.frame_only).then(|| {
            let [top, bottom] = self.frame.poc;
            if self.frame.paired && top == bottom {
                // The field decoded first.
                usize::from(self.h.side == 1)
            } else {
                usize::from(bottom < top)
            }
        })
    }
    fn inspect_blocks(&self) -> Vec<crate::inspection::BlockInfo> {
        let (sps, motion) = (&self.sps, &self.canvas.motion[0]);
        let bias = 6 * (sps.depth[0] as i16 - 8);
        // Separate fields and mixed pairs have different spatial grids.
        // A card tells nothing about the blocks.
        let grid = self.canvas.grids.first();
        let grid = grid.filter(|_| !(self.h.field() || sps.mbaff));
        grid.map_or(vec![], |grid| {
            (0..grid.qp.len())
                .map(|mb| crate::inspection::BlockInfo {
                    qp: grid.qp[mb] as i16 - bias,
                    // The central block stands for the macroblock.
                    motion: std::array::from_fn(|l| {
                        let inter = motion.slice[mb] != 0 && motion.kind[mb] & INTRA == 0;
                        (inter && motion.refs[l][mb][3] >= 0)
                            .then(|| motion.vectors[l][mb][10].map(|v| v as i32))
                    }),
                    large: motion.kind[mb] & frame::LARGE != 0,
                })
                .collect()
        })
    }
    /// Describe the picture for the inspector.
    pub(super) fn inspect(&self) -> crate::inspection::FrameInfo {
        let sps = &self.sps;
        crate::inspection::FrameInfo {
            kind: match self.kinds {
                _ if self.h.idr => "IDR",
                [_, true] => "B",
                [true, _] => "P",
                _ => "I",
            },
            bytes: 0,
            depth: sps.depth[0],
            cols: sps.cols,
            crop: [sps.crop[0], sps.crop[2]],
            blocks: self.inspect_blocks(),
        }
    }
    fn decode_passes(
        &mut self,
        bench: &mut Bench,
        pic: &frame::Picture,
        stop: &AtomicBool,
    ) -> Option<bool> {
        let passes = std::mem::take(&mut self.passes);
        let count = passes.len();
        let mut fine = true;
        for (k, pass) in passes.into_iter().enumerate() {
            let trail = &mut bench.trail;
            trail.start(&self.sps, &pass.first()?.work.h, k + 1 == count);
            fine =
                fine && pass.into_iter().all(|t| {
                    let follow = Follow { trail, pic, stop };
                    let mut r = Reader::new(&t.data);
                    r.pos = t.pos;
                    let (canvas, scratch) = (&mut self.canvas, &mut bench.scratch);
                    let follow = Some(follow);
                    let (r, lost) = ([r; 3], [false; 2]);
                    t.work
                        .decode(&self.sps, (r, lost), (canvas, scratch), follow)
                        .1
                }) && trail.complete()
        }
        Some(fine)
    }
    pub(super) fn output_shot(&self, m: &Media) -> Shot {
        let mut shot = Shot::default();
        if !self.hidden {
            shot.field = self.first_field();
            if m.capture_info {
                shot.info = Some(Arc::new(self.inspect()))
            }
        }
        shot
    }
    fn decode_picture(
        &mut self,
        shop: &Arc<Shop>,
        stop: &AtomicBool,
    ) -> Option<(Box<Bench>, Arc<frame::Picture>)> {
        let mut bench = shop.tools.take::<Bench>();
        self.canvas.equip(shop);
        let pic = self.canvas.pic.clone();
        let fine = self.decode_passes(&mut bench, &pic, stop)?;
        if !fine {
            shop.tools.give(bench);
            return None;
        }
        Some((bench, pic))
    }
    /// Decode, filter and convert a frame whose slices were collected. Rows
    /// are published as soon as they are finished.
    pub(super) fn run(
        mut self,
        mut m: Media,
        size: (usize, usize),
        shop: &Arc<Shop>,
        (stop, wanted): (&AtomicBool, bool),
    ) -> Option<Shot> {
        let (bench, pic) = self.decode_picture(shop, stop)?;
        let mut shot = self.output_shot(&m);
        self.canvas.close(shop);
        shop.tools.give(bench);
        if self.hidden {
            return Some(shot);
        }
        let (sps, side) = (self.sps, self.frame.coded);
        let shop = shop.clone();
        shot.show(wanted, move || {
            let mut planar = shop.tools.take();
            let done = draw(
                (&sps, side),
                size,
                pic.samples.view(),
                (&mut planar, &mut m),
            );
            shop.tools.give(planar);
            done.map(|_| m)
        })?;
        Some(shot)
    }
}
/// Queue the visible part of a frame for display. `side` tells which fields
/// are present.
pub(super) fn draw(
    (sps, side): (&Sps, u8),
    (w, h): (usize, usize),
    planes: View,
    (planar, m): (&mut Vec<u8>, &mut Media),
) -> Option<()> {
    let depth = sps.depth[0].max(sps.depth[1]);
    let out = Output {
        sps,
        w,
        h,
        side,
        depth,
    };
    out.planar(planes, planar);
    let signal = sps.signal.unwrap_or(m.signal);
    let chroma = match sps.format {
        2 => Chroma::C422,
        3 if signal.matrix == 0 && sps.signal.is_some() => Chroma::Rgb,
        3 => Chroma::C444,
        // Pictures without colour have neutral planes.
        _ => Chroma::C420,
    };
    m.sized_picture(planar, (w, h), (depth, chroma), signal)
}
/// The visible part of a frame.
struct Output<'a> {
    sps: &'a Sps,
    w: usize,
    h: usize,
    /// Fields present. Lines of a missing field repeat the other one.
    side: u8,
    depth: usize,
}
impl Output<'_> {
    fn planar(&self, planes: View, planar: &mut Vec<u8>) {
        let (depth, sps) = (self.depth, self.sps);
        planar.clear();
        match planes {
            View::Narrow(p) => self.write(p, |v, _| [v], planar),
            View::Wide(p) => self.write(
                p,
                |v, k| (v << (depth - sps.depth[(k > 0) as usize])).to_le_bytes(),
                planar,
            ),
        }
    }
    fn source_row(&self, y: usize) -> usize {
        match self.side {
            1 => y & !1,
            2 => y | 1,
            _ => y,
        }
    }
    /// Write all planes as bytes.
    fn write<P: Copy, const N: usize>(
        &self,
        planes: [&[P]; 3],
        bytes: impl Fn(P, usize) -> [u8; N],
        out: &mut Vec<u8>,
    ) {
        let (sps, w, h) = (self.sps, self.w, self.h);
        let (sx, sy) = sps.shifts();
        let [left, _, top, _] = sps.crop;
        let count = if sps.format == 0 { 1 } else { 3 };
        for (k, p) in planes.iter().enumerate().take(count) {
            let (sx, sy) = if k == 0 { (0, 0) } else { (sx, sy) };
            let stride = (sps.cols * 16) >> sx;
            let width = w.div_ceil(1 << sx);
            for y in 0..h.div_ceil(1 << sy) {
                let y = self.source_row((top >> sy) + y);
                let line = &p[y * stride + (left >> sx)..][..width];
                let at = out.len();
                out.resize(at + width * N, 0);
                for (o, &v) in out[at..].as_chunks_mut::<N>().0.iter_mut().zip(line) {
                    *o = bytes(v, k)
                }
            }
        }
        if sps.format == 0 {
            self.neutral_chroma::<N>(out)
        }
    }
    fn neutral_chroma<const N: usize>(&self, out: &mut Vec<u8>) {
        let (w, h) = (self.w, self.h);
        let level = (1usize << (self.depth - 1)).to_le_bytes();
        for _ in 0..2 * w.div_ceil(2) * h.div_ceil(2) {
            out.extend_from_slice(&level[..N])
        }
    }
}

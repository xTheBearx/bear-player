//! Trial decoding for candidate HEVC parameter sets.
use super::*;

/// Buffers for trials, which only decode as far as the data makes sense.
pub struct Bench {
    /// Large enough for any size, of which only a part is used.
    pic: Canvas,
    buffers: Box<Buffers>,
}
impl Bench {
    /// `area` is the size of the largest picture in samples.
    pub fn new(area: usize) -> Self {
        let s = Sequence {
            w: 4096,
            h: area.div_ceil(4096).next_multiple_of(64),
            format: 1,
            ctb: 4,
            ..Sequence::default()
        };
        let mut pic = Canvas::new(&s, 0, &Shop::default());
        pic.equip(Side::default());
        Self {
            pic,
            buffers: Box::default(),
        }
    }
    /// Samples of a plane of the picture decoded last.
    pub fn plane(&self, i: usize) -> (&[u16], usize) {
        let p = &self.pic.planes[i];
        (&p.data[..p.stride * p.h], p.stride)
    }

    fn prepare_picture(pic: &mut Canvas, s: &Sequence, (cols, all): (usize, usize), first: usize) {
        for (i, plane) in pic.planes.iter_mut().enumerate() {
            let half = i.min(1);
            (plane.w, plane.h, plane.stride) = (s.w >> half, s.h >> half, s.w >> half)
        }
        pic.cols = s.w.div_ceil(4);
        pic.ctbs = cols;
        pic.slice.from(0)[..all].fill(Canvas::NONE);
        pic.tile[..all].fill(0);
        pic.slices.clear();
        pic.slices.push(SliceInfo {
            first,
            disabled: true,
            across: false,
            beta: 0,
            tc: 0,
            kind: 2,
            refs: [[(0, false); 16]; 2],
        });
    }
    /// Decode an intra slice. Rows that are parts of their own end the trial
    /// if they do not fit.
    pub fn run(&mut self, piece: &Piece, head: &Head, parsed: &Parsed) -> Outcome {
        let (s, h) = (&*parsed.s, &head.h);
        let cols = s.w.div_ceil(1 << s.ctb);
        let all = cols * s.h.div_ceil(1 << s.ctb);
        let mut out = Outcome {
            done: 0,
            all,
            exact: false,
            parts: 0,
            used: 0.,
        };
        let pic = &mut self.pic;
        let room = pic.planes[0].data.all().len();
        if h.kind != 2 || s.w.next_multiple_of(64) * s.h.next_multiple_of(64) > room {
            return out;
        }

        Self::prepare_picture(pic, s, (cols, all), h.first);

        let data = &piece.data[head.start.min(piece.data.len())..];
        let mut worker = self.setup(data, parsed, h);
        worker.trial(piece, head, data, &mut out);
        self.buffers.block.fill(0);
        out
    }
    fn setup<'a>(&'a mut self, data: &'a [u8], parsed: &'a Parsed, h: &'a Slice) -> Worker<'a> {
        let (s, p) = (&*parsed.s, &*parsed.p);
        let clean = context::initial(h.init, h.qp);
        Worker {
            r: Cabac::new(data, clean, [0; 4]),
            s,
            p,
            h,
            refs: &EMPTY_REFS,
            table: Default::default(),
            forward: false,
            pic: &mut self.pic,
            slice: 0,
            tile: 0,
            qp: h.qp,
            predicted: &mut self.buffers.predicted,
            block: &mut self.buffers.block,
            luma: &mut self.buffers.luma,
            state: Default::default(),
        }
    }
}
static EMPTY_REFS: [Vec<Reference>; 2] = [Vec::new(), Vec::new()];
impl Worker<'_> {
    fn trial(&mut self, piece: &Piece, head: &Head, data: &[u8], out: &mut Outcome) {
        let (p, h) = (self.p, self.h);
        let (all, cols) = (out.all, self.pic.ctbs);
        let end = data.iter().rposition(|&v| v != 0).map_or(0, |i| i + 1);
        let clean = self.r.contexts;
        let mut above: Option<Saved> = None;
        for at in h.segment..all {
            let (col, row) = (at % cols, at / cols);
            if !self.trial_block(at, (col, row), clean, &mut above) {
                break;
            }
            out.done += 1;
            if self.r.terminate() {
                out.exact = self.r.position() == end;
                break;
            }
            if p.sync && col + 1 == cols {
                if !self.end_part(piece, head, out.parts) {
                    break;
                }
                out.parts += 1;
            }
        }
        out.used = self.r.position() as f64 / end.max(1) as f64;
    }

    fn trial_block(
        &mut self,
        at: usize,
        (col, row): (usize, usize),
        clean: [u8; context::COUNT],
        above: &mut Option<Saved>,
    ) -> bool {
        let (s, p) = (self.s, self.p);
        if p.sync && col == 0 {
            self.try_row(at, row, clean, above.as_ref())
        }
        self.pic.slice.from(at)[0] = 0;
        self.offsets(col, row);
        let l = s.ctb;
        if self.tree(col << l, row << l, l).is_none() || self.r.exhausted() {
            return false;
        }

        if p.sync && col == 1 {
            *above = Some(Saved {
                contexts: self.r.contexts,
                rice: [0; 4],
                qp: 0,
            })
        }
        true
    }
    fn try_row(
        &mut self,
        at: usize,
        row: usize,
        clean: [u8; context::COUNT],
        above: Option<&Saved>,
    ) {
        let cols = self.pic.ctbs;
        let h = self.h;
        if at != h.segment {
            self.r.restart(self.r.position())
        }
        self.qp = h.qp;
        self.r.contexts = clean;
        if row > 0
            && cols > 1
            && self.reaches(at - cols + 1)
            && let Some(v) = above
        {
            self.r.contexts = v.contexts
        }
    }
    fn end_part(&mut self, piece: &Piece, head: &Head, part: usize) -> bool {
        let whole = self.r.terminate();
        let place = head.start + self.r.position();
        let edge = self.h.offsets.get(part).copied();
        whole && edge.is_none_or(|e| e == place + piece.escapes(place))
    }
}

// Decode slices with parameters that are only assumed, to find the ones that
// a stream was made with after its parameter sets were lost.
use super::*;
use crate::bits::Writer;

/// Everything about a stream that its slices do not say.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Size as coded, and what of it is not shown at the right and bottom.
    pub size: [usize; 2],
    pub crop: [usize; 2],
    pub depth: usize,
    /// Tree blocks, smallest coding blocks and largest transforms, as powers
    /// of two.
    pub ctb: usize,
    pub min: usize,
    pub transform: usize,
    /// Depth of transforms in inter and intra blocks.
    pub split: [usize; 2],
    pub amp: bool,
    pub sao: bool,
    /// The usual scaling lists instead of none.
    pub scaling: bool,
    pub temporal: bool,
    pub strong: bool,
    pub poc_bits: usize,
    /// Distances to the references of every set, all used and in the past.
    pub sets: Vec<Vec<usize>>,
    /// Numbers of the picture parameter sets in use.
    pub ids: Vec<usize>,
    pub output: bool,
    pub init: bool,
    pub refs: [usize; 2],
    pub qp: i32,
    pub constrained: bool,
    pub skip: bool,
    pub hiding: bool,
    pub qdepth: Option<usize>,
    pub chroma: [i32; 2],
    pub offset: bool,
    pub weight: [bool; 2],
    pub sync: bool,
    pub across: bool,
    /// Slices can change the deblocking filter.
    pub filter: bool,
    /// Strengths of the filter, unless it is off.
    pub deblock: Option<[i32; 2]>,
    pub lists: bool,
    /// Primaries, transfer curve and matrix of the colours.
    pub colours: Option<[usize; 3]>,
    /// Pictures decoded ahead of their display, and pictures kept.
    pub reorder: usize,
    pub kept: usize,
}
impl Default for Plan {
    fn default() -> Self {
        Self {
            size: [1920, 1080],
            crop: [0; 2],
            depth: 8,
            ctb: 6,
            min: 3,
            transform: 5,
            split: [0; 2],
            amp: false,
            sao: true,
            scaling: false,
            temporal: true,
            strong: true,
            poc_bits: 8,
            sets: vec![],
            ids: vec![0],
            output: false,
            init: false,
            refs: [1; 2],
            qp: 26,
            constrained: false,
            skip: false,
            hiding: true,
            qdepth: Some(1),
            chroma: [0; 2],
            offset: false,
            weight: [false; 2],
            sync: true,
            across: true,
            filter: false,
            deblock: Some([0; 2]),
            lists: false,
            colours: None,
            reorder: 0,
            kept: 4,
        }
    }
}
impl Plan {
    /// Parameter sets with these values.
    pub fn sets(&self) -> Vec<Vec<u8>> {
        let mut w = Writer::default();
        w.put(16, 0x4001).put(4, 0).put(2, 3).put(6, 0).put(3, 0);
        w.flag(true).put(16, 0xffff);
        self.profile(&mut w);
        w.flag(true).ue(self.kept).ue(self.reorder).ue(0);
        w.put(6, 0).ue(0).flag(false).flag(false);
        let mut out = vec![w.unit()];
        w.put(16, 0x4201).put(4, 0).put(3, 0).flag(true);
        self.profile(&mut w);
        w.ue(0).ue(1).ue(self.size[0]).ue(self.size[1]);
        let [right, bottom] = self.crop;
        w.flag(self.crop != [0; 2]);
        if self.crop != [0; 2] {
            w.ue(0).ue(right / 2).ue(0).ue(bottom / 2);
        }
        w.ue(self.depth - 8)
            .ue(self.depth - 8)
            .ue(self.poc_bits - 4);
        w.flag(true).ue(self.kept).ue(self.reorder).ue(0);
        w.ue(self.min - 3).ue(self.ctb - self.min);
        w.ue(0).ue(self.transform - 2);
        w.ue(self.split[0]).ue(self.split[1]);
        w.flag(self.scaling);
        if self.scaling {
            w.flag(false);
        }
        w.flag(self.amp).flag(self.sao).flag(false);
        w.ue(self.sets.len());
        for (i, set) in self.sets.iter().enumerate() {
            if i > 0 {
                w.flag(false);
            }
            w.ue(set.len()).ue(0);
            let mut last = 0;
            for d in set {
                w.ue(d - last - 1).flag(true);
                last = *d
            }
        }
        w.flag(false).flag(self.temporal).flag(self.strong);
        w.flag(self.colours.is_some());
        if let Some(list) = self.colours {
            // Neither shape nor overscan, but video of limited range.
            w.put(2, 0).flag(true).put(3, 5).flag(false).flag(true);
            for v in list {
                w.put(8, v);
            }
            w.put(4, 0).put(3, 0).flag(false);
        }
        w.flag(false);
        out.push(w.unit());
        for &id in &self.ids {
            w.put(16, 0x4401).ue(id).ue(0).flag(false).flag(self.output);
            w.put(3, 0).flag(self.hiding).flag(self.init);
            w.ue(self.refs[0] - 1).ue(self.refs[1] - 1);
            w.se(self.qp - 26).flag(self.constrained).flag(self.skip);
            w.flag(self.qdepth.is_some());
            if let Some(n) = self.qdepth {
                w.ue(n);
            }
            w.se(self.chroma[0]).se(self.chroma[1]).flag(self.offset);
            w.flag(self.weight[0]).flag(self.weight[1]).flag(false);
            w.flag(false).flag(self.sync).flag(self.across);
            let special = self.filter || self.deblock != Some([0; 2]);
            w.flag(special);
            if special {
                w.flag(self.filter).flag(self.deblock.is_none());
                if let Some([beta, tc]) = self.deblock {
                    w.se(beta).se(tc);
                }
            }
            w.flag(false).flag(self.lists).ue(0).flag(false).flag(false);
            out.push(w.unit())
        }
        out
    }
    fn profile(&self, w: &mut Writer) {
        let profile = if self.depth > 8 { 2 } else { 1 };
        w.put(3, 0).put(5, profile);
        w.put(32, 1 << (31 - profile) | 1 << 29);
        w.put(4, 9).put(32, 0).put(12, 0);
        // Thirty times the level, by the size of the pictures.
        let area = self.size[0] * self.size[1];
        let level = match area {
            ..=552_960 => 90,
            552_961..=983_040 => 93,
            983_041..=2_228_224 => 123,
            2_228_225..=8_912_896 => 153,
            _ => 183,
        };
        w.put(8, level);
    }
    /// The same in the form that decoding needs.
    pub fn parsed(&self) -> Option<Parsed> {
        let sets = self.sets();
        let mut data = vec![];
        unescape(&sets[1][2..], &mut data);
        let s = Sequence::parse(&mut Bits::new(&data))?.1;
        unescape(&sets[2][2..], &mut data);
        let p = Parameters::parse(&mut Bits::new(&data), |_| (1, false))?.1;
        Some(Parsed {
            s: Arc::new(s),
            p: Arc::new(p),
        })
    }
}
pub struct Parsed {
    s: Arc<Sequence>,
    p: Arc<Parameters>,
}
/// A slice without its escapes.
pub struct Piece {
    pub kind: usize,
    /// Temporal layer.
    pub layer: usize,
    /// The first slice of a picture.
    pub leads: bool,
    pub id: usize,
    data: Vec<u8>,
    /// Places in the data where an escape was.
    holes: Vec<usize>,
}
/// A complete header.
pub struct Head {
    h: Slice,
    /// Where the data begins, in bytes.
    start: usize,
    /// It ends as it must, and the parts that it lists fit into the slice.
    pub fine: bool,
    /// Lengths of the parts.
    parts: usize,
}
impl Head {
    /// Bytes that say how the data that follows is read.
    pub fn place(&self) -> Vec<u8> {
        let sao = self.h.sao;
        vec![self.start as u8, sao[0] as u8, sao[1] as u8]
    }
    /// The first tree block.
    pub fn first(&self) -> usize {
        self.h.segment
    }
    pub fn qp(&self) -> i32 {
        self.h.qp
    }
    /// Zero for a slice with two lists, one with one, two without any.
    pub fn lists(&self) -> usize {
        self.h.kind
    }
    pub fn count(&self) -> [usize; 2] {
        self.h.count
    }
    /// Rows of tree blocks if every one is a part, or zero.
    pub fn rows(&self) -> usize {
        self.parts
    }
    /// Pictures that this one and later ones need.
    pub fn named(&self) -> impl Iterator<Item = (i32, bool)> {
        self.h.named.iter().map(|n| (n.poc, n.used))
    }
}
/// What decoding a slice came to.
#[derive(Clone, Copy, Debug)]
pub struct Outcome {
    /// Tree blocks decoded and all of the picture.
    pub done: usize,
    pub all: usize,
    /// The slice ended exactly with its data.
    pub exact: bool,
    /// Parts of the slice that ended where they should.
    pub parts: usize,
    /// Share of the data that was used.
    pub used: f64,
}
impl Piece {
    pub fn new(nal: &[u8]) -> Option<Self> {
        let kind = (*nal.first()? >> 1) as usize & 63;
        let b = nal.get(2..)?;
        let mut data = Vec::with_capacity(b.len());
        let mut holes = vec![];
        let mut zeros = 0;
        for &v in b {
            if zeros >= 2 && v == 3 {
                holes.push(data.len());
                zeros = 0;
                continue;
            }
            zeros = if v == 0 { zeros + 1 } else { 0 };
            data.push(v)
        }
        let mut r = Bits::new(&data);
        let leads = r.flag()?;
        if (16..=23).contains(&kind) {
            r.skip(1)?
        }
        let id = r.ue().filter(|&v| v < 64)?;
        Some(Self {
            kind,
            layer: (nal[1] as usize & 7).saturating_sub(1),
            leads,
            id,
            data,
            holes,
        })
    }
    /// Bytes of the slice.
    pub fn len(&self) -> usize {
        self.data.len()
    }
    pub fn key(&self) -> bool {
        self.kind >= 16
    }
    /// Counts restart here.
    pub fn fresh(&self) -> bool {
        matches!(self.kind, 19 | 20)
    }
    /// Later pictures count from this one.
    pub fn counts(&self) -> bool {
        self.layer == 0 && !(6..=9).contains(&self.kind) && (self.kind > 9 || self.kind % 2 == 1)
    }
    /// The header, if it is possible. `prev` is the count of the last picture
    /// that others count from.
    pub fn header(&self, parsed: &Parsed, prev: i32) -> Option<Head> {
        let mut r = Bits::new(&self.data);
        let sets = |_| Some((&*parsed.s, &*parsed.p));
        let mut h = Slice::parse(&mut r, self.kind, sets, prev, None, false)?;
        let start = r.pos / 8;
        let mut place = start + self.escapes(start);
        // Lengths of the parts count the escapes.
        let mut ends = vec![];
        for n in &h.offsets {
            place += n;
            ends.push(place)
        }
        let all = self.data.len() + self.holes.len();
        let fine = h.aligned && ends.last().is_none_or(|&e| e < all);
        let parts = if h.offsets.is_empty() {
            0
        } else {
            h.offsets.len() + 1
        };
        h.offsets = ends;
        Some(Head {
            h,
            start,
            fine,
            parts,
        })
    }
    /// The count of a picture, unless it is not shown, and how many lists of references its slices use,
    /// in the terms of `Head::lists`.
    pub fn count(&self, parsed: &Parsed, prev: i32) -> Option<(i32, usize)> {
        let sets = |_| Some((&*parsed.s, &*parsed.p));
        let r = &mut Bits::new(&self.data);
        let h = Slice::parse(r, self.kind, sets, prev, None, true)?;
        // What looks like a mark against it is mostly a part of the count.
        h.shown.then_some((h.poc, h.kind))
    }
    /// Escapes in front of a place in the data.
    fn escapes(&self, at: usize) -> usize {
        self.holes.partition_point(|&h| h < at)
    }
}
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
        Self {
            pic: Canvas::new(&s, None),
            buffers: Box::new(Buffers {
                predicted: [[0; predict::ROW * predict::ROW]; 2],
                block: [0; 1024],
                luma: [0; 1024],
                copies: vec![],
            }),
        }
    }
    /// Samples of a plane of the picture decoded last.
    pub fn plane(&self, i: usize) -> (&[u16], usize) {
        let p = &self.pic.planes[i];
        (&p.data[..p.stride * p.h], p.stride)
    }
    /// Decode an intra slice. Rows that are parts of their own end the trial
    /// if they do not fit.
    pub fn run(&mut self, piece: &Piece, head: &Head, parsed: &Parsed) -> Outcome {
        let (s, p, h) = (&*parsed.s, &*parsed.p, &head.h);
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
        let room = pic.planes[0].data.len();
        if h.kind != 2 || s.w.next_multiple_of(64) * s.h.next_multiple_of(64) > room {
            return out;
        }
        for (i, plane) in pic.planes.iter_mut().enumerate() {
            let half = i.min(1);
            (plane.w, plane.h, plane.stride) = (s.w >> half, s.h >> half, s.w >> half)
        }
        pic.cols = s.w.div_ceil(4);
        pic.ctbs = cols;
        pic.ctb = s.ctb;
        pic.slice[..all].fill(Canvas::NONE);
        pic.tile[..all].fill(0);
        pic.slices.clear();
        pic.slices.push(SliceInfo {
            first: h.first,
            disabled: true,
            across: false,
            beta: 0,
            tc: 0,
            kind: 2,
            refs: [[(0, false); 16]; 2],
        });
        let data = &piece.data[head.start.min(piece.data.len())..];
        let end = data.iter().rposition(|&v| v != 0).map_or(0, |i| i + 1);
        let clean = context::initial(h.init, h.qp);
        let mut above: Option<Saved> = None;
        let mut w = Worker {
            r: Cabac::new(data, clean, [0; 4]),
            s,
            p,
            h,
            refs: &[vec![], vec![]],
            table: Default::default(),
            forward: false,
            pic,
            slice: 0,
            tile: 0,
            qp: h.qp,
            predicted: &mut self.buffers.predicted,
            block: &mut self.buffers.block,
            luma: &mut self.buffers.luma,
            state: Default::default(),
        };
        for at in h.segment..all {
            let (col, row) = (at % cols, at / cols);
            if p.sync && col == 0 {
                if at != h.segment {
                    w.r.restart(w.r.position())
                }
                w.qp = h.qp;
                w.r.contexts = clean;
                if row > 0
                    && cols > 1
                    && w.reaches(at - cols + 1)
                    && let Some(v) = &above
                {
                    w.r.contexts = v.contexts
                }
            }
            w.pic.slice[at] = 0;
            w.offsets(col, row);
            let l = s.ctb;
            if w.tree(col << l, row << l, l).is_none() || w.r.exhausted() {
                break;
            }
            out.done += 1;
            if p.sync && col == 1 {
                above = Some(Saved {
                    contexts: w.r.contexts,
                    rice: [0; 4],
                    qp: 0,
                })
            }
            if w.r.terminate() {
                out.exact = w.r.position() == end;
                break;
            }
            if p.sync && col + 1 == cols {
                let whole = w.r.terminate();
                let place = head.start + w.r.position();
                let edge = h.offsets.get(out.parts).copied();
                if !whole || edge.is_some_and(|e| e != place + piece.escapes(place)) {
                    break;
                }
                out.parts += 1
            }
        }
        out.used = w.r.position() as f64 / end.max(1) as f64;
        self.buffers.block.fill(0);
        out
    }
}
#[test]
fn plans_survive_their_sets() {
    let plan = Plan {
        size: [1920, 1088],
        crop: [0, 8],
        depth: 10,
        ctb: 5,
        qp: 22,
        refs: [3, 1],
        sets: vec![vec![1], vec![1, 3]],
        weight: [true, false],
        qdepth: None,
        filter: true,
        ..Plan::default()
    };
    let Parsed { s, p } = plan.parsed().unwrap();
    assert_eq!((s.window, s.depth), ([0, 0, 1920, 1080], [10, 10]));
    assert_eq!((s.ctb, s.min, s.max_t, s.bits), (5, 3, 5, 8));
    assert_eq!(
        s.sets[1].iter().map(|d| d.poc).collect::<Vec<_>>(),
        [-1, -3]
    );
    assert!(s.sao && s.temporal && s.smoothing && !s.amp);
    assert_eq!((p.qp, p.refs, p.weight), (22, [3, 1], [true, false]));
    assert!(p.sync && p.across && p.override_filter && !p.disable);
}
/// Size of the pictures of a sequence parameter set, without the bytes that
/// keep start codes apart.
pub fn area(set: &[u8]) -> Option<[usize; 2]> {
    let s = Sequence::parse(&mut Bits::new(set.get(2..)?))?.1;
    Some([s.window[2], s.window[3]])
}

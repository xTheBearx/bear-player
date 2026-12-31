// Decode slices with parameters that are only assumed, to find the ones that
// a stream was made with after its parameter sets were lost.
mod profile;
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
    /// Primaries, transfer curve, matrix and full-range flag.
    pub colours: Option<([usize; 3], bool)>,
    /// Pictures decoded ahead of their display, and pictures kept.
    pub reorder: usize,
    pub kept: usize,
}
impl Plan {
    /// Baseline Main profile settings before assigning picture parameter set IDs.
    const MAIN: Self = Self {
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
        sets: Vec::new(),
        ids: Vec::new(),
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
    };
}
impl Default for Plan {
    fn default() -> Self {
        Self {
            ids: vec![0],
            ..Self::MAIN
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
        self.write_sequence(&mut w);
        out.push(w.unit());
        for &id in &self.ids {
            self.write_picture(&mut w, id);
            out.push(w.unit())
        }
        out
    }

    fn write_sequence(&self, w: &mut Writer) {
        w.put(16, 0x4201).put(4, 0).put(3, 0).flag(true);
        self.profile(w);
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
        self.write_references(w);
        self.write_colour(w);
    }
    fn write_references(&self, w: &mut Writer) {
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
    }
    fn write_colour(&self, w: &mut Writer) {
        w.flag(self.colours.is_some());
        if let Some((list, full)) = self.colours {
            w.put(2, 0).flag(true).put(3, 5);
            w.flag(full).flag(true);
            for v in list {
                w.put(8, v);
            }
            w.put(4, 0).put(3, 0).flag(false);
        }
        w.flag(false);
    }
    fn write_picture(&self, w: &mut Writer, id: usize) {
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
    pub fn first_tree_block(&self) -> usize {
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
        let mut h = Slice::parse(&mut r, (self.kind, prev, false), sets, None)?;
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
    /// The count of a picture, unless it is not shown, and how many lists of references its
    /// slices use,
    /// in the terms of `Head::lists`.
    pub fn count(&self, parsed: &Parsed, prev: i32) -> Option<(i32, usize)> {
        let sets = |_| Some((&*parsed.s, &*parsed.p));
        let r = &mut Bits::new(&self.data);
        let h = Slice::parse(r, (self.kind, prev, true), sets, None)?;
        // What looks like a mark against it is mostly a part of the count.
        h.shown.then_some((h.poc, h.kind))
    }
    /// Escapes in front of a place in the data.
    fn escapes(&self, at: usize) -> usize {
        self.holes.partition_point(|&h| h < at)
    }
}

mod bench;
pub use bench::Bench;
mod metadata;
#[cfg(test)]
mod tests;
pub use metadata::{area, signal};

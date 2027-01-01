// Decoded frames with their motion data, picture order counts and the
// reference picture lists, ITU-T H.264 sections 8.2.1, 8.2.4 and 8.2.5.
use super::{
    header::{Header, Kind, Mark},
    params::Sps,
    sample::{Planes, Samples},
    slice::Grid,
};
use crate::hardware::Surface;
use crate::pool::{Finish, Progress, Rows, Shelf, Tools, Writer};
use std::sync::{Arc, OnceLock};

// Macroblock properties.
pub const NXN: u16 = 1;
pub const WHOLE: u16 = 2;
pub const RAW: u16 = 4;
pub const INTRA: u16 = NXN | WHOLE | RAW;
pub const INTER: u16 = 8;
pub const SKIP: u16 = 16;
/// Direct prediction of the whole macroblock.
pub const DIRECT: u16 = 32;
pub const LARGE: u16 = 64;
pub const FIELD: u16 = 128;
/// Switching intra macroblock.
pub const SWITCH: u16 = 256;
/// Motion can change between 8x8 blocks, or within them.
pub const SPLIT: u16 = 512;
pub const FINE: u16 = 1024;

pub type Vector = [i16; 2];
/// Codes of the reference pictures of every slice.
pub type Lists = Vec<[[u32; 32]; 2]>;
/// Per macroblock data that direct prediction and the loop filter use. Field
/// pictures store their rows interleaved, like field macroblock pairs.
pub struct Motion {
    pub kind: Writer<u16>,
    /// One plus the slice index, zero for a missing macroblock.
    pub slice: Writer<u32>,
    pub vectors: [Writer<[Vector; 16]>; 2],
    pub refs: [Writer<[i8; 4]>; 2],
    pub lists: Lists,
}
impl Motion {
    fn new(n: usize, shop: &Shop) -> Self {
        Self {
            kind: shop.kind.writer(n, 0),
            slice: shop.slice.writer(n, 0),
            vectors: [(); 2].map(|_| shop.vectors.writer(n, [[0; 2]; 16])),
            refs: [(); 2].map(|_| shop.refs.writer(n, [-1; 4])),
            lists: vec![],
        }
    }
    fn share(&self) -> Moved {
        Moved {
            kind: self.kind.rows().clone(),
            slice: self.slice.rows().clone(),
            vectors: self.vectors.each_ref().map(|v| v.rows().clone()),
            refs: self.refs.each_ref().map(|v| v.rows().clone()),
            lists: OnceLock::new(),
        }
    }
    /// Let others read the macroblocks before an index.
    pub fn open(&mut self, to: usize) {
        self.kind.open(to);
        self.slice.open(to);
        self.vectors.iter_mut().for_each(|v| v.open(to));
        self.refs.iter_mut().for_each(|v| v.open(to))
    }
    pub fn past(&self) -> Past<'_> {
        Past {
            kind: self.kind.all(),
            slice: self.slice.all(),
            vectors: self.vectors.each_ref().map(|v| v.all()),
            refs: self.refs.each_ref().map(|v| v.all()),
            lists: &self.lists,
        }
    }
}
/// Motion of a picture as later ones see it.
pub struct Moved {
    kind: Arc<Rows<u16>>,
    slice: Arc<Rows<u32>>,
    vectors: [Arc<Rows<[Vector; 16]>>; 2],
    refs: [Arc<Rows<[i8; 4]>>; 2],
    pub lists: OnceLock<Lists>,
}
impl Moved {
    pub fn past(&self) -> Past<'_> {
        Past {
            kind: self.kind.ready(),
            slice: self.slice.ready(),
            vectors: self.vectors.each_ref().map(|v| v.ready()),
            refs: self.refs.each_ref().map(|v| v.ready()),
            lists: self.lists.get().map_or(&[], |v| v),
        }
    }
}
/// Motion data for direct prediction.
pub struct Past<'a> {
    pub kind: &'a [u16],
    pub slice: &'a [u32],
    pub vectors: [&'a [[Vector; 16]]; 2],
    pub refs: [&'a [[i8; 4]]; 2],
    pub lists: &'a [[[u32; 32]; 2]],
}
/// Buffers of all pictures and working memory of all jobs.
#[derive(Default)]
pub struct Shop {
    narrow: [Shelf<u8>; 2],
    wide: [Shelf<u16>; 2],
    kind: Shelf<u16>,
    slice: Shelf<u32>,
    vectors: Shelf<[Vector; 16]>,
    refs: Shelf<[i8; 4]>,
    pub tools: Tools,
}
/// The parts of a frame that other pictures read, perhaps while it is
/// still being decoded.
pub struct Picture {
    pub samples: Planes,
    pub motion: Vec<Moved>,
    /// Macroblock rows with finished motion.
    pub rows: Arc<Progress>,
    /// Finished lines of luma samples, also in the other planes.
    pub lines: Arc<Progress>,
    /// The picture on a graphics card, if that decodes it.
    pub surface: OnceLock<Surface>,
}
/// The writing side of a frame.
pub struct Canvas {
    pub pic: Arc<Picture>,
    pub samples: Samples,
    pub motion: Vec<Motion>,
    pub grids: Vec<Grid>,
    _ends: [Finish; 2],
}
impl Canvas {
    fn allocate(sps: &Sps, shop: &Shop, n: usize) -> Samples {
        let (sx, sy) = sps.shifts();
        let chroma = if sps.format == 0 {
            0
        } else {
            (n * 256) >> (sx + sy)
        };
        let sizes = [n * 256, chroma, chroma];
        let mut k = 0;
        if sps.depth == [8, 8] {
            Samples::Narrow(sizes.map(|n| {
                k += 1;
                shop.narrow[(k > 1) as usize].writer(n, 0)
            }))
        } else {
            Samples::Wide(sizes.map(|n| {
                k += 1;
                shop.wide[(k > 1) as usize].writer(n, 0)
            }))
        }
    }
    pub fn new(sps: &Sps, shop: &Shop) -> Self {
        let n = sps.cols * sps.rows;
        let samples = Self::allocate(sps, shop, n);
        let motion: Vec<_> = (0..if sps.separate { 3 } else { 1 })
            .map(|_| Motion::new(n, shop))
            .collect();
        let pic = Picture {
            samples: samples.share(),
            motion: motion.iter().map(Motion::share).collect(),
            rows: Default::default(),
            lines: Default::default(),
            surface: Default::default(),
        };
        Self {
            _ends: [Finish(pic.rows.clone()), Finish(pic.lines.clone())],
            pic: Arc::new(pic),
            samples,
            motion,
            grids: vec![],
        }
    }
    /// Get ready for decoding.
    pub fn equip(&mut self, shop: &Shop) {
        let n = self.motion[0].kind.all().len();
        self.grids = *shop.tools.take();
        if self.grids.len() != self.motion.len() || self.grids[0].qp.len() != n {
            self.grids = self.motion.iter().map(|_| Grid::new(n)).collect()
        }
        self.grids.iter_mut().for_each(|g| g.rules.clear());
        for m in &mut self.motion {
            m.kind.from(0).fill(0);
            m.slice.from(0).fill(0)
        }
    }
    /// Finish the picture.
    pub fn close(mut self, shop: &Shop) {
        self.name();
        shop.tools.give(Box::new(std::mem::take(&mut self.grids)))
    }
    /// Tell others the reference lists, once all are known.
    pub fn name(&mut self) {
        for (m, shared) in self.motion.iter_mut().zip(&self.pic.motion) {
            let _ = shared.lists.set(m.lists.clone());
        }
    }
}
/// A frame, a complementary field pair, or a single field.
/// Field sets use 1 for the top and 2 for the bottom field.
#[derive(Clone)]
pub struct Frame {
    pub pic: Arc<Picture>,
    pub id: u32,
    pub poc: [i32; 2],
    pub number: i32,
    pub long_index: i32,
    pub short: u8,
    pub long: u8,
    pub coded: u8,
    /// Coded as two separate fields.
    pub paired: bool,
    /// Inferred for a gap in the frame numbers. It has no motion.
    pub missing: bool,
    pub damaged: bool,
}
impl Frame {
    pub fn new(pic: Arc<Picture>, id: u32) -> Self {
        Self {
            pic,
            id,
            poc: [i32::MAX; 2],
            number: 0,
            long_index: 0,
            short: 0,
            long: 0,
            coded: 0,
            paired: false,
            missing: false,
            damaged: false,
        }
    }
    pub fn order(&self) -> i32 {
        self.poc[0].min(self.poc[1])
    }
    /// Picture order count of a field or of the frame.
    pub fn side(&self, side: u8) -> i32 {
        match side {
            1 => self.poc[0],
            2 => self.poc[1],
            _ => self.order(),
        }
    }
    pub fn used(&self) -> bool {
        self.short | self.long != 0
    }
}
/// A reference list entry: index into the stored frames, or None for the
/// first field of the current frame, and the fields it covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub frame: Option<usize>,
    pub side: u8,
}

/// State for picture order counts, section 8.2.1.
#[derive(Default, Clone, Debug)]
pub struct Order {
    msb: i32,
    lsb: i32,
    offset: i32,
    number: i32,
}
impl Order {
    fn least_significant(&mut self, sps: &Sps, h: &Header) -> [i32; 2] {
        let size = 1 << sps.poc_bits;
        let mut msb = self.msb;
        if h.lsb < self.lsb && self.lsb - h.lsb >= size / 2 {
            msb = msb.wrapping_add(size)
        } else if h.lsb > self.lsb && h.lsb - self.lsb > size / 2 {
            msb = msb.wrapping_sub(size)
        }
        let base = msb.wrapping_add(h.lsb);
        let poc = [base, base.wrapping_add(h.delta_bottom)];
        if h.reference != 0 {
            self.msb = msb;
            self.lsb = h.lsb
        }
        poc
    }

    fn cyclic(sps: &Sps, h: &Header, mut count: i32) -> [i32; 2] {
        let n = sps.cycle.len() as i32;
        if n == 0 {
            count = 0
        }
        if h.reference == 0 && count > 0 {
            count -= 1
        }
        let mut v = 0i32;
        if count > 0 {
            let sum: i32 = sps.cycle.iter().fold(0, |a, &b| a.wrapping_add(b));
            v = ((count - 1) / n).wrapping_mul(sum);
            for &d in &sps.cycle[..=((count - 1) % n) as usize] {
                v = v.wrapping_add(d)
            }
        }
        if h.reference == 0 {
            v = v.wrapping_add(sps.offset_non_ref)
        }
        let top = v.wrapping_add(h.delta[0]);
        // A single bottom field only has the first difference.
        [
            top,
            top.wrapping_add(sps.offset_bottom).wrapping_add(h.delta[1]),
        ]
    }
    /// Top and bottom counts of a picture. Absent fields hold i32::MAX.
    pub fn next(&mut self, sps: &Sps, h: &Header) -> [i32; 2] {
        if h.idr {
            *self = Self::default()
        }

        let mut poc = if sps.poc_type == 0 {
            self.least_significant(sps, h)
        } else {
            if self.number > h.number {
                self.offset = self.offset.wrapping_add(1 << sps.frame_bits)
            }
            let count = self.offset.wrapping_add(h.number);
            if sps.poc_type == 2 {
                let v = count.wrapping_mul(2) - (h.reference == 0) as i32;
                [if h.idr { 0 } else { v }; 2]
            } else {
                Self::cyclic(sps, h, count)
            }
        };
        self.number = h.number;
        match h.side {
            1 => poc[1] = i32::MAX,
            2 => poc[0] = i32::MAX,
            _ => (),
        }
        poc
    }
    /// Memory management operation five restarts the counts. `top` is the
    /// top count after the reset, or zero for a bottom field.
    pub fn reset(&mut self, top: i32) {
        *self = Self {
            lsb: top,
            ..Self::default()
        }
    }
    /// Skip an inferred frame of a gap in the frame numbers.
    pub fn gap(&mut self, sps: &Sps, number: i32) -> [i32; 2] {
        if sps.poc_type == 0 {
            // Such frames have no order count. They never enter B lists.
            return [i32::MIN / 2; 2];
        }
        if self.number > number {
            self.offset = self.offset.wrapping_add(1 << sps.frame_bits)
        }
        self.number = number;
        let mut h = self.offset.wrapping_add(number).wrapping_mul(2);
        if sps.poc_type == 1 {
            let n = sps.cycle.len() as i32;
            let count = self.offset.wrapping_add(number);
            h = 0;
            if n > 0 && count > 0 {
                let sum: i32 = sps.cycle.iter().fold(0, |a, &b| a.wrapping_add(b));
                h = ((count - 1) / n).wrapping_mul(sum);
                for &d in &sps.cycle[..=((count - 1) % n) as usize] {
                    h = h.wrapping_add(d)
                }
            }
        }
        [h; 2]
    }
}

mod store;
pub use store::Store;

#[test]
fn half_range_wrap_and_non_reference_order_updates_are_asymmetric() {
    let mut sps = Sps::default();
    (sps.poc_bits, sps.poc_type) = (4, 0);
    let mut h = Header {
        side: 3,
        reference: 1,
        lsb: 8,
        ..Default::default()
    };
    let mut order = Order::default();
    assert_eq!(order.next(&sps, &h), [8, 8]);
    h.lsb = 0;
    assert_eq!(order.next(&sps, &h), [16, 16]);
    h.reference = 0;
    h.lsb = 15;
    assert_eq!(order.next(&sps, &h), [15, 15]);
    h.side = 2;
    h.lsb = 8;
    assert_eq!(order.next(&sps, &h), [i32::MAX, 24]);
}

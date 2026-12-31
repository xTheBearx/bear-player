// Decode slices with parameters that are only assumed, to find the ones that
// a stream was made with after its parameter sets were lost.
use super::*;
use crate::bits::Writer;

/// Everything about a stream that its slices do not say.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub frame_bits: usize,
    /// Zero, or two when the order of decoding is the order of display.
    pub poc_type: u32,
    pub poc_bits: usize,
    pub frame_only: bool,
    pub mbaff: bool,
    /// Size in macroblocks.
    pub cols: usize,
    pub rows: usize,
    /// Columns and rows of samples that are not shown at the right and bottom.
    pub crop: [usize; 2],
    pub refs: usize,
    pub direct8: bool,
    pub cabac: bool,
    pub bottom_delta: bool,
    pub active: [usize; 2],
    pub weighted: bool,
    pub bipred: u32,
    pub qp: i32,
    pub chroma: i32,
    pub filter: bool,
    pub constrained: bool,
    pub transform8: bool,
    /// Numbers of the picture parameter sets in use.
    pub ids: Vec<usize>,
    /// Pictures decoded ahead of their display.
    pub reorder: usize,
}
impl Default for Plan {
    fn default() -> Self {
        Self {
            frame_bits: 4,
            poc_type: 0,
            poc_bits: 4,
            frame_only: true,
            mbaff: false,
            cols: 40,
            rows: 30,
            crop: [0; 2],
            refs: 4,
            direct8: true,
            cabac: true,
            bottom_delta: false,
            active: [1; 2],
            weighted: false,
            bipred: 0,
            qp: 26,
            chroma: 0,
            filter: true,
            constrained: false,
            transform8: false,
            ids: vec![0],
            reorder: 0,
        }
    }
}
impl Plan {
    fn profile(&self) -> usize {
        // Baseline streams have no flag for the larger transform.
        let simple = !self.cabac && !self.transform8 && self.frame_only;
        let main = !self.transform8 && !simple;
        if self.transform8 {
            100
        } else if main || self.weighted || self.bipred > 0 {
            77
        } else {
            66
        }
    }

    fn sequence(&self) -> Vec<u8> {
        let profile = self.profile();
        let mut w = Writer::default();
        w.put(8, 0x67)
            .put(8, profile)
            .put(8, 0)
            .put(8, self.level());
        w.ue(0);
        if profile == 100 {
            w.ue(1).ue(0).ue(0).flag(false).flag(false);
        }
        w.ue(self.frame_bits - 4).ue(self.poc_type as usize);
        if self.poc_type == 0 {
            w.ue(self.poc_bits - 4);
        }
        w.ue(self.refs).flag(false);
        let field = !self.frame_only as usize;
        w.ue(self.cols - 1).ue((self.rows >> field) - 1);
        w.flag(self.frame_only);
        if !self.frame_only {
            w.flag(self.mbaff);
        }
        w.flag(self.direct8);

        self.crop_and_timing(&mut w, field);
        w.unit()
    }

    fn crop_and_timing(&self, w: &mut Writer, field: usize) {
        let [right, bottom] = self.crop;
        w.flag(self.crop != [0; 2]);
        if self.crop != [0; 2] {
            w.ue(0).ue(right / 2).ue(0).ue((bottom / 2) >> field);
        }
        // Usability information, which only tells the delay of the order.
        w.flag(true).put(8, 0).flag(true).flag(true);
        w.ue(0).ue(0).ue(13).ue(11);
        w.ue(self.reorder.min(self.refs)).ue(self.refs);
    }

    /// Parameter sets with these values.
    pub fn sets(&self) -> Vec<Vec<u8>> {
        let mut out = vec![self.sequence()];
        for &id in &self.ids {
            let mut w = Writer::default();
            w.put(8, 0x68).ue(id).ue(0);
            w.flag(self.cabac).flag(self.bottom_delta).ue(0);
            w.ue(self.active[0] - 1).ue(self.active[1] - 1);
            w.flag(self.weighted).put(2, self.bipred as usize);
            w.se(self.qp - 26).se(0).se(self.chroma);
            w.flag(self.filter).flag(self.constrained).flag(false);
            if self.transform8 {
                w.flag(true).flag(false).se(self.chroma);
            }
            out.push(w.unit())
        }
        out
    }
    /// The lowest level with room for the pictures.
    fn level(&self) -> usize {
        let frame = self.cols * self.rows;
        let need = frame * self.refs;
        // Largest frame and largest buffer in macroblocks.
        const LIMITS: [(usize, usize, usize); 9] = [
            (21, 792, 4752),
            (30, 1620, 8100),
            (31, 3600, 18000),
            (32, 5120, 20480),
            (40, 8192, 32768),
            (42, 8704, 34816),
            (50, 22080, 110400),
            (51, 36864, 184320),
            (60, 139264, 696320),
        ];
        let fits = LIMITS.iter().find(|l| frame <= l.1 && need <= l.2);
        fits.map_or(62, |l| l.0)
    }
    /// The same in the form that decoding needs.
    pub fn parsed(&self) -> Option<(Sps, Pps)> {
        let sets = self.sets();
        let mut data = vec![];
        unescape(sets[0].get(1..)?, &mut data);
        let sps = Sps::parse(&mut Reader::new(&data))?.1;
        unescape(sets[1].get(1..)?, &mut data);
        let pps = Pps::parse(&mut Reader::new(&data), &sps)?;
        Some((sps, pps))
    }
}
/// The start of a slice, as far as most parameters do not matter.
#[derive(Clone, Copy, Debug)]
pub struct Head {
    pub first: usize,
    pub kind: Kind,
    pub id: usize,
    pub idr: bool,
}
impl Head {
    /// Rank among intra, predicted and bipredicted slices.
    pub fn rank(&self) -> usize {
        match self.kind {
            Kind::B => 2,
            Kind::P | Kind::Sp => 1,
            _ => 0,
        }
    }
}
pub fn head(nal: &[u8]) -> Option<Head> {
    let mut data = vec![];
    unescape(nal.get(1..nal.len().min(24))?, &mut data);
    let mut r = Reader::new(&data);
    Some(Head {
        first: r.ue() as usize,
        kind: match r.ue() % 5 {
            0 => Kind::P,
            1 => Kind::B,
            2 => Kind::I,
            3 => Kind::Sp,
            _ => Kind::Si,
        },
        id: Some(r.ue() as usize).filter(|&v| v < 256)?,
        idr: nal[0] & 31 == 5,
    })
}
/// A slice without its escapes.
pub struct Piece {
    head: u8,
    data: Vec<u8>,
}
/// What decoding a slice came to.
#[derive(Clone, Copy, Debug)]
pub struct Outcome {
    /// Macroblocks decoded, and the address of the first one.
    pub done: usize,
    pub first: usize,
    /// The slice ended exactly with its data.
    pub exact: bool,
}
impl Piece {
    pub fn new(nal: &[u8]) -> Self {
        let mut data = vec![];
        unescape(&nal[1..], &mut data);
        Self { head: nal[0], data }
    }
    /// Bytes of the slice.
    pub fn len(&self) -> usize {
        self.data.len()
    }
    /// The complete header, if it is valid.
    pub fn header(&self, sps: &Sps, pps: &Pps) -> Option<Start> {
        let mut r = Reader::new(&self.data);
        let header = Header::parse(&mut r, self.head, (sps, pps), false)?;
        let place = r.pos;
        let n = place.next_multiple_of(8) - place;
        Some(Start {
            header,
            place,
            aligned: !pps.cabac || r.get(n) == (1 << n) - 1,
        })
    }
    /// The numbers in front of the header, which few parameters affect.
    pub fn numbers(&self, plan: &Plan) -> Numbers {
        let mut r = Reader::new(&self.data);
        for _ in 0..3 {
            r.ue();
        }
        let number = r.get(plan.frame_bits) as i32;
        let mut side = 3;
        if !plan.frame_only && r.flag() {
            side = 1 + r.get(1) as u8
        }
        let idr = self.head & 31 == 5;
        Numbers {
            number,
            side,
            idr: idr.then(|| r.ue()),
            reference: self.head >> 5 & 3 != 0,
            lsb: if plan.poc_type == 0 {
                r.get(plan.poc_bits) as i32
            } else {
                0
            },
        }
    }
}
#[derive(Clone, Copy)]
pub struct Numbers {
    pub number: i32,
    /// Three for a frame.
    pub side: u8,
    /// Number of the refresh.
    pub idr: Option<u32>,
    pub reference: bool,
    pub lsb: i32,
}
pub struct Start {
    pub header: Header,
    /// Where the data begins, in bits.
    pub place: usize,
    /// The padding in front of arithmetic coding is as it must be.
    pub aligned: bool,
}
/// Buffers for trials, which only decode as far as the data makes sense.
pub struct Bench {
    canvas: Canvas,
    grid: Grid,
    scratch: Scratch,
    /// Macroblocks touched by earlier trials.
    used: usize,
    room: usize,
}
impl Bench {
    /// `room` is the number of macroblocks of the largest picture.
    pub fn new(room: usize) -> Self {
        let shape = Plan {
            cols: 256,
            rows: room.div_ceil(256),
            ..Plan::default()
        };
        let (sps, _) = shape.parsed().unwrap();
        Self {
            canvas: Canvas::new(&sps, &Shop::default()),
            grid: Grid::new(sps.cols * sps.rows),
            scratch: Scratch::default(),
            used: 0,
            room: sps.cols * sps.rows,
        }
    }

    fn intra_input<'a>(
        r: Reader<'a>,
        h: &'a Header,
        sets: (&'a Sps, &'a Pps),
        refs: &'a [Vec<Ref>; 2],
    ) -> Input<'a> {
        let (sps, pps) = sets;
        Input {
            sps,
            pps,
            header: h,
            readers: [r; 3],
            lost: [false; 2],
            refs,
            groups: None,
            poc: [0; 2],
            legacy: false,
        }
    }
    /// Decode an intra slice. The height only limits it.
    pub fn run(&mut self, piece: &Piece, h: &Header, sps: &Sps, pps: &Pps) -> Outcome {
        let mut r = Reader::new(&piece.data);
        let outcome = |done, exact| Outcome {
            done,
            first: h.first,
            exact,
        };
        let total = sps.cols * sps.rows;
        let Samples::Narrow(planes) = &mut self.canvas.samples else {
            return outcome(0, false);
        };
        if total > self.room
            || !h.kind.intra()
            || Header::parse(&mut r, piece.head, (sps, pps), false).is_none()
        {
            return outcome(0, false);
        }
        let motion = &mut self.canvas.motion[0];
        motion.slice.from(0)[..self.used].fill(0);
        let refs = [vec![], vec![]];
        let input = Self::intra_input(r, h, (sps, pps), &refs);
        let dst = (planes, motion, &mut self.grid, &mut self.scratch);
        let mut s = Slice::new(&input, dst, (1, None));
        let (done, good) = s.run();
        let exact = good && s.exact();
        let first = h.first << (sps.mbaff && !h.field()) as usize;
        let rows = (first + done) / sps.cols + 2;
        self.used = (rows * sps.cols * if h.field() { 2 } else { 1 }).min(self.room);
        outcome(done, exact)
    }
    /// Samples of a plane, for pictures of this many macroblocks.
    pub fn plane(&self, i: usize, cols: usize, rows: usize) -> &[u8] {
        let Samples::Narrow(p) = &self.canvas.samples else {
            return &[];
        };
        &p[i][..cols * rows * if i == 0 { 256 } else { 64 }]
    }
}
#[test]
fn plans_survive_their_sets() {
    let plan = Plan {
        cols: 120,
        rows: 68,
        crop: [0, 8],
        transform8: true,
        qp: 23,
        chroma: -2,
        active: [3, 1],
        weighted: true,
        bipred: 2,
        poc_bits: 6,
        ..Plan::default()
    };
    let (sps, pps) = plan.parsed().unwrap();
    assert_eq!(sps.size(), (1920, 1080));
    assert_eq!((sps.frame_bits, sps.poc_bits, sps.refs), (4, 6, 4));
    assert_eq!((pps.qp, pps.chroma, pps.active), (23, [-2, -2], [3, 1]));
    assert!(pps.transform8 && pps.weighted && pps.cabac && pps.filter);
}
/// Size of the pictures of a sequence parameter set.
pub fn area(set: &[u8]) -> Option<[usize; 2]> {
    let mut sets = sets::Sets::default();
    sets.add(set)?;
    Some(sets.shape()?.0)
}

#[test]
fn recovered_sets_choose_the_lowest_profile_with_the_needed_flags() {
    for (cabac, weighted, transform8, expected) in [
        (false, false, false, 66),
        (true, false, false, 77),
        (false, true, false, 77),
        (true, true, true, 100),
    ] {
        let plan = Plan {
            cabac,
            weighted,
            transform8,
            ..Default::default()
        };
        let (sps, pps) = plan.parsed().unwrap();
        assert_eq!(sps.profile, expected);
        assert_eq!(
            (pps.cabac, pps.weighted, pps.transform8),
            (cabac, weighted, transform8)
        );
    }
}

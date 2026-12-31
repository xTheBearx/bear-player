// Sequence and picture parameter sets, H.266 7.3.2.4 and 7.3.2.5.
use super::*;
/// Smallest quadtree leaf, deepest multi-type tree and largest blocks for
/// binary and ternary splits, as powers of two.
#[derive(Default, Clone, Copy, Debug)]
pub struct Splits {
    pub min_qt: usize,
    pub depth: usize,
    pub max_bt: usize,
    pub max_tt: usize,
}
impl Splits {
    pub fn parse(r: &mut Bits, s: &Sequence) -> Option<Self> {
        let min_qt = s.min.checked_add(r.ue()?)?;
        let depth = r.ue()?;
        let mut v = Self {
            min_qt,
            depth,
            max_bt: min_qt,
            max_tt: min_qt,
        };
        if depth != 0 {
            v.max_bt = min_qt.checked_add(r.ue()?)?;
            v.max_tt = min_qt.checked_add(r.ue()?)?;
        }
        (min_qt <= s.ctb.min(6)
            && depth <= 2 * (s.ctb - s.min)
            && v.max_bt <= s.ctb
            && v.max_tt <= s.ctb.min(6))
        .then_some(v)
    }
}
/// A rectangle of tree blocks: left, top, width and height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Subpicture {
    pub area: [usize; 4],
    /// References are padded at its edges as at those of a picture.
    pub alone: bool,
    pub across: bool,
}
/// One entry of a reference picture list structure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Entry {
    /// Distance from the previous short-term entry.
    Short(i32),
    /// Low bits of the count, unless the header has them.
    Long(Option<i32>),
    Layer,
}
#[derive(Default, Clone)]
pub struct Sequence {
    pub id: usize,
    pub profile: usize,
    pub level: usize,
    pub high: bool,
    pub format: usize,
    pub ctb: usize,
    pub min: usize,
    pub resampling: bool,
    pub w: usize,
    pub h: usize,
    /// Cropping in chroma units: left, right, top and bottom.
    pub window: [usize; 4],
    pub subpictures: Vec<Subpicture>,
    pub independent: bool,
    pub has_subpictures: bool,
    pub subpicture_bits: usize,
    pub explicit_ids: bool,
    pub subpicture_ids: Vec<usize>,
    pub depth: usize,
    pub sync: bool,
    pub entries: bool,
    pub bits: usize,
    /// Length of the most significant part of picture counts, if sent.
    pub cycle: Option<usize>,
    pub extra_picture: usize,
    pub extra_slice: usize,
    pub override_splits: bool,
    pub intra: Splits,
    pub chroma: Option<Splits>,
    pub inter: Splits,
    pub max_t: usize,
    pub skip: bool,
    pub max_skip: usize,
    pub bdpcm: bool,
    pub mts: bool,
    pub mts_intra: bool,
    pub mts_inter: bool,
    pub lfnst: bool,
    pub joint: bool,
    /// Chroma quantiser for luma quantisers from -48 on.
    pub qp_tables: [Vec<i8>; 3],
    pub sao: bool,
    pub alf: bool,
    pub ccalf: bool,
    pub lmcs: bool,
    pub weight: [bool; 2],
    pub long: bool,
    pub layered: bool,
    pub idr_lists: bool,
    pub lists: [Vec<List>; 2],
    pub wrap: bool,
    pub temporal: bool,
    pub sbtmvp: bool,
    pub amvr: bool,
    pub bdof: bool,
    pub bdof_control: bool,
    pub smvd: bool,
    pub dmvr: bool,
    pub dmvr_control: bool,
    pub mmvd: bool,
    pub mmvd_whole: bool,
    pub merge: usize,
    pub sbt: bool,
    pub affine: bool,
    pub subblock_merge: usize,
    pub affine6: bool,
    pub affine_amvr: bool,
    pub prof: bool,
    pub prof_control: bool,
    pub bcw: bool,
    pub ciip: bool,
    pub gpm: bool,
    pub gpm_merge: usize,
    pub parallel: usize,
    pub isp: bool,
    pub mrl: bool,
    pub mip: bool,
    pub cclm: bool,
    /// Chroma samples lie on luma samples across and down.
    pub collocated: [bool; 2],
    pub palette: bool,
    pub act: bool,
    pub min_skip_qp: i32,
    pub ibc: bool,
    pub ibc_merge: usize,
    /// Offsets by luma level: smallest level and offset.
    pub ladf: Vec<(i32, i32)>,
    pub scaling: bool,
    pub scaling_lfnst: bool,
    pub scaling_act: bool,
    pub scaling_colour: bool,
    pub dependent: bool,
    pub hide: bool,
    pub boundaries: bool,
    /// Virtual boundaries across and down, in luma samples.
    pub boundary: Option<[Vec<usize>; 2]>,
    pub field: bool,
    pub fps: Option<f64>,
    pub signal: Option<crate::color::Signal>,
    /// Width of a pixel over its height.
    pub shape: Option<f64>,
    pub extended: bool,
    pub skip_rice: bool,
    pub rice: bool,
    pub persistent: bool,
    pub reverse_last: bool,
}
#[derive(Default, Clone, Debug, PartialEq)]
pub struct List {
    pub entries: Vec<Entry>,
    /// Low bits of long-term counts follow in the header.
    pub header: bool,
}
impl List {
    pub fn parse(r: &mut Bits, s: &Sequence, sps: bool) -> Option<Self> {
        let count = r.ue()?;
        if count > 29 {
            return None;
        }
        let mut l = Self {
            entries: Vec::with_capacity(count),
            header: s.long,
        };
        if s.long && sps && count > 0 {
            l.header = r.flag()?
        }
        for i in 0..count {
            let entry = l.read_entry(r, s, i)?;
            l.entries.push(entry)
        }
        Some(l)
    }
    fn read_entry(&self, r: &mut Bits, s: &Sequence, i: usize) -> Option<Entry> {
        let entry = if s.layered && r.flag()? {
            r.ue()?;
            Entry::Layer
        } else if !s.long || r.flag()? {
            let size = r.ue()?;
            if size >= 1 << 15 {
                return None;
            }
            let size = size as i32 + i32::from(!(i != 0 && s.weight.contains(&true)));
            Entry::Short(if size > 0 && r.flag()? { -size } else { size })
        } else if self.header {
            Entry::Long(None)
        } else {
            Entry::Long(Some(r.get(s.bits)? as i32))
        };
        Some(entry)
    }
}
/// Bits needed for `n` values.
pub fn width(n: usize) -> usize {
    n.next_power_of_two().trailing_zeros() as usize
}
fn align(r: &mut Bits) -> Option<()> {
    r.skip(r.pos.wrapping_neg() % 8)
}
/// Profile, tier and level of a sequence, H.266 7.3.3.1.
fn profile(r: &mut Bits, layers: usize) -> Option<(usize, bool, usize)> {
    let profile = r.get(7)?;
    let high = r.flag()?;
    let level = r.get(8)?;
    r.skip(2)?;
    if r.flag()? {
        r.skip(71)?;
        let more = r.get(8)?;
        r.skip(more)?
    }
    align(r)?;
    let mut count = 0;
    for _ in 1..layers {
        count += r.get(1)?
    }
    align(r)?;
    r.skip(8 * count)?;
    let count = r.get(8)?;
    r.skip(32 * count)?;
    Some((profile, high, level))
}
fn decoding_buffer(r: &mut Bits, layers: usize, all: bool) -> Option<()> {
    for _ in if all { 0 } else { layers - 1 }..layers {
        r.ue()?;
        r.ue()?;
        r.ue()?;
    }
    Some(())
}
/// Picture rate from timing parameters. The rest is only skipped.

fn buffering(r: &mut Bits, on: bool) -> Option<(bool, usize)> {
    let (mut sub, mut count) = (false, 1);
    if on {
        r.skip(1)?;
        sub = r.flag()?;
        if sub {
            r.skip(8)?
        }
        r.skip(8)?;
        if sub {
            r.skip(4)?
        }
        count = r.ue()?.checked_add(1)?;
        if count > 32 {
            return None;
        }
    }
    Some((sub, count))
}
fn buffering_layer(r: &mut Bits, count: usize, sub: bool) -> Option<()> {
    for _ in 0..count {
        for _ in 0..if sub { 4 } else { 2 } {
            r.ue()?;
        }
        r.skip(1)?
    }
    Some(())
}
fn timing(r: &mut Bits, layers: usize) -> Option<Option<f64>> {
    let units = r.get(32)?;
    let scale = r.get(32)?;
    let [nal, vcl] = [r.flag()?, r.flag()?];
    let (sub, count) = buffering(r, nal || vcl)?;
    let first = if layers > 1 && r.flag()? {
        0
    } else {
        layers - 1
    };
    let mut step = 1;
    for _ in first..layers {
        let fixed = r.flag()? || r.flag()?;
        if fixed {
            step = r.ue()?.checked_add(1)?
        } else if (nal || vcl) && count == 1 {
            r.skip(1)?
        }
        buffering_layer(r, (nal as usize + vcl as usize) * count, sub)?;
    }
    let fps = scale as f64 / (units as f64 * step as f64);
    Some((0.001..=1000.).contains(&fps).then_some(fps))
}
/// One chroma quantiser mapping table, H.266 (57).
fn qp_table(r: &mut Bits, depth: usize) -> Option<Vec<i8>> {
    let low = -6 * (depth as i32 - 8);
    let start = r.se()?.checked_add(26)?;
    let count = r.ue()?.checked_add(1)?;
    if !(low..=63).contains(&start) || count > 112 {
        return None;
    }
    let mut points = vec![(start, start)];
    let (mut from, mut to) = (start, start);
    for _ in 0..count {
        let step = r.ue()?;
        let diff = r.ue()?;
        if step > 127 || diff > 255 {
            return None;
        }
        from += step as i32 + 1;
        to += (step ^ diff) as i32;
        points.push((from, to))
    }
    if from > 63 || !(low..=63).contains(&to) {
        return None;
    }
    Some(interpolate_qp(&points, low))
}
fn interpolate_qp(points: &[(i32, i32)], low: i32) -> Vec<i8> {
    let start = points[0].0;
    let (from, to) = points[points.len() - 1];
    let mut table = vec![0; 112];
    let at = |k: i32| (k + 48) as usize;
    let mut set = |k: i32, v: i32| table[at(k)] = v as i8;
    let mut v = start;
    set(start, v);
    for k in (-48..start).rev() {
        v = (v - 1).clamp(low, 63);
        set(k, v)
    }
    for pair in points.windows(2) {
        let [(a, x), (b, y)] = [pair[0], pair[1]];
        for k in a + 1..=b {
            set(k, x + ((y - x) * (k - a) + ((b - a) >> 1)) / (b - a))
        }
    }
    v = to;
    for k in from + 1..64 {
        v = (v + 1).clamp(low, 63);
        set(k, v)
    }
    table
}
/// Positions of virtual boundaries of one direction.
pub fn boundaries(r: &mut Bits, size: usize) -> Option<Vec<usize>> {
    let count = r.ue()?;
    if count > 3 {
        return None;
    }
    let mut list = vec![];
    for _ in 0..count {
        let at = r.ue()?.checked_add(1)?.checked_mul(8)?;
        if at >= size.next_multiple_of(8) || list.last().is_some_and(|&v| at <= v) {
            return None;
        }
        list.push(at)
    }
    Some(list)
}
mod layout;
mod parameters;
mod sequence;
pub use layout::Layout;

/// Offsets of the deblocking thresholds of each component, already doubled.
#[derive(Default, Clone, Copy, Debug)]
pub struct Deblock {
    pub off: bool,
    pub beta: [i32; 3],
    pub tc: [i32; 3],
}
impl Deblock {
    /// Offsets as pairs of beta and tC. Chroma may follow luma.
    pub fn offsets(&mut self, r: &mut Bits, chroma: bool) -> Option<()> {
        for i in 0..if chroma { 3 } else { 1 } {
            let [beta, tc] = [r.se()?, r.se()?];
            if beta.abs() > 12 || tc.abs() > 12 {
                return None;
            }
            self.beta[i] = 2 * beta;
            self.tc[i] = 2 * tc
        }
        if !chroma {
            self.beta = [self.beta[0]; 3];
            self.tc = [self.tc[0]; 3]
        }
        Some(())
    }
}
/// What the picture parameter set tells about tiles and slices.
#[derive(Default, Clone, Debug)]
pub struct Partition {
    /// Explicit sizes of columns and rows. The last one repeats.
    pub cols: Vec<usize>,
    pub rows: Vec<usize>,
    pub rectangles: bool,
    pub single: bool,
    /// Top left tile, size in tiles and explicit heights in tree blocks.
    pub slices: Vec<Rectangle>,
}
#[derive(Default, Clone, Debug)]
pub struct Rectangle {
    pub tile: usize,
    pub w: usize,
    pub h: usize,
    pub heights: Vec<usize>,
}
#[derive(Default, Clone)]
pub struct Parameters {
    pub id: usize,
    pub sequence: usize,
    pub mixed: bool,
    pub w: usize,
    pub h: usize,
    pub window: Option<[usize; 4]>,
    /// Scaling window offsets in chroma units.
    pub scaling_window: Option<[i32; 4]>,
    pub output: bool,
    pub subpicture_ids: Vec<usize>,
    pub ctb: usize,
    pub partition: Option<Partition>,
    pub across_tiles: bool,
    pub across_slices: bool,
    pub init: bool,
    pub refs: [usize; 2],
    pub second_index: bool,
    pub weight: [bool; 2],
    /// Distance of the wraparound short of the picture width.
    pub wrap: Option<usize>,
    pub qp: i32,
    pub qp_delta: bool,
    pub chroma_offsets: bool,
    /// Offsets for Cb, Cr and joint residuals.
    pub offset: [i32; 3],
    pub slice_offsets: bool,
    pub offsets: Vec<[i32; 3]>,
    pub override_filter: bool,
    pub deblock: Deblock,
    pub filter_in_picture: bool,
    pub lists_in_picture: bool,
    pub sao_in_picture: bool,
    pub alf_in_picture: bool,
    pub weights_in_picture: bool,
    pub qp_in_picture: bool,
    pub picture_extension: bool,
    pub slice_extension: bool,
}
/// Sizes of tile columns or rows, H.266 (14).
pub fn spread(total: usize, explicit: &[usize]) -> Option<Vec<usize>> {
    let mut list = explicit.to_vec();
    let mut rest = total.checked_sub(explicit.iter().sum())?;
    let last = *explicit.last()?;
    while rest > 0 {
        let n = last.min(rest);
        list.push(n);
        rest -= n
    }
    Some(list)
}

#[test]
fn quantizer_interpolation_rounds_half_steps_and_respects_depth() {
    let table = interpolate_qp(&[(0, 0), (2, 3), (5, 6)], -12);
    assert_eq!(&table[48..54], &[0, 2, 3, 4, 5, 6]);
    assert_eq!(table[0], -12);
    assert_eq!(table[111], 63);
}

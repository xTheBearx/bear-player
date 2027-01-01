//! Sequence and frame headers (sections 5.5 and 5.9 of the specification).
use super::Frame;
use crate::bits::Bits;
use std::sync::Arc;
mod frame;
mod geometry;
mod parameters;
mod sequence;

pub const KEY: u8 = 0;
pub const INTER: u8 = 1;
pub const INTRA_ONLY: u8 = 2;
pub const SWITCH: u8 = 3;
pub const LAST: usize = 1;
pub const GOLDEN: usize = 4;
pub const BWDREF: usize = 5;
pub const ALTREF2: usize = 6;
pub const ALTREF: usize = 7;
/// Value of `Header::filter` when every block chooses its own.
pub const SWITCHABLE: u8 = 4;
/// Loop restoration types.
pub const NONE: u8 = 0;
pub const WIENER: u8 = 1;
pub const SELF_GUIDED: u8 = 2;
pub const SWITCHABLE_LR: u8 = 3;
/// Segment features.
pub const SEG_Q: usize = 0;
pub const SEG_LF: usize = 1;
pub const SEG_REF: usize = 5;
pub const SEG_SKIP: usize = 6;
pub const SEG_GLOBALMV: usize = 7;
const PREC: i32 = 16;

pub type Refs = [Option<Arc<Frame>>; 8];

#[derive(Clone, Default, PartialEq)]
pub struct Sequence {
    pub profile: usize,
    pub still: bool,
    pub reduced: bool,
    pub equal_interval: bool,
    /// Lengths of buffer delay, removal time and presentation time.
    pub model: Option<[usize; 3]>,
    /// Layers of every operating point and whether it has decoder model data.
    pub points: Vec<(usize, bool)>,
    pub size_bits: [usize; 2],
    pub width: usize,
    pub height: usize,
    /// Lengths of the frame id difference and the frame id.
    pub ids: Option<[usize; 2]>,
    pub sb128: bool,
    pub filter_intra: bool,
    pub intra_edge: bool,
    pub interintra: bool,
    pub masked: bool,
    pub warped: bool,
    pub dual_filter: bool,
    pub order_bits: usize,
    pub jnt_comp: bool,
    pub ref_mvs: bool,
    /// Forced values, or 2 when each frame chooses.
    pub screen: usize,
    pub integer_mv: usize,
    pub superres: bool,
    pub cdef: bool,
    pub restoration: bool,
    pub depth: usize,
    pub mono: bool,
    /// Primaries, transfer and matrix.
    pub color: Option<[u8; 3]>,
    pub full: bool,
    pub sx: usize,
    pub sy: usize,
    pub separate_uv: bool,
    pub grain: bool,
}

/// Film grain parameters.
#[derive(Clone, Default)]
pub struct Grain {
    pub apply: bool,
    pub seed: u32,
    /// Scaling points of Y, Cb and Cr.
    pub points: [Vec<[u8; 2]>; 3],
    pub from_luma: bool,
    pub scaling_shift: u32,
    pub lag: usize,
    pub coeffs: [[i8; 25]; 3],
    pub coeff_shift: u32,
    pub scale_shift: u32,
    /// Chroma multiplier, luma multiplier and offset.
    pub mult: [[i32; 3]; 2],
    pub overlap: bool,
    pub clip: bool,
}

#[derive(Clone, Default)]
pub struct Header {
    pub show_existing: Option<usize>,
    pub kind: u8,
    pub intra: bool,
    pub show: bool,
    pub showable: bool,
    pub resilient: bool,
    pub disable_cdf_update: bool,
    pub screen: bool,
    pub integer_mv: bool,
    /// The same as it was sent.
    pub integer_sent: bool,
    pub id: usize,
    pub order: usize,
    pub primary: Option<usize>,
    pub refresh: usize,
    pub intrabc: bool,
    pub ref_idx: [usize; 7],
    /// Order hint every reference slot must have, when the stream says so.
    pub expected: Option<[usize; 8]>,
    /// Order hints of the references, indexed by reference name.
    pub hints: [usize; 8],
    /// Set for references that follow this frame in display order.
    pub sign_bias: [bool; 8],
    /// Coded width before super resolution.
    pub width: usize,
    pub upscaled: usize,
    pub height: usize,
    pub denom: usize,
    pub render: [usize; 2],
    pub mi_cols: usize,
    pub mi_rows: usize,
    pub high_precision: bool,
    pub filter: u8,
    pub motion_switchable: bool,
    pub ref_mvs: bool,
    pub frame_end_update: bool,
    pub tile_cols: Vec<usize>,
    pub tile_rows: Vec<usize>,
    pub tile_bits: usize,
    /// The tiles have equal sizes.
    pub tile_even: bool,
    pub context_tile: usize,
    pub tile_size_bytes: usize,
    pub q: usize,
    /// DC and AC offsets of every plane.
    pub delta_q: [[i32; 2]; 3],
    pub qm: Option<[usize; 3]>,
    pub seg_enabled: bool,
    pub seg_update_map: bool,
    pub seg_temporal: bool,
    /// The features are new.
    pub seg_data: bool,
    pub seg: [[Option<i16>; 8]; 8],
    pub seg_pre_skip: bool,
    pub last_segment: usize,
    pub delta_q_res: Option<usize>,
    pub delta_lf_res: Option<usize>,
    pub delta_lf_multi: bool,
    pub lossless: [bool; 8],
    pub all_coded_lossless: bool,
    pub lf_level: [usize; 4],
    pub lf_sharp: usize,
    pub lf_delta: bool,
    /// The changes of the level are new.
    pub lf_update: bool,
    pub lf_ref: [i8; 8],
    pub lf_mode: [i8; 2],
    pub cdef: bool,
    pub cdef_damping: i32,
    pub cdef_bits: usize,
    /// Primary and secondary strengths of luma and chroma.
    pub cdef_strength: [[[i32; 2]; 2]; 8],
    pub lr_type: [u8; 3],
    /// Base 2 logarithm of the restoration unit size.
    pub lr_shift: [usize; 3],
    pub tx_select: bool,
    pub reference_select: bool,
    pub skip_mode: Option<[usize; 2]>,
    pub warped: bool,
    pub reduced_tx: bool,
    /// Global motion type and parameters.
    pub gm: [(u8, [i32; 6]); 8],
    pub grain: Grain,
}
/// Largest width and height accepted, to bound the memory damaged headers can
/// ask for.
pub const MAX_SIZE: usize = 8192;
pub const IDENTITY: [i32; 6] = [0, 0, 1 << PREC, 0, 0, 1 << PREC];
const LF_REF: [i8; 8] = [1, 0, 0, 0, -1, 0, -1, -1];

/// Signed number of n bits.
fn su(b: &mut Bits, n: usize) -> Option<i32> {
    let v = b.get(n)? as i32;
    Some(v - ((v >> (n - 1)) << n))
}
/// Number below n coded with a nearly uniform length.
fn ns(b: &mut Bits, n: usize) -> Option<usize> {
    let w = n.checked_ilog2()? as usize + 1;
    let m = (1 << w) - n;
    let v = b.get(w - 1)?;
    Some(if v < m { v } else { (v << 1) - m + b.get(1)? })
}
fn log2(size: usize, target: usize) -> usize {
    (0..).find(|k| size << k >= target).unwrap()
}
fn delta_q(b: &mut Bits) -> Option<i32> {
    if b.flag()? { su(b, 7) } else { Some(0) }
}
pub fn inverse_recenter(r: i32, v: i32) -> i32 {
    if v > 2 * r {
        v
    } else if v & 1 != 0 {
        r - ((v + 1) >> 1)
    } else {
        r + (v >> 1)
    }
}
fn subexp(b: &mut Bits, n: i32, r: i32) -> Option<i32> {
    let (mut i, mut mk) = (0, 0);
    let v = loop {
        let bits = if i > 0 { 2 + i } else { 3 };
        let a = 1 << bits;
        if n <= mk + 3 * a {
            break ns(b, (n - mk) as usize)? as i32 + mk;
        }
        if !b.flag()? {
            break b.get(bits)? as i32 + mk;
        }
        i += 1;
        mk += a;
    };
    Some(if r << 1 <= n {
        inverse_recenter(r, v)
    } else {
        n - 1 - inverse_recenter(n - 1 - r, v)
    })
}

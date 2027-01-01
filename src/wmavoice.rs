// Experimental WMA Voice ten- and sixteen-pole noise, fixed and adaptive speech frames.
// The numerical estimates and their derivation live in tests/voice_calibration.py.
use crate::{Media, binary::LIMIT, binary::le, binary::short, bits::Bits};
use std::{
    f64::consts::PI,
    io::{Cursor, Read, Seek, SeekFrom},
};
include!("generated/wmavoice_tables.rs");
include!("generated/wmavoice_residual.rs");

include!("generated/wmavoice_adaptive.rs");

#[path = "wmavoice_post.rs"]
mod post;

mod excitation;
mod packet;
mod pulse;
#[cfg(test)]
mod tests;
use pulse::{Window, windows};
const ADAPTIVE: u64 = 1 << 27;
const HISTORY: usize = 424;

struct Group {
    adaptive: Box<[u64]>,
    start: usize,
    frames: [u64; 3],
    keep: usize,
}

// One packed frame stores a 34-bit spectral index, a speech bit and
// either two 14-bit position/gain pairs or an 8-bit noise level.
// In residual mode frame 0 stores a joint index, and frame 2 the anchor.
const RESIDUAL: u64 = 1 << 63;
const SPEECH: u64 = 1 << 28;
#[derive(Copy, Clone, PartialEq, Eq)]
enum Kind {
    Noise,
    Fixed,
    Adaptive,
}

impl Kind {
    fn of(frame: u64) -> Self {
        if frame & SPEECH != 0 {
            Self::Fixed
        } else if frame & ADAPTIVE != 0 {
            Self::Adaptive
        } else {
            Self::Noise
        }
    }
}

enum Issue {
    Short,
    Invalid,
}
fn block_count(mode: usize) -> usize {
    match mode {
        2..=4 => 2,
        5..=7 => 4,
        _ => 2 << ((mode - 8) / 3),
    }
}

#[derive(Clone)]
struct Synth {
    post: Option<post::Post>,
    previous: [f64; 16],
    history: [f64; 16],
    frame_counter: u32,
    order: usize,
    second: bool,
    gains: [f64; 6],
    excitation: [f64; HISTORY],
    last_pitch: usize,
}

fn angles(code: u64, alternate: bool, order: usize) -> [f64; 16] {
    let wide = order == 16;
    std::array::from_fn(|i| {
        if i >= order {
            return 0.;
        }
        if wide {
            let rows = [
                code >> 26,
                256 + (code >> 20 & 63),
                320 + (code >> 13 & 127),
                448 + (code >> 7 & 63),
                512 + (code & 127),
            ];
            rows.iter().map(|&r| WIDE[r as usize][i]).sum::<f64>()
                + if alternate { OFFSET[i] } else { 0. }
        } else {
            let rows = [
                code >> 16,
                256 + (code >> 10 & 63),
                320 + (code >> 5 & 31),
                352 + (code & 31),
            ];
            rows.iter().map(|&r| BOOK[r as usize][i]).sum::<f64>()
                + if alternate { SHIFT[i] } else { 0. }
        }
    })
}

fn stabilize(mut vector: [f64; 16], order: usize) -> [f64; 16] {
    let mut floor = PI * 0.0015;
    for (i, x) in vector[..order].iter_mut().enumerate() {
        *x = x
            .max(floor)
            .min(PI * (0.9985 - (order - 1 - i) as f64 / 80.));
        floor = *x + PI / 80.;
    }
    vector
}

// A five-bit selector chooses the interpolation weights. The three
// subindices supply additive corrections for both intermediate frames.
impl Synth {
    fn residual(&self, code: usize, k: usize) -> (f64, f64) {
        let bank = if self.second { 32 } else { 0 };
        if self.order == 16 {
            let rows = [
                code & 127,
                128 + (code >> 7 & 127),
                256 + (code >> 14 & 127),
            ];
            (
                rows.iter().map(|&r| RESIDUAL16[r][k]).sum::<f64>(),
                RESIDUAL16[384 + bank + (code >> 21)][k],
            )
        } else {
            let rows = [code & 63, 64 + (code >> 6 & 63), 128 + (code >> 12 & 127)];
            (
                rows.iter().map(|&r| RESIDUAL10[r][k]).sum::<f64>(),
                RESIDUAL10[256 + bank + (code >> 19)][k],
            )
        }
    }
    fn filters(&self, g: &Group, alternate: bool) -> [[f64; 16]; 3] {
        let order = self.order;
        let previous = &self.previous;
        if g.frames[0] & RESIDUAL == 0 {
            return g
                .frames
                .map(|f| stabilize(angles(f >> 29, alternate, order), order));
        }
        // Interpolate from the stabilized previous frame toward the raw anchor.
        let anchor = angles(g.frames[2] >> 29, alternate, order);
        let code = ((g.frames[0] & !RESIDUAL) >> 29) as usize;
        let mut result = [[0.; 16]; 3];
        result[2] = anchor;
        for (j, vector) in result[..2].iter_mut().enumerate() {
            for i in 0..order {
                let k = j * order + i;
                let (delta, weight) = self.residual(code, k);
                vector[i] = anchor[i] + weight * (previous[i] - anchor[i]) + delta;
            }
        }
        result.map(|v| stabilize(v, order))
    }
}

fn multiply_pair(p: &mut [f64], c: f64) {
    for k in (1..p.len()).rev() {
        p[k] += c * p[k - 1] + if k >= 2 { p[k - 2] } else { 0. };
    }
}

fn predictor(previous: &[f64; 16], current: &[f64; 16], order: usize, t: f64) -> [f64; 16] {
    // Pair conjugate roots of the symmetric and antisymmetric polynomials.
    let mut polys = [[0.; 18]; 2];
    for (side, p) in polys.iter_mut().enumerate() {
        p[0] = 1.;
        p[1] = if side == 0 { 1. } else { -1. };
        for j in (side..order).step_by(2) {
            let c = -2. * (previous[j] * (1. - t) + current[j] * t).cos();
            multiply_pair(&mut p[..order + 2], c);
        }
    }
    std::array::from_fn(|i| (polys[0][i + 1] + polys[1][i + 1]) * 0.5)
}

fn previous_pitch(last: usize, pitch: usize) -> usize {
    if last.abs_diff(pitch) * 20 <= last + pitch {
        last
    } else {
        pitch
    }
}

impl Synth {
    fn filter_block(&mut self, a: &[f64], samples: &mut [f64]) -> Option<()> {
        for sample in samples {
            let mut x = *sample;
            for (&c, &y) in a.iter().zip(&self.history) {
                x -= c * y
            }
            if !x.is_finite() || x.abs() > 1e6 {
                return None;
            }
            self.history.rotate_right(1);
            self.history[0] = x;
            *sample = x;
        }
        Some(())
    }
    fn synthesize(
        &mut self,
        frame: u64,
        current: [f64; 16],
        blocks: usize,
        pitch: usize,
    ) -> Option<[f64; 160]> {
        let size = 160 / blocks;
        let mut voiced = [0.; 160];
        voiced.copy_from_slice(&self.excitation[HISTORY - 160..]);
        for (block, samples) in voiced.chunks_exact_mut(size).enumerate() {
            let t = (block as f64 + 0.5) / blocks as f64;
            let a = predictor(&self.previous, &current, self.order, t);
            self.filter_block(&a[..self.order], samples)?;
        }
        if let Some(post) = &mut self.post {
            #[cfg(feature = "wma-trace")]
            crate::wma_trace::record("voice-postfilter");
            for (half, samples) in voiced.as_chunks_mut::<80>().0.iter_mut().enumerate() {
                let a = predictor(
                    &self.previous,
                    &current,
                    self.order,
                    (half + 1) as f64 * 0.5,
                );
                post.apply(&a[..self.order], samples, Kind::of(frame), pitch);
            }
        }
        Some(voiced)
    }
    fn render(
        &mut self,
        g: &Group,
        alternate: bool,
        mut out: Option<&mut crate::surround::Pcm>,
    ) -> Option<()> {
        let vectors = self.filters(g, alternate);
        let mut adaptive = g.adaptive.iter();
        for (j, &frame) in g.frames.iter().enumerate() {
            let current = vectors[j];
            let (blocks, pitch) = self.excitation_frame(frame, &mut adaptive)?;
            let voiced = self.synthesize(frame, current, blocks, pitch)?;
            for (n, &x) in voiced.iter().enumerate() {
                if !x.is_finite() {
                    return None;
                }
                if j * 160 + n < g.keep
                    && let Some(dst) = out.as_mut()
                {
                    dst.push([x.clamp(-1., 1.) as f32; 2]);
                }
            }
            self.previous = current;
        }
        Some(())
    }
}

pub(crate) struct Track {
    groups: Vec<Group>,
    rate: u32,
    alternate: bool,
    count: usize,
    checkpoints: Vec<Synth>,
    tail: Option<(usize, Synth)>,
}
mod playback;
pub(crate) fn decode(m: &mut Media, fmt: &[u8], audio: &[u8]) -> Option<()> {
    let mut t = Track::new(fmt, audio.len() as u64, &mut Cursor::new(audio), 0)?;
    if t.count > LIMIT / 8 {
        return None;
    }
    t.range(m, 0, t.groups.len())
}

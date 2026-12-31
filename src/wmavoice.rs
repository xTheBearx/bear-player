// Experimental WMA Voice ten- and sixteen-pole noise, fixed and adaptive speech frames.
// The numerical estimates and their derivation live in tests/voice_calibration.py.
use crate::{LIMIT, Media, bits::Bits, le, short};
use std::{
    f64::consts::PI,
    io::{Cursor, Read, Seek, SeekFrom},
};
include!("generated/wmavoice_tables.rs");
include!("generated/wmavoice_residual.rs");

include!("generated/wmavoice_adaptive.rs");

#[path = "wmavoice_post.rs"]
mod post;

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
fn filters(
    g: &Group,
    previous: &[f64; 16],
    order: usize,
    alternate: bool,
    second: bool,
) -> [[f64; 16]; 3] {
    if g.frames[0] & RESIDUAL == 0 {
        return g
            .frames
            .map(|f| stabilize(angles(f >> 29, alternate, order), order));
    }
    // Interpolate from the stabilized previous frame toward the raw anchor.
    let anchor = angles(g.frames[2] >> 29, alternate, order);
    let code = ((g.frames[0] & !RESIDUAL) >> 29) as usize;
    let bank = if second { 32 } else { 0 };
    let mut result = [[0.; 16]; 3];
    result[2] = anchor;
    for (j, vector) in result[..2].iter_mut().enumerate() {
        for i in 0..order {
            let k = j * order + i;
            let (delta, weight) = if order == 16 {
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
            };
            vector[i] = anchor[i] + weight * (previous[i] - anchor[i]) + delta;
        }
    }
    result.map(|v| stabilize(v, order))
}

fn predictor(previous: &[f64; 16], current: &[f64; 16], order: usize, t: f64) -> [f64; 16] {
    // Pair conjugate roots of the symmetric and antisymmetric polynomials.
    let mut polys = [[0.; 18]; 2];
    for (side, p) in polys.iter_mut().enumerate() {
        p[0] = 1.;
        p[1] = if side == 0 { 1. } else { -1. };
        for j in (side..order).step_by(2) {
            let c = -2. * (previous[j] * (1. - t) + current[j] * t).cos();
            for k in (1..order + 2).rev() {
                p[k] += c * p[k - 1] + if k >= 2 { p[k - 2] } else { 0. };
            }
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
    fn adaptive_block(
        &mut self,
        mode: usize,
        packed: u64,
        size: usize,
        block: usize,
        window: Option<&Window>,
    ) -> [f64; 80] {
        let pitch = (packed >> 52) as usize;
        let gain = ((packed >> 45) & 127) as usize;
        let lag = pitch / 4;
        let phase = pitch % 4;
        // Within a block a short lag repeats the unscaled prediction.
        let mut work = [0.; HISTORY + 80];
        work[..HISTORY].copy_from_slice(&self.excitation);
        if mode < 8 {
            // Small pitch changes use an eighth-sample ramp across the frame.
            // Larger jumps start directly at the new pitch.
            let prev = previous_pitch(self.last_pitch, pitch);
            let slope = (pitch as i32 - prev as i32) * 65536 / 160;
            for n in 0..size {
                let step = (block * size + n) as i32 * slope;
                let ticks = (prev as i32 * 8 + ((step + 4095) >> 13)) as usize;
                let phase = ticks % 8;
                let src = HISTORY + n - ticks / 8 - usize::from(phase > 4);
                work[HISTORY + n] = ASYMMETRIC[phase]
                    .iter()
                    .zip(&work[src - 8..=src + 8])
                    .map(|(a, b)| a * b)
                    .sum();
            }
            if (block + 1) * size == 160 {
                self.last_pitch = pitch;
            }
        } else {
            self.last_pitch = lag;
            for i in HISTORY..HISTORY + size {
                let src = i - lag;
                work[i] = if phase == 0 {
                    work[src]
                } else {
                    PHASE[(phase - 1) * 16..phase * 16]
                        .iter()
                        .zip(&work[src - 8..src + 8])
                        .map(|(a, b)| a * b)
                        .sum()
                };
            }
        }
        let mut signal = [0.; 80];
        for i in 0..size {
            signal[i] = work[HISTORY + i] * PITCH_GAIN[gain]
        }
        let level = PULSE_GAIN[gain]
            * self
                .gains
                .iter()
                .zip(GAIN_WEIGHTS)
                .map(|(a, b)| a * b)
                .sum::<f64>()
                .exp();
        let slots = size / 20;
        self.gains.rotate_right(slots);
        self.gains[..slots].fill(GAIN_HISTORY[gain]);
        if let Some(w) = window {
            for (x, pulse) in signal.iter_mut().zip(w.pulses) {
                *x += level * pulse;
            }
            return signal;
        }
        let doubles = [0, 2, 5][(mode + 1) % 3];
        let bits = (size / 5).ilog2();
        let mask = (1 << bits) - 1;
        let mut data = packed;
        for track in (0..5).rev() {
            let second = if track < doubles {
                let v = (data & mask) as usize;
                data >>= bits;
                Some(v * 5 + track)
            } else {
                None
            };
            let first = (data & mask) as usize * 5 + track;
            data >>= bits;
            let pulse = if data & 1 == 1 { level } else { -level };
            data >>= 1;
            signal[first] += pulse;
            if let Some(pos) = second {
                signal[pos] += if first < pos { -pulse } else { pulse }
            }
        }
        signal
    }

    fn excitation_frame(
        &mut self,
        frame: u64,
        adaptive: &mut std::slice::Iter<'_, u64>,
    ) -> Option<(usize, usize)> {
        // The phase advances on every coded frame, including speech
        // and frames outside the final retained sample interval.
        let x = self.frame_counter;
        self.frame_counter = (x + 1) % 65535;
        let noise_start = ((x * 49995 / (6 + 5 * (x % 9))) & 0xffff) as usize % 840;
        let mode = (frame & 255) as usize;
        let use_pitch = frame & SPEECH == 0 && frame & ADAPTIVE != 0;
        let blocks = if use_pitch {
            block_count(mode)
        } else if frame & SPEECH != 0 {
            2
        } else {
            1
        };
        #[cfg(feature = "wma-trace")]
        crate::wma_trace::record(if use_pitch {
            "voice-adaptive"
        } else if frame & SPEECH != 0 {
            "voice-fixed"
        } else {
            "voice-noise"
        });
        let window = if use_pitch && mode == 2 {
            let data = *adaptive.next()?;
            Some((data >> 54, windows(data, self.last_pitch)?))
        } else {
            None
        };
        let size = 160 / blocks;
        // The adaptive codebook must retain the original excitation.
        // Gather the entire frame before enhancing either half, since
        // a candidate pitch can be shorter than the analysis window.
        let mut pitch = 0;
        if use_pitch && self.post.is_some() {
            // Type 2 packs both pulse windows with the lag, so its
            // entry has already been consumed above.
            pitch = if let Some((lag, _)) = &window {
                *lag as usize
            } else {
                let first = (*adaptive.as_slice().first()? >> 52) as usize;
                if mode >= 8 { first / 4 } else { first }
            };
            if mode < 8 {
                // The first block uses the interpolated lag at its centre.
                let prev = previous_pitch(self.last_pitch, pitch);
                pitch = (pitch + (2 * blocks - 1) * prev + blocks) / (2 * blocks);
            }
        }
        for block in 0..blocks {
            let prediction = if let Some((pitch, w)) = &window {
                let data = (pitch << 52) | ((w[block].gain as u64) << 45);
                Some(self.adaptive_block(mode, data, size, block, Some(&w[block])))
            } else if use_pitch {
                Some(self.adaptive_block(mode, *adaptive.next()?, size, block, None))
            } else {
                self.last_pitch = 0;
                self.gains.fill(0.);
                None
            };
            self.excitation.copy_within(size.., 0);
            let pair = (frame >> (14 * (1 - block.min(1)))) as usize;
            let offset = (pair >> 6) & 255;

            for n in 0..size {
                let x = if let Some(signal) = &prediction {
                    signal[n]
                } else if blocks == 2 {
                    FIXED[offset + n] * SCALE[pair & 63]
                } else {
                    COMFORT[noise_start + n] * GAIN[(frame & 255) as usize]
                };
                self.excitation[HISTORY - size + n] = x;
            }
        }

        Some((blocks, pitch))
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
        for block in 0..blocks {
            let t = (block as f64 + 0.5) / blocks as f64;
            let a = predictor(&self.previous, &current, self.order, t);

            for n in 0..size {
                let mut x = voiced[block * size + n];
                for (&c, &y) in a[..self.order].iter().zip(&self.history) {
                    x -= c * y
                }
                if !x.is_finite() || x.abs() > 1e6 {
                    return None;
                }
                self.history.rotate_right(1);
                self.history[0] = x;
                voiced[block * size + n] = x;
            }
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
                post.apply(
                    &a[..self.order],
                    samples,
                    frame & SPEECH != 0,
                    blocks == 1,
                    pitch,
                );
            }
        }

        Some(voiced)
    }
    fn render(
        &mut self,
        g: &Group,
        alternate: bool,
        mut out: Option<&mut crate::Pcm>,
    ) -> Option<()> {
        let vectors = filters(g, &self.previous, self.order, alternate, self.second);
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
impl Track {
    pub(crate) fn new(
        fmt: &[u8],
        bytes: u64,
        r: &mut (impl Read + Seek),
        base: u64,
    ) -> Option<Self> {
        let rate = le(fmt, 4)? as u32;
        let stride = short(fmt, 12)?;
        // The Windows encoder also stores a format serial and preset
        // metadata here. Only the synthesis fields below select tools.
        let flags = le(fmt, 36)?;
        if short(fmt, 0)? != 10
            || short(fmt, 2)? != 1
            || short(fmt, 16)? != 46
            || fmt.len() < 64
            || !(8000..=22050).contains(&rate)
            || stride < 4
            || !bytes.is_multiple_of(stride as u64)
            || (flags >> 2) & 15 > 11
        {
            return None;
        }
        r.seek(SeekFrom::Start(base)).ok()?;
        let wide = flags & 4096 != 0;
        let order = if wide { 16 } else { 10 };

        let (groups, count) = packet::groups(r, fmt, bytes, stride, wide, rate as usize)?;
        let initial = Synth {
            post: post::Post::new(flags, rate as usize),
            previous: std::array::from_fn(|i| PI * (i + 1) as f64 / (order + 1) as f64),
            order,
            second: flags & 8192 != 0,
            history: [0.; 16],
            frame_counter: 0,
            gains: [0.; 6],
            excitation: [0.; HISTORY],
            last_pitch: 0,
        };
        Some(Self {
            groups,
            rate,
            alternate: flags & 16384 != 0,
            count,
            checkpoints: vec![initial],
            tail: None,
        })
    }
    pub(crate) fn count(&self) -> usize {
        self.count
    }
    pub(crate) fn load(&mut self, m: &mut Media, n: usize) -> Option<()> {
        if n >= self.count {
            return None;
        }
        let first = self.groups.partition_point(|g| g.start <= n) - 1;
        self.range(m, first, (first + 16).min(self.groups.len()))
    }
    fn range(&mut self, m: &mut Media, first: usize, end: usize) -> Option<()> {
        let slot = (first / 64).min(self.checkpoints.len() - 1);
        let (start, mut state) = self
            .tail
            .as_ref()
            .filter(|(p, _)| (slot * 64..=first).contains(p))
            .cloned()
            .unwrap_or_else(|| (slot * 64, self.checkpoints[slot].clone()));
        m.samples.clear();
        m.origin = self.groups[first].start;
        m.rate = self.rate;
        for i in start..end {
            if i % 64 == 0 {
                crate::index::active()?
            }
            state.render(
                &self.groups[i],
                self.alternate,
                (i >= first).then_some(&mut m.samples),
            )?;
            if i + 1 == self.checkpoints.len() * 64 {
                self.checkpoints.push(state.clone())
            }
        }
        self.tail = Some((end, state));
        Some(())
    }
}
pub(crate) fn decode(m: &mut Media, fmt: &[u8], audio: &[u8]) -> Option<()> {
    let mut t = Track::new(fmt, audio.len() as u64, &mut Cursor::new(audio), 0)?;
    if t.count > LIMIT / 8 {
        return None;
    }
    t.range(m, 0, t.groups.len())
}

// Experimental WMA Voice ten- and sixteen-pole noise, fixed and adaptive speech frames.
// The numerical estimates and their derivation live in tests/voice_calibration.py.
use crate::{LIMIT, Media, bits::Bits, le, short};
use std::{
    f64::consts::PI,
    io::{Cursor, Read, Seek, SeekFrom},
};
include!("wmavoice_tables.rs");
include!("wmavoice_residual.rs");

include!("wmavoice_adaptive.rs");

#[path = "wmavoice_post.rs"]
mod post;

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

fn parse(
    bits: &mut Bits,
    start: usize,
    wide: bool,
    residual: bool,
    codes: &[Option<usize>; 22],
    rate: usize,
) -> Result<Group, Issue> {
    let mut read = |n| bits.get(n).ok_or(Issue::Short);
    if read(1)? != 1 {
        #[cfg(feature = "wma-trace")]
        crate::wma_trace::record("voice-music");
        return Err(Issue::Invalid);
    }
    let keep = if read(1)? == 1 { read(12)? } else { 480 };
    if !(1..=480).contains(&keep) {
        return Err(Issue::Invalid);
    }
    let mut frames = [0; 3];
    if residual {
        let high = if wide { read(10)? as u64 } else { 0 };
        frames[2] = ((high << 24) | read(24)? as u64) << 29;
        frames[0] = RESIDUAL | ((read(if wide { 26 } else { 24 })? as u64) << 29);
    }
    let mut adaptive = Vec::new();
    for f in &mut frames {
        if !residual {
            let high = if wide { read(10)? as u64 } else { 0 };
            *f = ((high << 24) | read(24)? as u64) << 29;
        }
        // Seven escape pairs terminate the code themselves. The next
        // bit belongs to the payload even when that last pair was 11.
        let mut code = 0;
        for _ in 0..7 {
            let pair = read(2)?;
            code += pair;
            if pair != 3 {
                break;
            }
        }
        let payload = match codes[code].ok_or(Issue::Invalid)? {
            0 => read(8)? as u64,
            1 => SPEECH | read(28)? as u64,
            2 => {
                let min = rate * 25 / 10000;
                let range = (rate * 185 + 5000) / 10000 - min;
                let idx = read((range - 1).ilog2() as usize + 1)?;
                if idx >= range {
                    return Err(Issue::Invalid);
                }
                // The two extra position bits in an extended window
                // replace two bits of the first block's pulse field.
                adaptive
                    .push(((min + idx) as u64) << 54 | (read(27)? as u64) << 27 | read(27)? as u64);
                ADAPTIVE | 2
            }
            mode @ 3..=16 => {
                let blocks = block_count(mode);
                let doubles = [0, 2, 5][(mode + 1) % 3];
                let positions = 5 - blocks.ilog2() as usize;
                let min = rate * 25 / 10000;
                let max = (rate * 185 + 5000) / 10000;
                let range = max - min;
                let low = range * 25 / 64;
                let high = range * 44 / 64;
                let limit = max + high + low * 2 - 4 * min;
                let delta = (range >> 7) << 5;
                let frame_lag = if mode < 8 {
                    let value = read((range - 1).ilog2() as usize + 1)?;
                    if value >= range {
                        return Err(Issue::Invalid);
                    }
                    Some(min + value)
                } else {
                    None
                };
                let mut last = 0;
                for block in 0..blocks {
                    let lag = if let Some(lag) = frame_lag {
                        lag
                    } else {
                        let pitch = if block == 0 {
                            read((limit - 1).ilog2() as usize + 1)?
                        } else {
                            last + read((delta - 1).ilog2() as usize + 1)? - delta / 2
                        };
                        last = pitch.clamp(delta / 2, limit - delta / 2);
                        let t1 = (low - min) * 4;
                        let t2 = t1 + (high - low) * 2;
                        if pitch < t1 {
                            4 * min + pitch
                        } else if pitch < t2 {
                            4 * low + 2 * (pitch - t1)
                        } else {
                            4 * (high + pitch - t2).min(max - 1)
                        }
                    };
                    // Pack up to 45 pulse bits, 7 gain bits and a quarter-sample lag.
                    let mut packed = 0u64;
                    for i in 0..5 {
                        let n = 1 + positions * (1 + usize::from(i < doubles));
                        packed = (packed << n) | read(n)? as u64;
                    }
                    adaptive.push(packed | (read(7)? as u64) << 45 | (lag as u64) << 52);
                }
                ADAPTIVE | mode as u64
            }
            _ => return Err(Issue::Invalid),
        };
        *f |= payload;
    }
    Ok(Group {
        adaptive: adaptive.into_boxed_slice(),
        start,
        frames,
        keep,
    })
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

fn offset(index: usize) -> i32 {
    let v = index as i32;
    match index {
        0..=13 => 2 * v - 11,
        14 => 18,
        15 => 17,
        16..=30 => v + 3,
        _ => 2 * v - 27,
    }
}

// Rotate the search through the unmasked positions. A negative start
// wraps within the first pitch interval before scanning later intervals.
fn extra_position(base: i32, pitch: i32, width: usize, span: i32, index: usize) -> Option<usize> {
    let mut start = base - (1 << (width - 1));
    let end = if start < 0 {
        while start < 0 {
            start += pitch
        }
        pitch.min(80)
    } else {
        80
    };
    let start = start.min(end);
    (start..end)
        .chain(0..start)
        .chain(end..80)
        .filter(|&x| x < base || (x - base) % pitch >= span)
        .nth(index)
        .map(|x| x as usize)
}

struct Window {
    pulses: [f64; 80],
    gain: usize,
}
fn windows(packed: u64, last: usize) -> Option<[Window; 2]> {
    let pitch = (packed >> 54) as usize;
    let prev = previous_pitch(last, pitch);
    let periods = [
        ((3 * prev + pitch + 2) / 4) as i32,
        ((prev + 3 * pitch + 2) / 4) as i32,
    ];
    let bytes = packed.to_be_bytes();
    let mut bits = Bits::new(&bytes);
    bits.pos = 10;
    let mut idx = bits.get(6)?;
    let extended = idx >= 54;
    if extended {
        idx = 54 + (idx - 54) * 4 + bits.get(2)?;
    }
    let mut center = offset(idx);
    if center < 0 && center + periods[0] >= 80 {
        center += periods[0]
    }
    let first = center < 80;
    let (tracks, field, half) = if periods.iter().all(|&p| p > 32) {
        (3, 4, 12)
    } else {
        (4, 3, 8)
    };
    let mut out = std::array::from_fn(|_| Window {
        pulses: [0.; 80],
        gain: 0,
    });
    let mut extra = 0;
    for (j, w) in out.iter_mut().enumerate() {
        let period = periods[j];
        let mut base = center - half;
        let mut data = bits.get(if extended && j == 0 { 10 } else { 12 })?;
        if center < 80 {
            let sign = 1 << (field - 1);
            for track in (0..tracks).rev() {
                let mut pos = base + (track + tracks * (data & (sign - 1))) as i32;
                while pos < 80 {
                    if pos >= 0 {
                        w.pulses[pos as usize] += if data & sign == 0 { 1. } else { -1. }
                    }
                    pos += period;
                }
                data >>= field;
            }
        } else {
            let pair = (data >> 1) & 255;
            let d = (1..=4).find(|&d| pair < d * (80 - d))?;
            let pos = pair - (d - 1) * (81 - d);
            let value = if data & 512 == 0 { 1. } else { -1. };
            w.pulses[pos] += value;
            w.pulses[pos + 2 * d - 1] += if data & 1 == 0 { value } else { -value };
        }
        let width = if first { 5 - 2 * j } else { 4 };
        let index = bits.get(width)?;
        let value = if bits.get(1)? == 0 { 1. } else { -1. };
        w.gain = bits.get(7)?;
        extra = if center >= 80 {
            index
        } else {
            if j == 1 && first {
                base = extra as i32 - 80;
                while base < 0 {
                    base += periods[0]
                }
            }
            extra_position(base, period, width, half * 2, index)?
        };
        for pos in (extra..80).step_by(period as usize) {
            w.pulses[pos] += value;
        }
        if j == 0 {
            center -= 80;
            if first {
                while center < 0 {
                    center += period
                }
                if center < 80 {
                    center -= periods[1]
                }
            } else {
                while center >= 2 * period - 1 {
                    center -= period
                }
            }
        }
    }
    Some(out)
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

    fn render(
        &mut self,
        g: &Group,
        alternate: bool,
        mut out: Option<&mut Vec<[f32; 2]>>,
    ) -> Option<()> {
        let vectors = filters(g, &self.previous, self.order, alternate, self.second);
        let mut adaptive = g.adaptive.iter();
        for (j, &frame) in g.frames.iter().enumerate() {
            // The phase advances on every coded frame, including speech
            // and frames outside the final retained sample interval.
            let x = self.frame_counter;
            self.frame_counter = (x + 1) % 65535;
            let noise_start = ((x * 49995 / (6 + 5 * (x % 9))) & 0xffff) as usize % 840;
            let current = vectors[j];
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
            let mut source = [0.; HISTORY + 160];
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
                source[..HISTORY].copy_from_slice(&self.excitation);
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
            let mut voiced = [0.; 160];
            voiced.copy_from_slice(&self.excitation[HISTORY - 160..]);
            if pitch > 0 {
                let change = self.previous[..self.order]
                    .iter()
                    .zip(current)
                    .map(|(p, c)| (p - c) * (p - c))
                    .sum::<f64>()
                    / self.order as f64;
                // Keep some pitch reinforcement across rapid spectral
                // transitions. The lag search still requires a positive match.
                let mix = (1. - 5. * change.sqrt()).max(0.4);
                source[HISTORY..].copy_from_slice(&voiced);
                let radius = if (3..=7).contains(&mode) { 9 } else { 3 };
                post::enhance_pitch(&source, pitch, radius, mix, &mut voiced);
            }
            for block in 0..blocks {
                let t = (block as f64 + 0.5) / blocks as f64;
                let a = predictor(&self.previous, &current, self.order, t);
                let mut samples = [0.; 160];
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
                    samples[n] = x;
                }
                if let Some(post) = &mut self.post {
                    #[cfg(feature = "wma-trace")]
                    crate::wma_trace::record("voice-postfilter");
                    post.apply(&a[..self.order], &mut samples[..size], frame & SPEECH != 0);
                }
                for (n, &x) in samples[..size].iter().enumerate() {
                    if !x.is_finite() {
                        return None;
                    }
                    if j * 160 + block * size + n < g.keep
                        && let Some(dst) = out.as_mut()
                    {
                        dst.push([x.clamp(-1., 1.) as f32; 2])
                    }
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
            || bytes % stride as u64 != 0
            || (flags >> 2) & 15 > 11
        {
            return None;
        }
        let mut types = Bits::new(&fmt[40..]);
        // Frame types are assigned consecutive slots within each VLC group.
        let mut codes = [None; 22];
        let mut next = [0usize; 8];
        for i in 0..17 {
            let group = types.get(3)?;
            let slot = next.get_mut(group)?;
            if *slot >= 3 || group * 3 + *slot >= codes.len() {
                return None;
            }
            codes[group * 3 + *slot] = Some(i);
            *slot += 1;
        }
        r.seek(SeekFrom::Start(base)).ok()?;
        let mut packet = vec![0; stride];
        let width = (stride * 8 - 1).ilog2() as usize + 1;
        let mut groups = Vec::new();
        let mut count = 0usize;
        let wide = flags & 4096 != 0;
        let order = if wide { 16 } else { 10 };
        // Includes three eight-block frames, spectral indices and optional duration.
        let mut pending = [0u8; 160];
        let mut block_count = 0;
        let mut used = 0;
        let mut pending_mode = false;
        for _ in 0..bytes / stride as u64 {
            crate::index::active()?;
            r.read_exact(&mut packet).ok()?;
            let mut b = Bits::new(&packet);
            b.get(4)?;
            let residual = b.get(1)? != 0;
            let mut starts = 0;
            loop {
                let n = b.get(6)?;
                starts += n;
                if n < 63 {
                    break;
                }
            }
            let carry = b.get(width)?;
            if (carry == 0) != (used == 0)
                || used + carry > pending.len() * 8
                || starts > stride * 8 / 80 + 1
            {
                return None;
            }
            if used > 0 {
                for _ in 0..carry {
                    pending[used / 8] |= (b.get(1)? as u8) << (7 - used % 8);
                    used += 1;
                }
                let mut joined = Bits {
                    data: &pending,
                    pos: 0,
                    end: used,
                };
                let g = match parse(
                    &mut joined,
                    count,
                    wide,
                    pending_mode,
                    &codes,
                    rate as usize,
                ) {
                    Ok(g) => g,
                    Err(Issue::Short) if starts == 0 && b.pos == b.end => continue,
                    Err(_) => return None,
                };
                if joined.pos + 1 == used && joined.get(1)? != 0 {
                    return None;
                }
                if joined.pos != used {
                    return None;
                }
                count = count.checked_add(g.keep)?;
                block_count += g.adaptive.len();
                if block_count > 16_000_000 {
                    return None;
                }
                groups.push(g);
                used = 0;
                pending.fill(0);
            }
            if groups.len() + starts > 4_000_000 {
                return None;
            }
            for i in 0..starts {
                let left = b.end - b.pos;
                let mut trial = b.clone();
                let g = match parse(&mut trial, count, wide, residual, &codes, rate as usize) {
                    Ok(g) => g,
                    Err(Issue::Short) if i + 1 == starts && (1..1280).contains(&left) => {
                        for k in 0..left {
                            pending[k / 8] |= (b.get(1)? as u8) << (7 - k % 8)
                        }
                        used = left;
                        pending_mode = residual;
                        break;
                    }
                    Err(_) => return None,
                };
                b = trial;
                // Independently encoded superframes have a zero separator.
                // A carry count already identifies the next start position.
                if i + 1 < starts && b.get(1)? != 0 {
                    return None;
                }
                count = count.checked_add(g.keep)?;
                block_count += g.adaptive.len();
                if block_count > 16_000_000 {
                    return None;
                }
                groups.push(g);
            }
        }
        if used != 0 || count == 0 {
            return None;
        }
        let initial = Synth {
            post: post::Post::new(flags),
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

#[cfg(test)]
mod tests {
    use super::*;
    fn bytes(s: &str) -> Vec<u8> {
        s.as_bytes()
            .chunks_exact(8)
            .map(|b| b.iter().fold(0u8, |acc, &x| 2 * acc + (x - b'0')))
            .collect()
    }
    fn format(stride: u16) -> Vec<u8> {
        let mut f = vec![0; 64];
        f[0] = 10;
        f[2] = 1;
        f[4..8].copy_from_slice(&8000u32.to_le_bytes());
        f[12..14].copy_from_slice(&stride.to_le_bytes());
        f[14] = 16;
        f[16] = 46;
        let table = (0..17)
            .map(|i| format!("{:03b}", i / 3))
            .collect::<String>();
        f[40..47].copy_from_slice(&bytes(&format!("{table}00000")));
        f
    }
    fn packet(seq: u8, starts: u8, carry: u8, s: &str) -> Vec<u8> {
        bytes(&format!("{seq:04b}0{starts:06b}{carry:07b}{s:0<110}"))
    }
    #[test]
    fn noise_phase_advances_through_speech_and_wraps() {
        let g = format!("10{}", "0".repeat(102));
        let data = packet(0, 1, 0, &g);
        let mut fmt = format(16);
        fmt[36..40].copy_from_slice(&0x031980a7u32.to_le_bytes());
        let track = Track::new(&fmt, 16, &mut Cursor::new(&data), 0).unwrap();
        let mut state = track.checkpoints[0].clone();
        state.frame_counter = 65533;
        let mut group = track.groups.into_iter().next().unwrap();
        group.frames = [SPEECH, SPEECH, 100];
        state.render(&group, false, None).unwrap();
        assert_eq!(state.frame_counter, 1);
        assert_eq!(state.excitation[HISTORY - 160], COMFORT[0] * GAIN[100]);
        fmt[36] = 0x31; // reserved denoise strength 12
        assert!(Track::new(&fmt, 16, &mut Cursor::new(data), 0).is_none());
    }

    #[test]
    fn split_trim_and_continuation() {
        let g = format!(
            "11{:012b}{}",
            345,
            format!("{:024b}00{:08b}", 234, 100).repeat(3)
        );
        let h = format!("10{}", "0".repeat(102));
        let a = packet(0, 1, 0, &g[..110]);
        let b = packet(1, 1, 6, &format!("{}{h}", &g[110..]));
        let mut m = Media::default();
        assert!(decode(&mut m, &format(16), &a).is_none());
        assert!(decode(&mut m, &format(16), &b).is_none());
        decode(&mut m, &format(16), &[a, b].concat()).unwrap();
        assert_eq!(m.samples.len(), 825);
        let mut other = Media::default();
        let joined = bytes(&format!("0000000001000000000{g}0{h}"));
        decode(&mut other, &format(30), &joined).unwrap();
        assert_eq!(m.samples, other.samples);
    }
    #[test]
    fn wide_group_spans_three_packets() {
        let mut g = format!("11{:012b}", 417);
        for (index, gain) in [(0x355555555u64, 64), (0x123456789, 87), (0x3b4567890, 134)] {
            g.push_str(&format!("{index:034b}00{gain:08b}"));
        }
        // 10-byte packets have 62 usable bits after the header.
        let mut packets = Vec::new();
        for (i, part) in [&g[..62], &g[62..124], &g[124..]].iter().enumerate() {
            let starts = usize::from(i == 0);
            let carry = if i == 0 { 0 } else { part.len() };
            packets.extend(bytes(&format!(
                "{i:04b}0{starts:06b}{carry:07b}{part:0<62}"
            )));
        }
        let mut fmt = format(10);
        fmt[37] = 0x50;
        let mut split = Media::default();
        assert!(decode(&mut split, &fmt, &packets[..20]).is_none());
        decode(&mut split, &fmt, &packets).unwrap();
        fmt[12] = 21;
        let mut full = Media::default();
        let joined = bytes(&format!("0000000000100000000{g}000"));
        decode(&mut full, &fmt, &joined).unwrap();
        assert_eq!(full.samples.len(), 417);
        assert_eq!(split.samples, full.samples);
    }
    #[test]
    fn longest_noise_code_split_inside_gain() {
        let mut fmt = format(24);
        fmt[37] = 16;
        // Assign the terminal fourteen-bit code to comfort noise.
        let table = (0..17)
            .map(|i| {
                format!(
                    "{:03b}",
                    match i {
                        0 => 7,
                        _ => i / 3,
                    }
                )
            })
            .collect::<String>();
        fmt[40..47].copy_from_slice(&bytes(&format!("{table}00000")));
        let g = format!(
            "11{:012b}{}",
            480,
            format!("{:034b}11111111111111{:08b}", 1, 87).repeat(3)
        );
        assert_eq!(g.len(), 182);
        let mut m = Media::default();
        // 19 bits for the packet header and 173 available payload bits.
        let mut data = bytes(&format!("0000000000100000000{}", &g[..173]));
        data.extend(bytes(&format!("0001000000000001001{:0<173}", &g[173..])));
        decode(&mut m, &fmt, &data).unwrap();
        assert_eq!(m.samples.len(), 480);
        data[8] ^= 16; // Corrupt the first escape pair.
        assert!(decode(&mut m, &fmt, &data).is_none());
    }
    #[test]
    fn postfilter_seek_restores_noise_and_speech_history() {
        let mut fmt = format(23);
        fmt[36..40].copy_from_slice(&0x4edu32.to_le_bytes());
        let mut data = Vec::new();
        for i in 0..132 {
            let noise = format!("{:024b}00{:08b}", 0x123456, 92);
            let speech = format!(
                "{:024b}01{:08b}{:06b}{:08b}{:06b}",
                0x555555,
                i,
                31,
                255 - i,
                35
            );
            let g = format!("10{speech}{noise}{speech}");
            data.extend(bytes(&format!("{:04b}000000100000000{g:0<165}", i % 16)));
        }
        let mut full = Media::default();
        decode(&mut full, &fmt, &data).unwrap();
        let mut track = Track::new(&fmt, data.len() as u64, &mut Cursor::new(&data), 0).unwrap();
        let mut m = Media::default();
        for pos in [129, 64, 0, 16, 63, 128, 65] {
            track.load(&mut m, pos * 480).unwrap();
            assert_eq!(m.origin, pos * 480);
            assert_eq!(
                m.samples,
                full.samples[m.origin..m.origin + m.samples.len()]
            );
        }
        fmt[36] &= !1;
        decode(&mut m, &fmt, &data).unwrap();
        assert_ne!(m.samples, full.samples);
    }

    #[test]
    fn fixed_speech_split_and_gain_extremes() {
        let mut g = String::from("10");
        for gain in [0, 1, 63] {
            g.push_str(&format!(
                "{:024b}01{:08b}{gain:06b}{:08b}{gain:06b}",
                0x555555, 0, 255
            ));
        }
        let first = packet(0, 1, 0, &g[..110]);
        let last = packet(1, 0, 54, &g[110..]);
        let mut m = Media::default();
        assert!(decode(&mut m, &format(16), &first).is_none());
        decode(&mut m, &format(16), &[first, last].concat()).unwrap();
        assert_eq!(m.samples.len(), 480);
        assert!(m.samples[..320].iter().all(|x| *x == [0., 0.]));
        assert!(m.samples[320..].iter().any(|x| x[0].abs() > 0.01));
        let mut complete = Media::default();
        let data = bytes(&format!("0000000000100000000{g}0"));
        decode(&mut complete, &format(23), &data).unwrap();
        assert_eq!(m.samples, complete.samples);
    }
    #[test]
    fn residual_header_survives_mode_change_across_split() {
        let speech = format!("01{:08b}{:06b}{:08b}{:06b}", 120, 37, 34, 16);
        let group = format!("10{:048b}{}", 0x222222aabbccu64, speech.repeat(3));
        let independent = format!("10{}", "0".repeat(102));
        let mut first = packet(0, 1, 0, &group[..110]);
        first[0] |= 8;
        let continuation = packet(1, 0, 30, &group[110..]);
        let next = packet(2, 1, 0, &independent);
        let mut split = Media::default();
        assert!(decode(&mut split, &format(16), &first).is_none());
        decode(
            &mut split,
            &format(16),
            &[first, continuation, next].concat(),
        )
        .unwrap();
        let mut full = Media::default();
        let a = bytes(&format!("0000100000100000000{group}0"));
        let b = bytes(&format!("0001000000100000000{independent:0<141}"));
        decode(&mut full, &format(20), &[a, b].concat()).unwrap();
        assert_eq!(full.samples.len(), 960);
        assert_eq!(full.samples, split.samples);
    }
    #[test]
    fn adaptive_pulses_split_across_multiple_packets() {
        // Type 16 has eight blocks with ten pulses each. Use a fractional
        // starting lag and two pulses sharing each position.
        let mut frame = format!("{:024b}111111111101", 0x555555);
        for j in 0..8 {
            frame.push_str(if j == 0 { "01010001" } else { "10000" });
            frame.push_str(&"10000".repeat(5));
            frame.push_str("0101000");
        }
        let g = format!("10{}", frame.repeat(3));
        let mut packets = Vec::new();
        for (i, chunk) in g.as_bytes().chunks(110).enumerate() {
            let part = std::str::from_utf8(chunk).unwrap();
            packets.extend(packet(
                i as u8,
                u8::from(i == 0),
                if i == 0 { 0 } else { chunk.len() as u8 },
                part,
            ));
        }
        let mut split = Media::default();
        assert!(decode(&mut split, &format(16), &packets[..packets.len() - 16]).is_none());
        decode(&mut split, &format(16), &packets).unwrap();
        let mut full = Media::default();
        let contiguous = bytes(&format!("0000000000100000000000{g:0<1130}"));
        decode(&mut full, &format(144), &contiguous).unwrap();
        assert_eq!(full.samples.len(), 480);
        assert_eq!(split.samples, full.samples);
        assert!(split.samples.iter().any(|x| x[0].abs() > 0.001));
    }
    #[test]
    fn asymmetric_pitch_limits_and_truncation() {
        // 11.025 kHz has 177 usable codes in an eight-bit pitch field.
        let mut fmt = format(64);
        fmt[4..8].copy_from_slice(&11025u32.to_le_bytes());
        let frame = |pitch: u8| format!("{:024b}1100{pitch:08b}{}", 0x555555, "0".repeat(80));
        let packet = |pitch: u8| {
            bytes(&format!(
                "0000000000100000000010{:0<490}",
                frame(pitch).repeat(3)
            ))
        };
        let mut m = Media::default();
        for pitch in [0, 176] {
            decode(&mut m, &fmt, &packet(pitch)).unwrap();
            assert_eq!(m.samples.len(), 480);
            assert!(m.samples.iter().all(|s| s[0].is_finite()));
        }
        for pitch in [177, 255] {
            assert!(decode(&mut m, &fmt, &packet(pitch)).is_none())
        }
        fmt[12] = 43;
        assert!(decode(&mut m, &fmt, &packet(0)[..43]).is_none());
    }
    #[test]
    fn window_tracks_and_boundaries() {
        assert_eq!(
            [offset(0), offset(14), offset(15), offset(93)],
            [-11, 18, 17, 159]
        );
        // At pitch 100 and center 13, the second extra pulse is
        // determined by the first block's choice of position zero.
        let pair = windows((100 << 54) | (12 << 48), 0).unwrap();
        for (block, expected) in pair.iter().zip([[0, 1, 2, 3], [16, 21, 22, 23]]) {
            let active: Vec<_> = block
                .pulses
                .iter()
                .enumerate()
                .filter_map(|(i, v)| (*v != 0.).then_some(i))
                .collect();
            assert_eq!(active, expected);
        }
        // An extra pulse cannot be placed beyond the available positions.
        assert!(windows((20 << 54) | (12 << 48) | (31 << 31), 0).is_none());
        // Extended offset 93 puts the first block outside the window.
        let pair = windows((100 << 54) | (255 << 46), 0).unwrap();
        assert_eq!(&pair[0].pulses[..2], &[2., 1.]);
    }
    #[test]
    fn reject_other_modes() {
        let mut m = Media::default();
        let data = packet(0, 1, 0, "10");
        let music = packet(0, 1, 0, "00");
        assert!(decode(&mut m, &format(16), &music).is_none());
        let invalid = packet(0, 1, 0, &format!("10{}111111111111", "0".repeat(24)));
        assert!(decode(&mut m, &format(16), &invalid).is_none());
        // Five escapes followed by 10 select slot 17, unassigned in
        // the default table. It must not be indexed as frame type 17.
        let hole = packet(0, 1, 0, &format!("10{}111111111110", "0".repeat(24)));
        assert!(decode(&mut m, &format(16), &hole).is_none());
        decode(&mut m, &format(16), &data).unwrap();
        let reference = m.samples.clone();
        for metadata in [8, 128] {
            let mut f = format(16);
            f[37] = metadata;
            decode(&mut m, &f, &data).unwrap();
            assert_eq!(m.samples, reference);
        }
        for (i, v) in [(36, 48), (40, 32), (40, 252)] {
            let mut f = format(16);
            f[i] = v;
            assert!(decode(&mut m, &f, &data).is_none());
        }
        decode(&mut m, &format(16), &data).unwrap();
    }
}

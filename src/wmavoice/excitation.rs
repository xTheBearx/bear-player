//! Reconstruct one WMA Voice excitation frame before filtering either half.
use super::*;

type Samples = [f64; HISTORY + 80];
type Pair = (u64, [Window; 2]);

struct Frame {
    kind: Kind,
    mode: usize,
    blocks: usize,
    window: Option<Pair>,
}

impl Frame {
    fn read(frame: u64, last: usize, adaptive: &mut std::slice::Iter<'_, u64>) -> Option<Self> {
        let mode = (frame & 255) as usize;
        let kind = Kind::of(frame);
        let blocks = match kind {
            Kind::Noise => 1,
            Kind::Fixed => 2,
            Kind::Adaptive => block_count(mode),
        };
        #[cfg(feature = "wma-trace")]
        crate::wma_trace::record(match kind {
            Kind::Noise => "voice-noise",
            Kind::Fixed => "voice-fixed",
            Kind::Adaptive => "voice-adaptive",
        });
        let window = if kind == Kind::Adaptive && mode == 2 {
            let data = *adaptive.next()?;
            Some((data >> 54, windows(data, last)?))
        } else {
            None
        };
        Some(Self {
            kind,
            mode,
            blocks,
            window,
        })
    }

    fn post_pitch(&self, last: usize, adaptive: &[u64]) -> Option<usize> {
        let window = &self.window;
        let mode = self.mode;
        let blocks = self.blocks;
        // Type 2 packs both pulse windows with the lag, so its
        // entry has already been consumed above.
        let mut pitch = if let Some((lag, _)) = window {
            *lag as usize
        } else {
            let first = (*adaptive.first()? >> 52) as usize;
            if mode >= 8 { first / 4 } else { first }
        };
        if mode < 8 {
            // The first block uses the interpolated lag at its centre.
            let prev = previous_pitch(last, pitch);
            pitch = (pitch + (2 * blocks - 1) * prev + blocks) / (2 * blocks);
        }
        Some(pitch)
    }
    fn pulse_tracks(&self, signal: &mut [f64; 80], packed: u64, level: f64) {
        let mode = self.mode;
        let size = 160 / self.blocks;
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
    }
}

impl Synth {
    fn ramp(&mut self, work: &mut Samples, pitch: usize, size: usize, block: usize) {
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
    }

    fn repeat(&mut self, work: &mut Samples, pitch: usize, size: usize) {
        let lag = pitch / 4;
        let phase = pitch % 4;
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

    fn pulse_level(&mut self, gain: usize, size: usize) -> f64 {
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
        level
    }
    fn predict(&mut self, frame: &Frame, pitch: usize, size: usize, block: usize) -> Samples {
        // Within a block a short lag repeats the unscaled prediction.
        let mut work = [0.; HISTORY + 80];
        work[..HISTORY].copy_from_slice(&self.excitation);
        if frame.mode < 8 {
            self.ramp(&mut work, pitch, size, block);
        } else {
            self.repeat(&mut work, pitch, size);
        }
        work
    }
    fn adaptive_block(
        &mut self,
        frame: &Frame,
        packed: u64,
        block: usize,
        window: Option<&Window>,
    ) -> [f64; 80] {
        let pitch = (packed >> 52) as usize;
        let gain = ((packed >> 45) & 127) as usize;
        let size = 160 / frame.blocks;
        let work = self.predict(frame, pitch, size, block);
        let mut signal = [0.; 80];
        for i in 0..size {
            signal[i] = work[HISTORY + i] * PITCH_GAIN[gain]
        }
        let level = self.pulse_level(gain, size);
        if let Some(w) = window {
            for (x, pulse) in signal.iter_mut().zip(w.pulses) {
                *x += level * pulse;
            }
        } else {
            frame.pulse_tracks(&mut signal, packed, level);
        }
        signal
    }

    fn noise_start(&mut self) -> usize {
        // The phase advances on every coded frame, including speech
        // and frames outside the final retained sample interval.
        let x = self.frame_counter;
        self.frame_counter = (x + 1) % 65535;
        ((x * 49995 / (6 + 5 * (x % 9))) & 0xffff) as usize % 840
    }

    fn unpitched(&mut self, frame: u64, block: usize, noise_start: usize, kind: Kind) {
        self.last_pitch = 0;
        self.gains.fill(0.);
        let size = if kind == Kind::Fixed { 80 } else { 160 };
        self.excitation.copy_within(size.., 0);
        let dest = &mut self.excitation[HISTORY - size..];
        let pair = (frame >> (14 * (1 - block))) as usize;
        let offset = (pair >> 6) & 255;
        for (n, x) in dest.iter_mut().enumerate() {
            *x = if kind == Kind::Fixed {
                FIXED[offset + n] * SCALE[pair & 63]
            } else {
                COMFORT[noise_start + n] * GAIN[(frame & 255) as usize]
            }
        }
    }
    fn pitched(
        &mut self,
        frame: &Frame,
        block: usize,
        adaptive: &mut std::slice::Iter<'_, u64>,
    ) -> Option<()> {
        let signal = if let Some((pitch, w)) = &frame.window {
            let data = (pitch << 52) | ((w[block].gain as u64) << 45);
            self.adaptive_block(frame, data, block, Some(&w[block]))
        } else {
            self.adaptive_block(frame, *adaptive.next()?, block, None)
        };
        let size = 160 / frame.blocks;
        self.excitation.copy_within(size.., 0);
        self.excitation[HISTORY - size..].copy_from_slice(&signal[..size]);
        Some(())
    }
    pub(super) fn excitation_frame(
        &mut self,
        frame: u64,
        adaptive: &mut std::slice::Iter<'_, u64>,
    ) -> Option<(usize, usize)> {
        let noise_start = self.noise_start();
        let plan = Frame::read(frame, self.last_pitch, adaptive)?;
        // A candidate pitch may be shorter than the analysis window.
        // Retain the original excitation through both half-frames.
        let pitch = if plan.kind == Kind::Adaptive && self.post.is_some() {
            plan.post_pitch(self.last_pitch, adaptive.as_slice())?
        } else {
            0
        };
        for block in 0..plan.blocks {
            if plan.kind == Kind::Adaptive {
                self.pitched(&plan, block, adaptive)?;
            } else {
                self.unpitched(frame, block, noise_start, plan.kind);
            }
        }
        Some((plan.blocks, pitch))
    }
}

#[test]
fn post_pitch_interpolates_only_low_modes_and_uses_type_two_window() {
    let packed = [100u64 << 52; 2];
    let low = Frame::read(ADAPTIVE | 3, 96, &mut packed.iter()).unwrap();
    assert_eq!(low.post_pitch(96, &packed), Some(97));
    let high = Frame::read(ADAPTIVE | 8, 96, &mut packed.iter()).unwrap();
    assert_eq!(high.post_pitch(96, &packed), Some(25));
    let pair = [100u64 << 54];
    let mut iter = pair.iter();
    let two = Frame::read(ADAPTIVE | 2, 96, &mut iter).unwrap();
    assert_eq!(iter.len(), 0);
    assert_eq!(two.post_pitch(96, &[]), Some(97));
}

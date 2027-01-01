//! WMA Lossless prediction state at reset boundaries.
use super::state::{Channel, CrossFilter, Filter, FixedFilter, State, seed_width};
use crate::bits::Bits;

impl CrossFilter {
    fn seeds(b: &mut Bits, weights: &mut [Vec<i16>], channels: usize, width: usize) -> Option<()> {
        for (ch, row) in weights.iter_mut().enumerate() {
            // Previous sample times are newest first, but within
            // each time the channels are written left to right.
            for group in row[ch..].chunks_exact_mut(channels) {
                for weight in group.iter_mut().rev() {
                    *weight = b.get(width)? as i16;
                }
            }
        }
        // Coefficients for the current sample follow the complete
        // history matrix, in lower triangular channel order.
        for (ch, row) in weights.iter_mut().enumerate() {
            for weight in row[..ch].iter_mut().rev() {
                *weight = b.get(width)? as i16;
            }
        }
        Some(())
    }

    fn read(b: &mut Bits, channels: usize) -> Option<Self> {
        let order = 2 * (1 + b.get(4)?) * channels;
        let shift = b.get(4)?;
        let mut weights: Vec<_> = (0..channels).map(|ch| vec![0; order + ch]).collect();
        if b.flag()? {
            let width = seed_width(b, shift)?;
            Self::seeds(b, &mut weights, channels, width)?;
        }

        Some(Self {
            shift,
            weights,
            history: Default::default(),
        })
    }
}
impl Channel {
    fn read(b: &mut Bits, seeded: bool) -> Option<Self> {
        let count = 1 + b.get(3)?;
        let mut stages = Vec::with_capacity(count);
        for _ in 0..count {
            let order = 8 * (1 + b.get(7)?);
            if !(8..=256).contains(&order) {
                return None;
            }
            stages.push(Filter {
                weights: vec![0; order],
                ..Filter::default()
            });
        }
        for stage in &mut stages {
            stage.shift = b.get(4)?;
        }
        if seeded {
            for stage in &mut stages {
                stage.read_weights(b)?;
            }
        }

        Some(Self {
            stages,
            accumulator: 0,
        })
    }
}

impl State {
    fn filters(&mut self, b: &mut Bits, channels: usize) -> Option<()> {
        let fixed = b.flag()?;
        self.joint = b.flag()?;
        if self.joint && channels != 2 {
            return None;
        }
        let cross = b.flag()?;
        self.fixed = if fixed {
            Some(FixedFilter::read(b, channels)?)
        } else {
            None
        };

        self.cross = if cross {
            Some(CrossFilter::read(b, channels)?)
        } else {
            None
        };
        Some(())
    }

    pub(super) fn reset(&mut self, b: &mut Bits, channels: usize) -> Option<()> {
        if b.flag()? {
            #[cfg(feature = "wma-trace")]
            crate::wma_trace::record("lossless-arithmetic");
            return None;
        } // arithmetic coding
        self.filters(b, channels)?;
        let seeded = b.flag()?;
        // Filter orders precede the shifts within each channel.
        self.channels.clear();

        for _ in 0..channels {
            self.channels.push(Channel::read(b, seeded)?);
        }
        self.decay = b.get(3)?;
        self.factor = 1 + b.get(8)? as i64;

        Some(())
    }
}

//! Video object layer geometry, matrices and coding tools.
use super::*;

impl Stream {
    /// The description of a video object layer.
    pub(super) fn layer(&mut self, b: &mut Bits) -> Option<()> {
        b.skip(1)?;
        self.kind = b.get(8)?;
        if self.tools.studio || matches!(self.kind, 14 | 15) {
            self.tools.studio = true;
            return Some(());
        }
        let version = if b.flag()? {
            let v = b.get(4)?;
            b.skip(3)?;
            v
        } else {
            1
        };

        self.control_parameters(b)?;
        self.layer_clock(b, version)?;
        if self.tools.shape == 2 {
            return Some(());
        }
        self.dimensions(b)?;
        self.sprite_parameters(b, version)?;
        self.quantization(b)?;
        self.coding_tools(b, version)
    }
    fn control_parameters(&mut self, b: &mut Bits) -> Option<()> {
        self.aspect = match b.get(4)? {
            15 => (b.get(8)?, b.get(8)?),
            i => ASPECTS.get(i).copied().unwrap_or((1, 1)),
        };
        self.tools.control = b.flag()?;
        if self.tools.control {
            b.skip(2)?;
            self.low_delay = b.flag()?;
            if b.flag()? {
                b.skip(79)?
            }
        } else if self.pictures == 0 {
            self.low_delay = matches!(self.kind, 1 | 17)
        }

        Some(())
    }
    fn layer_clock(&mut self, b: &mut Bits, version: usize) -> Option<()> {
        self.tools.shape = b.get(2)?;
        if self.tools.shape == 3 && version != 1 {
            b.skip(4)?
        }
        b.skip(1)?;
        self.rate[0] = b.get(16)? as i64;
        if self.rate[0] == 0 {
            return None;
        }
        self.clock_bits = (self.rate[0] as u32 - 1).checked_ilog2().unwrap_or(0) as usize + 1;
        b.skip(1)?;
        self.rate[1] = if b.flag()? {
            b.get(self.clock_bits)? as i64
        } else {
            1
        };
        self.field_time = 0;

        Some(())
    }
    fn dimensions(&mut self, b: &mut Bits) -> Option<()> {
        if self.tools.shape == 0 {
            b.skip(1)?;
            let w = b.get(13)?;
            b.skip(1)?;
            let h = b.get(13)?;
            b.skip(1)?;
            if w > 0 && h > 0 && !(self.ready && &self.tag == b"MP4S") {
                self.size = [w, h];
                self.ready = true
            }
        }
        self.interlaced = b.flag()?;
        b.skip(1)?;

        Some(())
    }
    fn sprite_parameters(&mut self, b: &mut Bits, version: usize) -> Option<()> {
        self.tools.sprite = b.get(if version == 1 { 1 } else { 2 })?;
        if matches!(self.tools.sprite, 1 | 2) {
            if self.tools.sprite == 1 {
                b.skip(56)?
            }
            self.tools.points = b.get(6)?;
            if self.tools.points > 3 {
                self.tools.points = 0;
                return None;
            }
            self.tools.accuracy = b.get(2)? as u32;
            b.skip(if self.tools.sprite == 1 { 2 } else { 1 })?;
        }

        Some(())
    }
    fn quantization(&mut self, b: &mut Bits) -> Option<()> {
        self.quant_bits = 5;
        if b.flag()? {
            let n = b.get(4)?;
            b.skip(4)?;
            if (3..=9).contains(&n) {
                self.quant_bits = n
            }
        }
        self.tools.matrices = None;
        if b.flag()? {
            let mut m = Box::new([INTRA_MATRIX, INTER_MATRIX]);
            for m in &mut *m {
                if b.flag()? {
                    read_matrix(b, m)?;
                }
            }
            self.tools.matrices = Some(m)
        }

        Some(())
    }
    fn coding_tools(&mut self, b: &mut Bits, version: usize) -> Option<()> {
        self.quarter = version != 1 && b.flag()?;
        self.tools.estimates = [0; 3];
        if !b.flag()? {
            let start = b.clone();
            if self.complexity(b).is_none() {
                self.tools.estimates = [0; 3];
                *b = start
            }
        }
        self.tools.resync = !b.flag()?;
        self.tools.partitioned = b.flag()?;
        self.tools.reversible = self.tools.partitioned && b.flag()?;
        self.tools.prediction = false;
        if version != 1 {
            self.tools.prediction = b.flag()?;
            if self.tools.prediction {
                b.skip(3)?
            }
            b.skip(1)?
        }

        self.scalability(b)
    }
    fn scalability(&mut self, b: &mut Bits) -> Option<()> {
        self.tools.scalable = b.flag()?;
        if self.tools.scalable {
            let start = b.clone();
            b.skip(6)?;
            let factors = [b.get(5)?, b.get(5)?, b.get(5)?, b.get(5)?];
            self.tools.enhancement = b.flag()?;
            // Some encoders leave garbage here.
            if factors.contains(&0) {
                self.tools.scalable = false;
                *b = start
            }
        }
        Some(())
    }
    // How many bits of estimates each picture has.
    fn complexity(&mut self, b: &mut Bits) -> Option<()> {
        let method = b.get(2)?;
        if method >= 2 {
            return Some(());
        }
        let mut part = |b: &mut Bits, list: &[(usize, usize)]| {
            for &(kind, bits) in list {
                self.tools.estimates[kind] += bits * b.get(1)?
            }
            Some(())
        };
        if !b.flag()? {
            part(b, &[(0, 8); 6])?
        }
        if !b.flag()? {
            part(b, &[(0, 8), (1, 8), (1, 8), (0, 8)])?
        }
        b.flag()?.then_some(())?;
        if !b.flag()? {
            part(b, &[(0, 8), (0, 8), (0, 8), (0, 4)])?
        }
        if !b.flag()? {
            part(b, &[(1, 8), (1, 8), (2, 8), (1, 8), (1, 8), (1, 8)])?
        }
        b.flag()?.then_some(())?;
        if method == 1 {
            part(b, &[(0, 8), (1, 8)])?
        }
        Some(())
    }
}
fn read_matrix(b: &mut Bits, m: &mut [i32; 64]) -> Option<()> {
    let mut last = 0;
    let mut end = false;
    for i in ZIGZAG {
        if !end {
            let v = b.get(8)? as i32;
            end = v == 0;
            if !end {
                last = v
            }
        }
        m[i as usize] = last
    }

    Some(())
}

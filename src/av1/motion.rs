//! AV1 5.11.32. Signed motion vector differences, in eighths of a luma sample.
use super::Symbols;
#[derive(Clone)]
pub(super) struct Motion {
    joint: [usize; 5],
    sign: [[usize; 3]; 2],
    class: [[usize; 12]; 2],
    small: [[usize; 3]; 2],
    bits: [[[usize; 3]; 10]; 2],
    fraction: [[[usize; 5]; 3]; 2],
    high: [[[usize; 3]; 2]; 2],
}
impl Default for Motion {
    fn default() -> Self {
        Self {
            joint: [4096, 11264, 19328, 32768, 0],
            sign: [[16384, 32768, 0]; 2],
            class: [[
                28672, 30976, 31858, 32320, 32551, 32656, 32740, 32757, 32762, 32767, 32768, 0,
            ]; 2],
            small: [[216 * 128, 32768, 0]; 2],
            bits: [[136, 140, 148, 160, 176, 192, 224, 234, 234, 240].map(|v| [v * 128, 32768, 0]);
                2],

            fraction: [[
                [16384, 24576, 26624, 32768, 0],
                [12288, 21248, 24128, 32768, 0],
                [8192, 17408, 21248, 32768, 0],
            ]; 2],
            high: [[[20480, 32768, 0], [16384, 32768, 0]]; 2],
        }
    }
}
impl Motion {
    pub fn reset(&mut self) {
        self.joint[4] = 0;
        for a in &mut self.class {
            a[11] = 0
        }
        for a in self.fraction.iter_mut().flatten() {
            a[4] = 0
        }
        for a in self
            .high
            .iter_mut()
            .flatten()
            .chain(self.sign.iter_mut())
            .chain(self.small.iter_mut())
            .chain(self.bits.iter_mut().flatten())
        {
            a[2] = 0
        }
    }
    pub fn read(&mut self, s: &mut Symbols, precision: usize) -> Option<[i32; 2]> {
        let joint = s.read(&mut self.joint)?;
        let mut out = [0; 2];
        for i in 0..2 {
            if joint & (2 >> i) != 0 {
                out[i] = self.component(s, i, precision)?
            }
        }
        Some(out)
    }
    fn component(&mut self, s: &mut Symbols, i: usize, precision: usize) -> Option<i32> {
        let negative = s.read(&mut self.sign[i])? != 0;
        let class = s.read(&mut self.class[i])?;
        let mut value = if class == 0 {
            s.read(&mut self.small[i])?
        } else {
            1 << class
        };
        for j in 0..class {
            value += s.read(&mut self.bits[i][j])? << j;
        }
        let frac = if precision == 0 {
            3
        } else {
            s.read(&mut self.fraction[i][if class == 0 { value } else { 2 }])?
        };
        let hp = if precision == 3 {
            s.read(&mut self.high[i][usize::from(class != 0)])?
        } else {
            1
        };
        Some(((8 * value + 2 * frac + hp + 1) as i32) * if negative { -1 } else { 1 })
    }
}

// AV1 7.10.2.14. Clamp the predictor before adding a coded difference.
// An out-of-frame vector can look correct after edge extension but change
// later temporal candidates if it is stored without this adjustment.
pub(super) fn clamp_candidate(
    mv: &mut [i32; 2],
    b: super::partition::Block,
    width: usize,
    height: usize,
) {
    mv[0] = mv[0].clamp(
        -128 - 8 * (b.y + b.h) as i32,
        128 + 8 * (height - b.y) as i32,
    );
    mv[1] = mv[1].clamp(
        -128 - 8 * (b.x + b.w) as i32,
        128 + 8 * (width - b.x) as i32,
    );
}

#[test]
fn edge_candidate_before_temporal_scaling() {
    let b = super::partition::Block {
        x: 192,
        y: 32,
        w: 8,
        h: 8,
    };
    let mut mv = [-456, 2048];
    clamp_candidate(&mut mv, b, 320, 240);
    assert_eq!(mv, [-448, 1152]);
    let projected = Sample { mv, span: 19 }.scale(-10);
    assert_eq!(projected[0] / 2 * 2, 236);
}

// AV1 7.9. Save one displacement and its time span per 8x8 cell.
// Project into the new picture before scaling to a chosen reference.
#[derive(Default, Clone, Copy)]
pub(super) struct Sample {
    pub mv: [i32; 2],
    pub span: i32,
}
impl Sample {
    pub fn scale(self, frames: i32) -> [i32; 2] {
        if !(1..=31).contains(&self.span) {
            return [0; 2];
        }
        let scale = frames.clamp(-31, 31) * (16384 / self.span);
        self.mv.map(|v| {
            let x = v * scale;
            (x.signum() * ((x.abs() + 8192) >> 14)).clamp(-16383, 16383)
        })
    }
}
pub(super) struct Field {
    pub saved: Vec<Sample>,
    input: Vec<Sample>,
    pub distance: [i32; 7],
    pub enabled: bool,
    width: usize,
}
impl Field {
    pub fn new(width: usize, height: usize, distance: [i32; 7], enabled: bool) -> Self {
        let saved = vec![Sample::default(); width * height / 64];
        Self {
            input: if enabled { saved.clone() } else { vec![] },
            saved,
            distance,
            enabled,
            width: width / 8,
        }
    }
    pub fn project(&mut self, src: &[Sample], time: i32) {
        if !self.enabled || time.abs() > 31 {
            return;
        }
        for (i, &sample) in src.iter().enumerate() {
            if sample.span == 0 {
                continue;
            }
            let y = (i / self.width) as i32;
            let x = (i % self.width) as i32;
            let [dy, dx] = sample.scale(time);
            let j = y - dy / 64;
            let k = x - dx / 64;
            if j >= 0
                && j / 8 == y / 8
                && k >= 0
                && k < self.width as i32
                && (k / 8 - x / 8).abs() <= 1
            {
                if let Some(dst) = self.input.get_mut(j as usize * self.width + k as usize) {
                    *dst = sample
                }
            }
        }
    }
    pub fn lookup(&self, x: usize, y: usize, r: usize, precision: usize) -> Option<[i32; 2]> {
        if x / 2 >= self.width {
            return None;
        }
        let sample = *self.input.get(y / 2 * self.width + x / 2)?;
        if sample.span == 0 {
            return None;
        }
        Some(sample.scale(self.distance[r]).map(|v| match precision {
            0 => v.signum() * ((v.abs() + 3) & !7),
            2 => v / 2 * 2,
            _ => v,
        }))
    }
    pub fn store(&mut self, x: usize, y: usize, r: usize, mv: [i32; 2]) {
        if self.distance[r] > 0 && self.distance[r] <= 31 && mv.iter().all(|v| v.abs() <= 4095) {
            self.saved[y / 2 * self.width + x / 2] = Sample {
                mv,
                span: self.distance[r],
            }
        }
    }
}

// AV1 global transforms, stored as Q16 differences from the identity.
#[derive(Default, Clone, Copy, Debug)]
pub(super) struct Global {
    pub affine: bool,
    pub translation: bool,
    values: [i32; 6],
}
fn subexp(b: &mut super::Bits, n: usize) -> Option<usize> {
    let mut base = 0;
    for i in 0usize..16 {
        let bits = 3 + i.saturating_sub(1);
        if n - base <= 3 << bits {
            let size = n - base;
            let k = size.ilog2() as usize;
            let cut = (2 << k) - size;
            let a = b.get(k)?;
            return Some(base + if a < cut { a } else { 2 * a - cut + b.get(1)? });
        }
        if !b.flag()? {
            return Some(base + b.get(bits)?);
        }
        base += 1 << bits;
    }
    None
}
impl Global {
    pub fn warp(self) -> Option<super::warp::Warp> {
        let mut v = self.values.map(i64::from);
        v[2] += 65536;
        v[5] += 65536;
        super::warp::Warp::new(v)
    }
    pub fn read(b: &mut super::Bits, prev: Self, hp: bool) -> Option<Self> {
        if !b.flag()? {
            return Some(Self::default());
        }
        let rot = b.flag()?;
        let affine = rot || !b.flag()?;
        let mut values = [0; 6];
        for i in [2, 3, 4, 5, 0, 1] {
            if i >= 2 && !affine {
                continue;
            }
            if i >= 4 && rot {
                values[i] = if i == 4 { -values[3] } else { values[2] };
                continue;
            }
            let (bits, shift) = if i >= 2 {
                (12, 1)
            } else if affine {
                (12, 10)
            } else if hp {
                (9, 13)
            } else {
                (8, 14)
            };
            let limit = 1i32 << bits;
            let symbol = subexp(b, 2 * limit as usize + 1)? as i32;
            let r = prev.values[i] >> shift;
            let pivot = limit - r.abs();
            let val = if symbol > pivot * 2 {
                symbol
            } else if symbol & 1 == 1 {
                pivot - (symbol + 1) / 2
            } else {
                pivot + symbol / 2
            };
            values[i] = (if r > 0 { limit - val } else { val - limit }) << shift;
        }
        Some(Self {
            affine,
            translation: !affine,
            values,
        })
    }
    pub fn vector(self, b: super::partition::Block, precision: usize) -> [i32; 2] {
        let [tx, ty, a, bx, c, d] = self.values;
        let x = (b.x + b.w / 2 - 1) as i32;
        let y = (b.y + b.h / 2 - 1) as i32;
        [ty + c * x + d * y, tx + a * x + bx * y].map(|v| {
            let shift = if precision == 3 { 13 } else { 14 };
            let q = v.signum() * ((v.abs() + (1 << (shift - 1))) >> shift) << (shift - 13);
            if precision == 0 {
                q.signum() * ((q.abs() + 3) & !7)
            } else {
                q
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_past_motion_and_reject_invalid_distances() {
        let mut f = Field::new(64, 64, [2; 7], true);
        let mut src = vec![Sample::default(); 64];
        src[1] = Sample {
            mv: [-12, 64],
            span: 1,
        };
        f.project(&src, 32);
        assert!(f.lookup(0, 0, 0, 3).is_none());
        f.project(&src, 1);
        assert_eq!(f.lookup(0, 0, 0, 3), Some([-24, 128]));
        assert!(f.lookup(2, 0, 0, 3).is_none());
    }
}

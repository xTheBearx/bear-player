//! FFV1 setup headers and adaptive quantization tables.
use super::*;
impl Set {
    fn read(r: &mut Range, plain: &Steps) -> Option<Self> {
        let mut tables = Box::new([[0i16; 256]; 5]);
        let mut scale = 1;
        for t in tables.iter_mut() {
            let mut state = [128; 32];
            let (mut k, mut v) = (0, 0);
            while k < 128 {
                let n = r.number(&mut state, plain)? + 1;
                if n > 128 - k {
                    return None;
                }
                t[k..k + n].fill((scale * v) as i16);
                k += n;
                v += 1
            }
            for i in 1..128 {
                t[256 - i] = -t[i]
            }
            t[128] = -t[127];
            scale *= 2 * v - 1;
            if scale > 65535 {
                return None;
            }
        }
        Some(Self {
            tables,
            first: vec![[128; 32]; (scale as usize).div_ceil(2)],
        })
    }
    fn initialize(&mut self, r: &mut Range, plain: &Steps) -> Option<()> {
        let mut state = [[128; 32]; 32];
        let mut last = [128u8; 32];
        for first in &mut self.first {
            for (k, v) in first.iter_mut().enumerate() {
                let d = r.signed(&mut state[k], plain)?;
                last[k] = last[k].wrapping_add(d as u8);
                *v = last[k]
            }
        }
        Some(())
    }
}
struct Header<'a, 'b> {
    r: &'b mut Range<'a>,
    s: [u8; 32],
    plain: Steps,
}
impl Header<'_, '_> {
    fn number(&mut self) -> Option<usize> {
        self.r.number(&mut self.s, &self.plain)
    }
    fn coder(&mut self) -> Option<(usize, Steps)> {
        let coder = self.number()?;
        let mut delta = [0; 256];
        if coder > 1 {
            for d in &mut delta[1..] {
                *d = self.r.signed(&mut self.s, &self.plain)?
            }
        }
        Some((coder, Steps::new(&delta)))
    }
    fn depth(&mut self, version: usize) -> Option<usize> {
        let depth = match version {
            0 => 0,
            _ => self.number()?,
        };
        Some(if depth == 0 { 8 } else { depth })
    }
    fn supported(
        coder: usize,
        depth: usize,
        (rgb, chroma): (bool, bool),
        shift: [usize; 2],
    ) -> bool {
        coder <= 2
            && (8..=16).contains(&depth)
            && shift.iter().all(|&s| s <= 2)
            && (!rgb || chroma && shift == [0; 2])
    }
    fn format(&mut self, version: usize, coder: usize, steps: Steps) -> Option<Setup> {
        let rgb = match self.number()? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let depth = self.depth(version)?;
        let chroma = self.r.bit(&mut self.s[0], &self.plain);
        let shift = [self.number()?, self.number()?];
        let alpha = self.r.bit(&mut self.s[0], &self.plain);
        if !Self::supported(coder, depth, (rgb, chroma), shift) {
            return None;
        }
        Some(Setup {
            version,
            micro: 0,
            golomb: coder == 0,
            steps,
            rgb,
            depth,
            chroma,
            shift,
            alpha,
            grid: [1; 2],
            sets: vec![],
            checked: false,
        })
    }
    fn tables(&mut self, setup: &mut Setup) -> Option<()> {
        let count = if setup.version > 2 {
            setup.grid = [self.number()? + 1, self.number()? + 1];
            self.number()?
        } else {
            1
        };
        if setup.grid.iter().any(|&n| n > 256) || !(1..=8).contains(&count) {
            return None;
        }
        for _ in 0..count {
            setup.sets.push(Set::read(self.r, &self.plain)?);
        }
        if setup.version > 2 {
            for set in &mut setup.sets {
                if self.r.bit(&mut self.s[0], &self.plain) {
                    set.initialize(self.r, &self.plain)?;
                }
            }
            setup.checked = self.number()? > 0;
        }
        Some(())
    }
}
impl Setup {
    pub(super) fn read(r: &mut Range) -> Option<Self> {
        let mut header = Header {
            r,
            s: [128; 32],
            plain: Steps::new(&[0; 256]),
        };
        let version = header.number()?;
        if !matches!(version, 0 | 1 | 3) {
            return None;
        }
        let micro = if version > 2 { header.number()? } else { 0 };
        let (coder, steps) = header.coder()?;
        let mut setup = header.format(version, coder, steps)?;
        setup.micro = micro;
        header.tables(&mut setup)?;
        (!header.r.over()).then_some(setup)
    }
}

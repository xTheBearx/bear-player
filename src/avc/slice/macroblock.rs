//! Macroblock types, prediction modes and raw PCM samples.
use super::*;
impl<P: Sample> Slice<'_, '_, P> {
    fn reset_skip(&mut self, at: usize) {
        self.delta = false;
        self.grid.cbp[at] = 0;
        self.grid.counts[at] = [0; 48];
        self.grid.coded[at] = 0;
        self.grid.chroma[at] = 0;
        self.grid.qp[at] = self.qp as u8;
        if self.i.pps.cabac {
            self.grid.diffs[0][at] = [[0; 2]; 16];
            if self.i.header.kind == Kind::B {
                self.grid.diffs[1][at] = [[0; 2]; 16]
            }
        }
    }
    /// Skipped macroblock of a P or B slice.
    pub(super) fn skip(&mut self) -> Fault {
        let at = self.s.at;
        self.reset_skip(at);
        if self.i.header.kind == Kind::B {
            self.grid.direct[at] = 15;
            self.mark(INTER | SKIP | DIRECT);
            self.borders(2);
            self.direct(15);
            self.keep(2)
        } else {
            self.grid.direct[at] = 0;
            self.mark(INTER | SKIP);
            self.borders(1);
            self.skip_vector();
            self.keep(1)
        }
        self.compensate();
        if self.i.header.kind == Kind::Sp {
            self.switch_inter()
        }
        Some(())
    }
    pub(super) fn macroblock(&mut self) -> Fault {
        let at = self.s.at;
        let kind = self.i.header.kind;
        let ty = self.mb_type();
        let transform8 = self.i.pps.transform8;
        self.grid.direct[at] = 0;
        let ty = match kind {
            Kind::I => ty,
            Kind::Si if ty == 0 => {
                self.mark(NXN | SWITCH);
                self.motion.refs[0][at] = [-1; 4];
                return self.switch_intra();
            }
            Kind::Si => ty - 1,

            Kind::P | Kind::Sp if ty < 5 => return self.inter_type(ty, false, transform8),
            Kind::P | Kind::Sp => ty - 5,
            Kind::B if ty < 23 => return self.inter_type(ty, true, transform8),
            Kind::B => ty - 23,
        };
        self.intra_block_type(ty, transform8)
    }
    fn inter_type(&mut self, ty: u32, bidir: bool, mut transform8: bool) -> Fault {
        if bidir {
            self.mark(INTER | if ty == 0 { DIRECT } else { 0 });
            self.borders(2);
            transform8 &= self.inter_b(ty as usize)?;
            self.keep(2);
            self.inter(transform8)
        } else {
            self.mark(INTER);
            self.borders(1);
            let fine = self.inter_p(ty as usize)?;
            self.keep(1);
            self.inter(transform8 && !fine)
        }
    }
    fn intra_block_type(&mut self, ty: u32, transform8: bool) -> Fault {
        let at = self.s.at;
        let kind = self.i.header.kind;
        if ty > 25 {
            return None;
        }
        if !kind.intra() {
            self.motion.refs[0][at] = [-1; 4];
            self.motion.refs[1][at] = [-1; 4];
            if self.i.pps.cabac {
                self.grid.diffs[0][at] = [[0; 2]; 16];
                self.grid.diffs[1][at] = [[0; 2]; 16]
            }
        }
        if ty == 25 {
            self.mark(RAW);
            return self.raw();
        }
        if ty == 0 {
            return self.nxn(at, transform8);
        }
        self.mark(WHOLE);
        self.grid.modes[at] = [2; 16];
        let chroma = self.chroma_mode()?;
        self.quantizer()?;
        let cbp = (ty as usize - 1) / 4 % 3 * 16 + if ty > 12 { 15 } else { 0 };
        self.residual(cbp, true)?;
        self.intra_whole((ty as u8 - 1) % 4)?;
        self.intra_chroma(chroma)
    }
    fn nxn(&mut self, at: usize, transform8: bool) -> Fault {
        self.mark(NXN);
        let mut large = false;
        if transform8 {
            large = self.transform_flag();
            if large {
                self.kind |= LARGE;
                self.motion.kind[at] = self.kind
            }
        }
        let modes = self.intra_modes(large);
        self.grid.modes[at] = modes;
        let chroma = self.chroma_mode()?;
        let cbp = self.pattern(true)?;
        self.update_quantizer(cbp)?;
        self.residual(cbp, false)?;
        self.intra_blocks(&modes, large)?;
        self.intra_chroma(chroma)
    }
    /// Everything after the motion data of an inter macroblock.
    fn inter(&mut self, transform8: bool) -> Fault {
        self.grid.chroma[self.s.at] = 0;
        let cbp = self.pattern(false)?;
        if transform8 && cbp & 15 != 0 && self.transform_flag() {
            self.kind |= LARGE;
            self.motion.kind[self.s.at] = self.kind
        }
        self.update_quantizer(cbp)?;
        self.residual(cbp, false)?;
        self.compensate();
        if self.i.header.kind == Kind::Sp {
            self.switch_inter();
            return Some(());
        }
        if cbp != 0 {
            self.inter_residual(cbp)
        }
        Some(())
    }
    fn transform_flag(&mut self) -> bool {
        if !self.i.pps.cabac {
            return self.r[0].flag();
        }
        let n = self.around(|i| self.motion.kind[i] & LARGE != 0);
        self.bin(399 + n) != 0
    }
    pub fn chroma_mode(&mut self) -> Option<u8> {
        let mut v = 0;
        if matches!(self.format, 1 | 2) {
            if self.i.pps.cabac {
                let n = self.around(|i| self.grid.chroma[i] != 0);
                let mut c = 64 + n;
                while v < 3 && self.bin(c) != 0 {
                    c = 67;
                    v += 1
                }
            } else {
                v = self.r[0].ue();
                if v > 3 {
                    return None;
                }
            }
        }
        self.grid.chroma[self.s.at] = v as u8;
        Some(v as u8)
    }

    fn neighbour_modes(&self) -> ([i8; 4], [i8; 4]) {
        // Mode of a neighbouring block, or -1 when prediction falls back.
        let outer = |mb: usize, b: usize| {
            let kind = self.motion.kind[mb];
            if kind & INTRA == 0 && self.i.pps.constrained || kind & !self.kind & SWITCH != 0 {
                -1
            } else if kind & NXN != 0 {
                self.grid.modes[mb][b]
            } else {
                2
            }
        };
        let left: [i8; 4] = std::array::from_fn(|y| {
            self.s.left.map_or(-1, |m| {
                let (i, row) = self.s.beside(y, 4);
                outer(m[i], row * 4 + 3)
            })
        });
        let top: [i8; 4] = std::array::from_fn(|x| self.s.top.map_or(-1, |m| outer(m, 12 + x)));
        (left, top)
    }
    fn read_mode(&mut self, guess: i8) -> i8 {
        if self.i.pps.cabac {
            if self.bin(68) != 0 {
                guess
            } else {
                let v = self.bin(69);
                let v = v + 2 * self.bin(69);
                let v = (v + 4 * self.bin(69)) as i8;
                v + (v >= guess) as i8
            }
        } else if self.r[0].flag() {
            guess
        } else {
            let v = self.r[0].get(3) as i8;
            v + (v >= guess) as i8
        }
    }
    /// Prediction modes of 4x4 or 8x8 blocks in raster order.
    pub fn intra_modes(&mut self, large: bool) -> [i8; 16] {
        let (left, top) = self.neighbour_modes();
        let mut modes = [2; 16];
        for k in (0..16).step_by(if large { 4 } else { 1 }) {
            let (x, y) = BLOCK[k];
            let i = y * 4 + x;
            let a = if x > 0 { modes[i - 1] } else { left[y] };
            let b = if y > 0 { modes[i - 4] } else { top[x] };
            let guess = if a < 0 || b < 0 { 2 } else { a.min(b) };
            let mode = self.read_mode(guess);
            modes[i] = mode;
            if large {
                modes[i + 1] = mode;
                modes[i + 4] = mode;
                modes[i + 5] = mode
            }
        }
        modes
    }
    fn raw_samples(&mut self, r: &mut Reader) {
        let first = self.luma_plane();
        for p in 0..if self.format == 0 { 1 } else { 3 } {
            let (w, h) = if p == 0 { (16, 16) } else { self.chroma_size() };
            let (base, step) = self.place(p, w, h);
            let bits = self.i.sps.depth[(p > 0) as usize];
            for y in 0..h {
                for v in &mut self.planes[first + p][base + y * step..][..w] {
                    *v = P::clip(r.get(bits) as i32, i32::MAX)
                }
            }
        }
    }
    /// Raw samples, section 7.3.5 with macroblock type I_PCM.
    fn raw(&mut self) -> Fault {
        let at = self.s.at;
        let mut r = self.r[0];
        if self.i.pps.cabac {
            r.pos = self.e.aligned() * 8
        } else {
            r.pos = r.pos.next_multiple_of(8)
        }
        self.raw_samples(&mut r);
        if r.pos.div_ceil(8) + super::super::read::PAD > r.data.len() {
            return None;
        }
        if self.i.pps.cabac {
            self.e = Engine::new(r.data, r.pos / 8)
        } else {
            self.r[0] = r
        }
        // The loop filter treats raw samples as quantized with zero.
        self.grid.qp[at] = 0;
        self.grid.cbp[at] = 0x72f;
        self.grid.counts[at] = [16; 48];
        self.grid.coded[at] = u16::MAX;
        self.grid.chroma[at] = 0;
        self.grid.modes[at] = [2; 16];
        self.delta = false;
        Some(())
    }
}

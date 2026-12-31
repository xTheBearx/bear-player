//! Luma-style coefficient reconstruction, including full-resolution chroma.
use super::*;
/// Quantization and data partition selected once for a luma-style plane.
#[derive(Clone, Copy)]
struct Luma {
    p: usize,
    list: usize,
    shift: u32,
    q: usize,
    source: usize,
    intra: bool,
    plain: bool,
}

impl Luma {
    fn four(self, pps: &Pps) -> &[i32; 16] {
        &pps.scales.four[self.list + if self.intra { 0 } else { 3 }][self.q]
    }
    fn eight(self, pps: &Pps) -> &[i32; 64] {
        &pps.scales.eight[self.list * 2 + !self.intra as usize][self.q]
    }
}

impl<P: Sample> Slice<'_, '_, P> {
    fn luma_settings(&self, p: usize) -> Luma {
        let intra = self.kind & INTRA != 0;
        let q = if p == 0 {
            self.qp
        } else {
            self.chroma_quantizer(p)
        };
        // Keep plain levels when the reconstruction does the scaling.
        let plain = self.lossless() || self.switching();
        let shift = (q / 6) as u32;
        // Lists for the planes of 4:4:4 pictures follow each other.
        let list = p + if self.i.sps.separate {
            self.luma_plane()
        } else {
            0
        };
        // Intra residuals of partitioned slices come from another reader.
        let source = if !self.i.header.partitioned {
            0
        } else if intra {
            1
        } else {
            2
        };
        Luma {
            p,
            list,
            shift,
            q: q as usize % 6,
            source,
            intra,
            plain,
        }
    }
    pub(super) fn luma_residual(
        &mut self,
        p: usize,
        cbp: usize,
        whole: bool,
        flags: &mut u16,
    ) -> Fault {
        let settings = self.luma_settings(p);
        if whole {
            self.luma_dc(settings, flags)?;
        }
        if self.kind & LARGE != 0 {
            self.luma_eight(settings, cbp)
        } else {
            self.luma_four(settings, cbp, whole)
        }
    }
    fn luma_dc(&mut self, settings: Luma, flags: &mut u16) -> Fault {
        let p = settings.p;
        let field = self.s.field as usize;
        let cabac = self.i.pps.cabac;
        let coeffs: &mut [i32; 256] = (&mut self.coeffs[p * 256..][..256]).try_into().unwrap();
        let counts = &mut self.counts[p];
        let four = settings.four(self.i.pps);
        let scan = &SCAN4[field];
        let category = [0, 6, 10][p];
        let mut dc = [0; 16];
        let put = |i: usize, v: i32| dc[scan[i & 15] as usize] = v;
        let n = if cabac {
            let near = |m: Option<usize>| {
                m.map_or(settings.intra, |m| self.grid.cbp[m] >> (8 + p) & 1 != 0) as usize
            };
            let c = CODED_BASE[category] + near(self.s.left.map(|m| m[0])) + 2 * near(self.s.top);
            if self.e.bin(&mut self.ctx[c]) != 0 {
                self.e.block(&mut self.ctx, category, self.s.field, 16, put)
            } else {
                0
            }
        } else {
            vlc::block(&mut self.r[settings.source], nearby(counts, 12), 16, put)?
        };
        if n > 0 {
            *flags |= 256 << p;
            if !settings.plain {
                dc = super::super::super::transform::luma_dc(&dc, four[0] << settings.shift)
            }
            for (k, c) in coeffs.as_chunks_mut::<16>().0.iter_mut().enumerate() {
                let (x, y) = BLOCK[k];
                c[0] = dc[y * 4 + x]
            }
        }
        Some(())
    }
    fn luma_eight(&mut self, settings: Luma, cbp: usize) -> Fault {
        let p = settings.p;
        let field = self.s.field as usize;
        let cabac = self.i.pps.cabac;
        let coeffs: &mut [i32; 256] = (&mut self.coeffs[p * 256..][..256]).try_into().unwrap();
        let counts = &mut self.counts[p];
        let eight = settings.eight(self.i.pps);
        let scan = &SCAN8[field];
        for k in 0..4 {
            if cbp >> k & 1 == 0 {
                continue;
            }
            let (x, y) = BLOCK[k * 4];
            let at = cell(x, y);
            let c: &mut [i32; 64] = (&mut coeffs[k * 64..][..64]).try_into().unwrap();
            let mut put = |i: usize, v: i32| {
                let i = scan[i & 63] as usize;
                c[i] = if settings.plain {
                    v
                } else {
                    (v.wrapping_mul(eight[i]) << settings.shift).wrapping_add(32) >> 6
                }
            };
            if cabac {
                let category = [5, 9, 13][p];
                let mut n = 0;
                if self.format != 3 || {
                    let c = (counts[at - 1] != 0) as usize + 2 * (counts[at - 8] != 0) as usize;
                    self.e.bin(&mut self.ctx[CODED_BASE[category] + c]) != 0
                } {
                    n = self.e.block(&mut self.ctx, category, self.s.field, 64, put)
                }
                for at in [at, at + 1, at + 8, at + 9] {
                    counts[at] = n as u8
                }
            } else {
                for (j, at) in [at, at + 1, at + 8, at + 9].into_iter().enumerate() {
                    let near = nearby(counts, at);
                    let n = vlc::block(&mut self.r[settings.source], near, 16, |i, v| {
                        put(4 * i + j, v)
                    })?;
                    counts[at] = n as u8
                }
            }
        }
        Some(())
    }
    fn luma_four(&mut self, settings: Luma, cbp: usize, whole: bool) -> Fault {
        let p = settings.p;
        let field = self.s.field as usize;
        let cabac = self.i.pps.cabac;
        let coeffs: &mut [i32; 256] = (&mut self.coeffs[p * 256..][..256]).try_into().unwrap();
        let counts = &mut self.counts[p];
        let four = settings.four(self.i.pps);
        let scan = &SCAN4[field];
        let category = [0, 6, 10][p];
        let first = whole as usize;
        for k in 0..16 {
            if cbp >> (k / 4) & 1 == 0 {
                continue;
            }
            let (x, y) = BLOCK[k];
            let at = cell(x, y);
            let c: &mut [i32; 16] = (&mut coeffs[k * 16..][..16]).try_into().unwrap();
            let put = |i: usize, v: i32| {
                let i = scan[(i + first) & 15] as usize;
                c[i] = if settings.plain {
                    v
                } else {
                    (v.wrapping_mul(four[i]) << settings.shift).wrapping_add(8) >> 4
                }
            };
            counts[at] = if cabac {
                let category = category + 2 - first;
                let c = (counts[at - 1] != 0) as usize + 2 * (counts[at - 8] != 0) as usize;
                if self.e.bin(&mut self.ctx[CODED_BASE[category] + c]) == 0 {
                    continue;
                }
                self.e
                    .block(&mut self.ctx, category, self.s.field, 16 - first, put)
            } else {
                vlc::block(
                    &mut self.r[settings.source],
                    nearby(counts, at),
                    16 - first,
                    put,
                )?
            } as u8
        }
        Some(())
    }
}

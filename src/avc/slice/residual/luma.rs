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

/// Variable-length coding interleaves four 4x4 runs in each 8x8 block.
fn interleaved(
    r: &mut Reader,
    counts: &mut [u8; 40],
    at: usize,
    mut put: impl FnMut(usize, i32),
) -> Fault {
    for (j, at) in [at, at + 1, at + 8, at + 9].into_iter().enumerate() {
        let near = nearby(counts, at);
        let n = vlc::block(r, near, 16, |i, v| put(4 * i + j, v))?;
        counts[at] = n as u8
    }

    Some(())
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
        let source = source(self.i.header.partitioned, intra);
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
        let four = settings.four(self.i.pps);
        let scan = &SCAN4[field];
        let category = [0, 6, 10][p];
        let mut dc = [0; 16];
        let put = |i: usize, v: i32| dc[scan[i & 15] as usize] = v;

        let n = self.dc_count((p, settings.intra), (category, 16), settings.source, put)?;
        if n > 0 {
            *flags |= 256 << p;
            if !settings.plain {
                dc = super::super::super::transform::luma_dc(&dc, four[0] << settings.shift)
            }
            let coeffs: &mut [i32; 256] = (&mut self.coeffs[p * 256..][..256]).try_into().unwrap();
            for (k, c) in coeffs.as_chunks_mut::<16>().0.iter_mut().enumerate() {
                let (x, y) = BLOCK[k];
                c[0] = dc[y * 4 + x]
            }
        }
        Some(())
    }
    fn luma_eight(&mut self, settings: Luma, cbp: usize) -> Fault {
        for k in 0..4 {
            if cbp >> k & 1 != 0 {
                self.eight_block(settings, k)?;
            }
        }
        Some(())
    }

    fn eight_block(&mut self, settings: Luma, k: usize) -> Fault {
        let p = settings.p;
        let field = self.s.field as usize;
        let cabac = self.i.pps.cabac;
        let counts = &mut self.counts[p];
        let eight = settings.eight(self.i.pps);
        let scan = &SCAN8[field];
        let (x, y) = BLOCK[k * 4];
        let at = cell(x, y);
        let c = &mut self.coeffs[p * 256 + k * 64..][..64];
        let put = writer(c, scan, eight, (0, settings.plain, settings.shift));
        if !cabac {
            return interleaved(&mut self.r[settings.source], counts, at, put);
        }
        let category = [5, 9, 13][p];
        let mut n = 0;
        if self.format != 3 || {
            let c = context(counts, at);
            self.e.bin(&mut self.ctx[CODED_BASE[category] + c]) != 0
        } {
            n = self
                .e
                .block(&mut self.ctx, (category, self.s.field), 64, put)
        }
        for at in [at, at + 1, at + 8, at + 9] {
            counts[at] = n as u8
        }
        Some(())
    }
    fn luma_four(&mut self, settings: Luma, cbp: usize, whole: bool) -> Fault {
        for (k, &(x, y)) in BLOCK.iter().enumerate() {
            if cbp >> (k / 4) & 1 != 0 {
                self.four_block(settings, (k, cell(x, y)), whole as usize)?;
            }
        }
        Some(())
    }

    fn four_block(&mut self, settings: Luma, (k, at): (usize, usize), first: usize) -> Fault {
        let p = settings.p;
        let field = self.s.field as usize;
        let cabac = self.i.pps.cabac;
        let counts = &mut self.counts[p];
        let four = settings.four(self.i.pps);
        let scan = &SCAN4[field];
        let category = [0, 6, 10][p];
        let c = &mut self.coeffs[p * 256 + k * 16..][..16];
        let put = writer(c, scan, four, (first, settings.plain, settings.shift));
        counts[at] = if cabac {
            let category = category + 2 - first;
            let c = context(counts, at);
            if self.e.bin(&mut self.ctx[CODED_BASE[category] + c]) == 0 {
                return Some(());
            }
            self.e
                .block(&mut self.ctx, (category, self.s.field), 16 - first, put)
        } else {
            vlc::block(
                &mut self.r[settings.source],
                nearby(counts, at),
                16 - first,
                put,
            )?
        } as u8;
        Some(())
    }
}

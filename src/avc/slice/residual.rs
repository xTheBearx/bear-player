//! Coefficient contexts and residual decoding for luma and chroma.

use super::*;

impl<'a, 'b, P: Sample> Slice<'a, 'b, P> {
    /// Read coefficient counts around the macroblock.
    fn count_borders(&mut self, planes: usize) {
        let intra = self.kind & INTRA != 0;
        let cabac = self.i.pps.cabac;
        // Flags count as set outside the slice for intra macroblocks, while
        // variable length codes need to know about missing neighbours.
        let none = match (cabac, intra) {
            (true, true) => 1,
            (true, false) => 0,
            _ => 64,
        };
        // Partitioned slices hide inter neighbours from intra macroblocks.
        let hide = intra && self.i.pps.constrained && self.i.header.partitioned;
        for p in 0..planes {
            let rows = if p == 0 || self.format == 3 {
                4
            } else {
                2 * self.format
            };
            let cols = if p == 0 || self.format == 3 { 4 } else { 2 };
            let c = &mut self.counts[p];
            let shown = |mb: usize, b: usize| {
                if hide && self.motion.kind[mb] & INTRA == 0 {
                    0
                } else {
                    self.grid.counts[mb][p * 16 + b]
                }
            };
            match self.s.top {
                Some(m) => {
                    for x in 0..cols {
                        c[cell(x, 0) - 8] = shown(m, (rows - 1) * 4 + x)
                    }
                }
                None => c[4..8].fill(none),
            }
            for y in 0..rows {
                c[cell(0, y) - 1] = match self.s.left {
                    Some(m) => {
                        let (i, row) = self.s.beside(y, rows);
                        shown(m[i], row * 4 + cols - 1)
                    }
                    None => none,
                }
            }
        }
    }
    /// Coded flags of 8x8 blocks ignore neighbours with 4x4 transforms.
    fn hide_small_borders(&mut self) {
        let intra = self.kind & INTRA != 0;
        let flag = |mb: usize| {
            let kind = self.motion.kind[mb];
            if kind & LARGE != 0 {
                None
            } else if self.i.legacy {
                Some(intra as u8)
            } else {
                Some((kind & RAW != 0) as u8)
            }
        };
        for p in 0..3 {
            if let Some(m) = self.s.top
                && let Some(v) = flag(m)
            {
                self.counts[p][4..8].fill(v)
            }
            if let Some(m) = self.s.left {
                for y in 0..4 {
                    if let Some(v) = flag(m[self.s.beside(y, 4).0]) {
                        self.counts[p][cell(0, y) - 1] = v
                    }
                }
            }
        }
    }
    /// Parse all coefficients of the macroblock into the scratch buffer.
    pub fn residual(&mut self, cbp: usize, whole: bool) -> Fault {
        let at = self.s.at;
        self.grid.qp[at] = self.qp as u8;
        self.counts = [[0; 40]; 3];
        // The partition with these residuals may be missing.
        let absent = self.i.header.partitioned
            && self.i.lost[(self.kind & INTRA == 0) as usize]
            && (cbp != 0 || whole);
        if absent {
            self.good = false
        }
        if cbp == 0 && !whole || absent {
            self.grid.cbp[at] = 0;
            self.grid.counts[at] = [0; 48];
            self.grid.coded[at] = 0;
            return Some(());
        }
        let planes = if self.format == 0 { 1 } else { 3 };
        self.count_borders(planes);
        let large = self.kind & LARGE != 0;
        if self.format == 3 && large && self.i.pps.cabac {
            self.hide_small_borders()
        }
        let mut flags = cbp as u16;
        for p in 0..if self.format == 3 { 3 } else { 1 } {
            self.luma_residual(p, cbp, whole, &mut flags)?
        }
        if matches!(self.format, 1 | 2) && cbp > 15 {
            self.chroma_residual(cbp, &mut flags)?
        }
        self.grid.cbp[at] = flags;
        let counts = &mut self.grid.counts[at];
        for p in 0..planes {
            for y in 0..4 {
                counts[p * 16 + y * 4..][..4]
                    .copy_from_slice(&self.counts[p][cell(0, y)..cell(4, y)])
            }
        }
        let mut coded = 0;
        for (i, &n) in counts[..16].iter().enumerate() {
            coded |= ((n != 0) as u16) << i
        }
        if large && !self.i.pps.cabac {
            // Interleaved parts of an 8x8 block count as one for the filter.
            for mask in [0x33, 0xcc, 0x3300, 0xcc00] {
                if coded & mask != 0 {
                    coded |= mask
                }
            }
        }
        self.grid.coded[at] = coded;
        Some(())
    }
    /// Whether samples are coded without transform and quantization.
    pub fn lossless(&self) -> bool {
        self.i.sps.lossless && self.qp == 0
    }
    fn switching(&self) -> bool {
        self.i.header.kind == Kind::Sp && self.kind & INTER != 0 || self.kind & SWITCH != 0
    }
    /// Quantizer including the depth offset for a chroma plane.
    pub fn chroma_quantizer(&self, p: usize) -> i32 {
        chroma_qp(
            self.qp,
            self.i.pps.chroma[p - 1],
            self.bias[0],
            self.bias[1],
        )
    }
    fn luma_residual(&mut self, p: usize, cbp: usize, whole: bool, flags: &mut u16) -> Fault {
        let field = self.s.field as usize;
        let cabac = self.i.pps.cabac;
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
        let pps = self.i.pps;
        let four = &pps.scales.four[list + if intra { 0 } else { 3 }][q as usize % 6];
        let category = [0, 6, 10][p];
        // Intra residuals of partitioned slices come from another reader.
        let source = if !self.i.header.partitioned {
            0
        } else if intra {
            1
        } else {
            2
        };
        let coeffs: &mut [i32; 256] = (&mut self.coeffs[p * 256..][..256]).try_into().unwrap();
        let counts = &mut self.counts[p];
        let scan = &SCAN4[field];
        if whole {
            let mut dc = [0; 16];
            let put = |i: usize, v: i32| dc[scan[i & 15] as usize] = v;
            let n = if cabac {
                let near = |m: Option<usize>| {
                    m.map_or(intra, |m| self.grid.cbp[m] >> (8 + p) & 1 != 0) as usize
                };
                let c =
                    CODED_BASE[category] + near(self.s.left.map(|m| m[0])) + 2 * near(self.s.top);
                if self.e.bin(&mut self.ctx[c]) != 0 {
                    self.e.block(&mut self.ctx, category, self.s.field, 16, put)
                } else {
                    0
                }
            } else {
                vlc::block(&mut self.r[source], nearby(counts, 12), 16, put)?
            };
            if n > 0 {
                *flags |= 256 << p;
                if !plain {
                    dc = super::super::transform::luma_dc(&dc, four[0] << shift)
                }
                for (k, c) in coeffs.as_chunks_mut::<16>().0.iter_mut().enumerate() {
                    let (x, y) = BLOCK[k];
                    c[0] = dc[y * 4 + x]
                }
            }
        }
        if self.kind & LARGE != 0 {
            let eight = &pps.scales.eight[list * 2 + !intra as usize][q as usize % 6];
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
                    c[i] = if plain {
                        v
                    } else {
                        (v.wrapping_mul(eight[i]) << shift).wrapping_add(32) >> 6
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
                        let n =
                            vlc::block(&mut self.r[source], near, 16, |i, v| put(4 * i + j, v))?;
                        counts[at] = n as u8
                    }
                }
            }
            return Some(());
        }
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
                c[i] = if plain {
                    v
                } else {
                    (v.wrapping_mul(four[i]) << shift).wrapping_add(8) >> 4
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
                vlc::block(&mut self.r[source], nearby(counts, at), 16 - first, put)?
            } as u8
        }
        Some(())
    }
    fn chroma_residual(&mut self, cbp: usize, flags: &mut u16) -> Fault {
        let cabac = self.i.pps.cabac;
        let intra = self.kind & INTRA != 0;
        let source = match (self.i.header.partitioned, intra) {
            (false, _) => 0,
            (_, true) => 1,
            _ => 2,
        };
        let tall = self.format == 2;
        let blocks = 4 * self.format;
        let plain = self.lossless() || self.switching();
        let pps = self.i.pps;
        for p in 1..3 {
            let mut dc = [0; 8];
            let put = |i: usize, v: i32| dc[i & 7] = v;
            let n = if cabac {
                let near = |m: Option<usize>| {
                    m.map_or(intra, |m| self.grid.cbp[m] >> (8 + p) & 1 != 0) as usize
                };
                let c = CODED_BASE[3] + near(self.s.left.map(|m| m[0])) + 2 * near(self.s.top);
                if self.e.bin(&mut self.ctx[c]) != 0 {
                    self.e.block(&mut self.ctx, 3, self.s.field, blocks, put)
                } else {
                    0
                }
            } else {
                vlc::block(&mut self.r[source], 17 + tall as usize, blocks, put)?
            };
            if n == 0 {
                continue;
            }
            *flags |= 256 << p;
            let q = self.chroma_quantizer(p) + if tall { 3 } else { 0 };
            if !plain {
                let four = &pps.scales.four[p + if intra { 0 } else { 3 }][q as usize % 6];
                dc = super::super::transform::chroma_dc(&dc, four[0] << (q / 6), tall)
            } else if tall {
                let c = dc;
                dc = [c[0], c[2], c[1], c[5], c[3], c[6], c[4], c[7]]
            }
            for (k, &v) in dc[..blocks].iter().enumerate() {
                self.coeffs[p * 256 + k * 16] = v
            }
        }
        if cbp < 32 {
            return Some(());
        }
        let scan = &SCAN4[self.s.field as usize];
        for p in 1..3 {
            let q = self.chroma_quantizer(p);
            let four = &pps.scales.four[p + if intra { 0 } else { 3 }][q as usize % 6];
            let shift = (q / 6) as u32;
            let counts = &mut self.counts[p];
            for k in 0..blocks {
                let at = cell(k % 2, k / 2);
                let c = &mut self.coeffs[p * 256 + k * 16..][..16];
                let put = |i: usize, v: i32| {
                    let i = scan[(i + 1) & 15] as usize;
                    c[i] = if plain {
                        v
                    } else {
                        (v.wrapping_mul(four[i]) << shift).wrapping_add(8) >> 4
                    }
                };
                counts[at] = if cabac {
                    let c = (counts[at - 1] != 0) as usize + 2 * (counts[at - 8] != 0) as usize;
                    if self.e.bin(&mut self.ctx[CODED_BASE[4] + c]) == 0 {
                        continue;
                    }
                    self.e.block(&mut self.ctx, 4, self.s.field, 15, put)
                } else {
                    vlc::block(&mut self.r[source], nearby(counts, at), 15, put)?
                } as u8
            }
        }
        Some(())
    }
}

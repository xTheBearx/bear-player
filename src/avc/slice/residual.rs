//! Coefficient contexts and residual decoding for luma and chroma.

use super::*;

mod luma;

/// Both transform sizes dequantize in raster order. AC-only blocks skip
/// position zero, whose DC is reconstructed separately.
fn writer<'a, const N: usize>(
    block: &'a mut [i32],
    scan: &'a [u8; N],
    scales: &'a [i32; N],
    (first, plain, shift): (usize, bool, u32),
) -> impl FnMut(usize, i32) + 'a {
    move |i, v| {
        let at = scan[(i + first) & (N - 1)] as usize;
        block[at] = if plain {
            v
        } else {
            let value = v.wrapping_mul(scales[at]) << shift;
            if N == 64 {
                value.wrapping_add(32) >> 6
            } else {
                value.wrapping_add(8) >> 4
            }
        }
    }
}

fn source(partitioned: bool, intra: bool) -> usize {
    match (partitioned, intra) {
        (false, _) => 0,
        (_, true) => 1,
        _ => 2,
    }
}

fn context(counts: &[u8; 40], at: usize) -> usize {
    (counts[at - 1] != 0) as usize + 2 * (counts[at - 8] != 0) as usize
}

#[derive(Clone, Copy)]
struct Chroma {
    intra: bool,
    source: usize,
    tall: bool,
    blocks: usize,
    plain: bool,
}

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
            let shape = if p == 0 || self.format == 3 {
                (4, 4)
            } else {
                (2, 2 * self.format)
            };
            self.plane_borders(p, shape, hide, none);
        }
    }

    fn plane_borders(&mut self, p: usize, (cols, rows): (usize, usize), hide: bool, none: u8) {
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
    /// Coded flags of 8x8 blocks ignore neighbours with 4x4 transforms.
    fn hide_small_borders(&mut self) {
        for p in 0..3 {
            self.hide_plane(p)
        }
    }

    fn hide_plane(&mut self, p: usize) {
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

    fn has_residual(&mut self, cbp: usize, whole: bool) -> bool {
        let at = self.s.at;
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
            return false;
        }

        true
    }
    /// Parse all coefficients of the macroblock into the scratch buffer.
    pub fn residual(&mut self, cbp: usize, whole: bool) -> Fault {
        let at = self.s.at;
        self.grid.qp[at] = self.qp as u8;
        self.counts = [[0; 40]; 3];

        if !self.has_residual(cbp, whole) {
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
        self.store_counts(at, planes, large);
        Some(())
    }
    fn store_counts(&mut self, at: usize, planes: usize, large: bool) {
        let counts = &mut self.grid.counts[at];
        for p in 0..planes {
            for y in 0..4 {
                counts[p * 16 + y * 4..][..4]
                    .copy_from_slice(&self.counts[p][cell(0, y)..cell(4, y)])
            }
        }
        let mut coded = crate::simd::nonzero_bytes(counts.first_chunk().unwrap());
        if large && !self.i.pps.cabac {
            // Interleaved parts of an 8x8 block count as one for the filter.
            for mask in [0x33, 0xcc, 0x3300, 0xcc00] {
                if coded & mask != 0 {
                    coded |= mask
                }
            }
        }
        self.grid.coded[at] = coded;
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

    fn dc_count(
        &mut self,
        (p, intra): (usize, bool),
        (category, blocks): (usize, usize),
        source: usize,
        put: impl FnMut(usize, i32),
    ) -> Option<usize> {
        if !self.i.pps.cabac {
            let near = if category == 3 {
                17 + usize::from(self.format == 2)
            } else {
                nearby(&self.counts[p], 12)
            };
            return vlc::block(&mut self.r[source], near, blocks, put);
        }
        let near =
            |m: Option<usize>| m.map_or(intra, |m| self.grid.cbp[m] >> (8 + p) & 1 != 0) as usize;
        let c = CODED_BASE[category] + near(self.s.left.map(|m| m[0])) + 2 * near(self.s.top);

        if self.e.bin(&mut self.ctx[c]) == 0 {
            return Some(0);
        }
        Some(
            self.e
                .block(&mut self.ctx, (category, self.s.field), blocks, put),
        )
    }

    fn chroma_residual(&mut self, cbp: usize, flags: &mut u16) -> Fault {
        let intra = self.kind & INTRA != 0;

        let settings = Chroma {
            intra,
            source: source(self.i.header.partitioned, intra),
            tall: self.format == 2,
            blocks: 4 * self.format,
            plain: self.lossless() || self.switching(),
        };
        for p in 1..3 {
            self.chroma_dc(p, settings, flags)?;
        }
        if cbp >= 32 {
            for p in 1..3 {
                self.chroma_ac(p, settings)?;
            }
        }
        Some(())
    }

    fn chroma_dc(&mut self, p: usize, settings: Chroma, flags: &mut u16) -> Fault {
        let Chroma {
            intra,
            source,
            tall,
            blocks,
            plain,
        } = settings;
        let pps = self.i.pps;
        let mut dc = [0; 8];
        let put = |i: usize, v: i32| dc[i & 7] = v;
        let n = self.dc_count((p, intra), (3, blocks), source, put)?;
        if n == 0 {
            return Some(());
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

        Some(())
    }

    fn chroma_ac(&mut self, p: usize, settings: Chroma) -> Fault {
        let Chroma {
            intra,
            source,
            blocks,
            plain,
            ..
        } = settings;
        let pps = self.i.pps;
        let scan = &SCAN4[self.s.field as usize];
        let q = self.chroma_quantizer(p);
        let four = &pps.scales.four[p + if intra { 0 } else { 3 }][q as usize % 6];
        let shift = (q / 6) as u32;
        let counts = &mut self.counts[p];
        for k in 0..blocks {
            let at = cell(k % 2, k / 2);
            let c = &mut self.coeffs[p * 256 + k * 16..][..16];
            let put = writer(c, scan, four, (1, plain, shift));
            counts[at] = if pps.cabac {
                let c = context(counts, at);
                if self.e.bin(&mut self.ctx[CODED_BASE[4] + c]) == 0 {
                    continue;
                }
                self.e.block(&mut self.ctx, (4, self.s.field), 15, put)
            } else {
                vlc::block(&mut self.r[source], nearby(counts, at), 15, put)?
            } as u8
        }
        Some(())
    }
}

#[test]
fn dequantization_respects_the_skipped_dc_and_block_rounding() {
    let mut small = [99; 16];
    writer(&mut small, &SCAN4[0], &[5; 16], (1, false, 2))(0, -2);
    assert_eq!(small[0], 99);
    assert_eq!(small[SCAN4[0][1] as usize], -2);
    let mut large = [0; 64];
    writer(&mut large, &SCAN8[1], &[5; 64], (0, false, 2))(2, 2);
    assert_eq!(large[SCAN8[1][2] as usize], 1);
    writer(&mut large, &SCAN8[1], &[5; 64], (0, true, 2))(2, -7);
    assert_eq!(large[SCAN8[1][2] as usize], -7);
}

#[test]
fn luma_mask_tracks_each_position_without_cancelling_high_counts() {
    let mut counts = [0; 16];
    for i in 0..16 {
        for count in [1, 16, 127, 128, 255] {
            counts[i] = count;
            assert_eq!(crate::simd::nonzero_bytes(&counts), 1 << i);
        }
        counts[i] = 0;
    }
    assert_eq!(crate::simd::nonzero_bytes(&counts), 0);
    assert_eq!(crate::simd::nonzero_bytes(&[1; 16]), u16::MAX);
}

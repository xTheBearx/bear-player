//! Decode end positions, magnitudes, signs and dequantized coefficients.
use super::*;

use super::super::symbol::Symbols;
struct Quantizer {
    dc_q: u32,
    ac_q: u32,
    matrix: Option<&'static [u8]>,
    shift: u32,
    low: i32,
    high: i32,
}

impl Quantizer {
    fn packed(&self, pos: usize, dc: bool, level: u32, negative: bool) -> i32 {
        let mut q = if dc { self.dc_q } else { self.ac_q };
        if let Some(m) = self.matrix {
            q = (q * m[pos] as u32 + 16) >> 5;
        }
        let v = ((level.wrapping_mul(q) & 0xffffff) >> self.shift) as i32;
        let v = if negative { -v } else { v }.clamp(self.low, self.high);
        v << 10 | pos as i32
    }
}

#[derive(Default)]
struct Counts {
    total: u32,
    category: u8,
    row_max: u16,
    count: usize,
}
impl Tile<'_, '_> {
    pub(super) fn read_levels(
        &mut self,
        plane: usize,
        tx: usize,
        tx_type: u8,
        [size_ctx, kind, dc_ctx]: [usize; 3],
    ) -> (u8, u8) {
        let class = match tx_type {
            10 | 12 | 14 => VERTICAL,
            11 | 13 | 15 => HORIZONTAL,
            _ => CLASS_2D,
        };
        let scan = &SCANS[class][tx][..];

        let eob = self.end_of_block(scan.len(), kind, size_ctx, class);
        let scan = &scan[..eob];

        self.magnitudes(scan, class, SCANS[class][tx].len(), [size_ctx, kind]);
        self.dequantize(scan, plane, (tx, tx_type), [kind, dc_ctx])
    }
    fn magnitudes(
        &mut self,
        scan: &[Entry],
        class: usize,
        length: usize,
        [size_ctx, kind]: [usize; 2],
    ) {
        let eob = scan.len();
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        let t = &mut *self.t.coeffs;
        let last = match eob - 1 {
            0 => 0,
            c if c <= length / 8 => 1,
            c if c <= length / 4 => 2,
            _ => 3,
        };
        let eob_cdf = &mut d.coeff_base_eob[size_ctx][kind][last];
        let base = &mut d.coeff_base[size_ctx][kind];
        let br = &mut d.coeff_br[size_ctx.min(3)][kind];
        let levels = &mut t.levels;
        let tables = Tables { eob_cdf, base, br };
        match class {
            CLASS_2D => read_magnitudes::<CLASS_2D>(sym, scan, levels, tables),
            HORIZONTAL => read_magnitudes::<HORIZONTAL>(sym, scan, levels, tables),
            _ => read_magnitudes::<VERTICAL>(sym, scan, levels, tables),
        }
    }

    fn end_of_block(&mut self, len: usize, kind: usize, size_ctx: usize, class: usize) -> usize {
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        let flat = (class != CLASS_2D) as usize;
        let point = 1 + match len.ilog2() {
            4 => sym.read(&mut d.eob_pt_16[kind][flat]),
            5 => sym.read(&mut d.eob_pt_32[kind][flat]),
            6 => sym.read(&mut d.eob_pt_64[kind][flat]),
            7 => sym.read(&mut d.eob_pt_128[kind][flat]),
            8 => sym.read(&mut d.eob_pt_256[kind][flat]),
            9 => sym.read(&mut d.eob_pt_512[kind]),
            _ => sym.read(&mut d.eob_pt_1024[kind]),
        };
        let mut eob = point;
        if point > 2 {
            let bits = point - 2;
            eob = (1 << bits) + 1;
            if sym.flag(&mut d.eob_extra[size_ctx][kind][point - 3]) {
                eob += 1 << (bits - 1);
            }
            eob += sym.literal(bits - 1);
        }

        eob.min(len)
    }

    fn quantizer(&self, plane: usize, tx: usize, tx_type: u8, kind: usize) -> Quantizer {
        // Signs, large values and dequantisation.
        let h = self.h;
        let segment = self.b.mi.segment as usize;
        let q = h.segment_q(segment, self.c.q);
        let index = |delta: i32| (q as i32 + delta).clamp(0, 255) as usize;
        let depth = self.s.depth;
        let table = (depth - 8) / 2;
        let dc_q = DC_Q[table][index(h.delta_q[plane][0])] as u32;
        let ac_q = AC_Q[table][index(h.delta_q[plane][1])] as u32;
        let matrix = match h.qm {
            Some(level) if level[plane] < 15 && tx_type < IDTX && !self.b.lossless => {
                Some(&MATRICES[level[plane]][kind][tx][..])
            }
            _ => None,
        };
        let pixels = TX_WIDTH_LOG2[tx] + TX_HEIGHT_LOG2[tx];
        let shift = (pixels > 8) as u32 + (pixels > 10) as u32;
        let (low, high) = (-(1 << (7 + depth)), (1 << (7 + depth)) - 1);
        Quantizer {
            dc_q,
            ac_q,
            matrix,
            shift,
            low,
            high,
        }
    }
    fn magnitude_sign(
        &mut self,
        c: usize,
        mut level: u32,
        [kind, dc_ctx]: [usize; 2],
    ) -> (u32, bool) {
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        let negative = if c == 0 {
            sym.flag(&mut d.dc_sign[kind][dc_ctx])
        } else {
            sym.bit() == 1
        };
        if level > 14 {
            let mut n = 0;
            while sym.bit() == 0 {
                n += 1;
                if n == 32 {
                    self.damaged = true;
                    break;
                }
            }
            level = (((1u64 << n) | sym.literal(n) as u64) as u32).wrapping_add(14) & 0xfffff;
        }
        (level, negative)
    }
    fn signed_levels(
        &mut self,
        scan: &[Entry],
        quantizer: &Quantizer,
        context: [usize; 2],
    ) -> Counts {
        let mut counts = Counts::default();
        for (c, e) in scan.iter().enumerate() {
            let level = self.t.coeffs.levels[e.level as usize] as u32;
            if level == 0 {
                continue;
            }
            let (level, negative) = self.magnitude_sign(c, level, context);
            if c == 0 && level > 0 {
                counts.category = if negative { 1 } else { 2 };
            }
            counts.total = counts.total.wrapping_add(level);
            counts.row_max = counts.row_max.max(e.level);
            let pos = e.pos as usize & 1023;

            self.t.coeffs.values[counts.count & 1023] =
                quantizer.packed(pos, c == 0, level, negative);
            counts.count += 1;
        }
        counts
    }
    fn dequantize(
        &mut self,
        scan: &[Entry],
        plane: usize,
        (tx, tx_type): (usize, u8),
        [kind, dc_ctx]: [usize; 2],
    ) -> (u8, u8) {
        let eob = scan.len();
        let quantizer = self.quantizer(plane, tx, tx_type, kind);
        let Counts {
            total,
            category,
            row_max,
            count,
        } = self.signed_levels(scan, &quantizer, [kind, dc_ctx]);
        let t = &mut *self.t.coeffs;
        let levels = &mut t.levels;
        let rows = row_max as usize / ROW + 1;
        levels[..rows * ROW].fill(0);
        let log = &mut self.t.log;
        log.values.extend_from_slice(&t.values[..count]);
        log.units.push(Unit {
            eob: eob as u16,
            count: count as u16,
            kind: tx_type,
            rows: rows as u8,
        });
        (total.min(63) as u8, category)
    }
}

struct Tables<'a> {
    eob_cdf: &'a mut [u16; 4],
    base: &'a mut [[u16; 5]; 42],
    br: &'a mut [[u16; 5]; 21],
}

impl Tables<'_> {
    fn base_level<const CLASS: usize>(
        &mut self,
        sym: &mut Symbols,
        around: [u8; 5],
        e: &Entry,
        c: usize,
    ) -> usize {
        let sum: u8 = around.iter().map(|&v| v.min(3)).sum();
        let ctx = if CLASS == CLASS_2D && c == 0 {
            0
        } else {
            (sum.div_ceil(2)).min(4) + e.base
        };
        sym.read(&mut self.base[ctx as usize])
    }
    fn extend(&mut self, sym: &mut Symbols, around: [u8; 5], e: &Entry, mut level: usize) -> usize {
        let sum = around[0] + around[1] + around[2];
        let cdf = &mut self.br[(sum.div_ceil(2).min(6) + e.br) as usize];
        for _ in 0..4 {
            let v = sym.read(cdf);
            level += v;
            if v < 3 {
                break;
            }
        }
        level
    }
}
/// Read the part of all levels coded with adaptive symbols, last one first.
#[inline(always)]
fn read_magnitudes<const CLASS: usize>(
    sym: &mut Symbols,
    scan: &[Entry],
    levels: &mut [u8; ROW * ROW + 4],
    mut tables: Tables,
) {
    // Neighbours that select the contexts; the first three also the second.
    let near: [usize; 5] = match CLASS {
        CLASS_2D => [1, ROW, ROW + 1, 2, 2 * ROW],
        HORIZONTAL => [1, ROW, 2, 3, 4],
        _ => [1, ROW, 2 * ROW, 3 * ROW, 4 * ROW],
    };
    let mut first = true;
    for (c, e) in scan.iter().enumerate().rev() {
        let at = e.level as usize;
        let window: &[u8; 4 * ROW + 1] = levels[at..][..4 * ROW + 1].try_into().unwrap();
        let around = near.map(|d| window[d]);
        let mut level = if first {
            first = false;
            1 + sym.read(tables.eob_cdf)
        } else {
            tables.base_level::<CLASS>(sym, around, e, c)
        };
        if level > 2 {
            level = tables.extend(sym, around, e, level);
        }
        levels[at] = level as u8;
    }
}

#[test]
fn packed_levels_keep_the_position_and_clip_after_scaling() {
    let q = Quantizer {
        dc_q: 8,
        ac_q: 4,
        matrix: Some(&[32, 16]),
        shift: 1,
        low: -16,
        high: 15,
    };
    assert_eq!(q.packed(0, true, 5, false), 15 << 10);
    assert_eq!(q.packed(1, false, 6, false), (6 << 10) | 1);
    assert_eq!(q.packed(1, false, 18, true), (-16 << 10) | 1);
}

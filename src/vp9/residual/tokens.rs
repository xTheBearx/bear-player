//! Decode VP9 coefficient tokens and their context probabilities.
use super::*;
use crate::range::Reader;
struct Model<'a> {
    probs: &'a [u8; 108],
    counts: &'a mut [[u32; 2]; 108],
    depth: usize,
    energy: &'a mut [u8; 1024],
    steps: [i32; 2],
    tx: usize,
}
impl Model<'_> {
    #[inline(always)]
    fn value(&mut self, r: &mut Reader, at: usize, pos: usize, step: i32) -> i32 {
        let Self {
            probs,
            counts,
            depth,
            energy,
            tx,
            ..
        } = self;
        let mut v = 1;
        energy[pos] = 1;
        if bit(r, probs[at + 2], &mut counts[at + 2]) {
            let p = &TAILS[probs[at + 2] as usize];
            (v, energy[pos]) = large(r, p, *depth);
        }
        let v = ((v as i64 * step as i64) >> (*tx == 3) as u32) as i32;
        if r.flag() { v.wrapping_neg() } else { v }
    }

    fn energy(&self, a: u16, b: u16) -> usize {
        (1 + self.energy[a as usize & 1023] as usize + self.energy[b as usize & 1023] as usize) >> 1
    }
    fn read(
        &mut self,
        r: &mut Reader,
        scan: &[[u16; 3]],
        mut ctx: usize,
        values: &mut [i32; 1024],
    ) -> usize {
        let bands = &BANDS[(self.tx > 0) as usize];
        let steps = self.steps;
        let mut check = true;
        for (i, &[pos, a, b]) in scan.iter().enumerate() {
            let pos = pos as usize & 1023;
            if i > 0 {
                ctx = self.energy(a, b);
            }
            let at = ((bands[i.min(21)] as usize * 6 + ctx) * 3).min(105);
            if check && !bit(r, self.probs[at], &mut self.counts[at]) {
                return i;
            }
            check = bit(r, self.probs[at + 1], &mut self.counts[at + 1]);
            if !check {
                self.energy[pos] = 0;
                continue;
            }
            values[pos] = self.value(r, at, pos, steps[usize::from(i > 0)]);
        }
        scan.len()
    }
}

fn context(t: &Tile, plane: usize, tx: usize, [x, y]: [usize; 2]) -> usize {
    let n = 1 << tx;
    let above = t.w.above.nonzero[plane][x..].iter().take(n);
    let above = above.fold(0, |a, b| a | b);
    let left = t.left.nonzero[plane][y..][..n].iter().fold(0, |a, b| a | b);
    (above + left) as usize
}
/// Read and scale the coefficients of a transform block. Returns the position
/// after the last one.
pub(super) fn tokens(t: &mut Tile, m: &Mi, block: Transform) -> usize {
    let Transform {
        plane,
        tx,
        kind,
        at,
    } = block;
    let ctx = context(t, plane, tx, at);
    let steps = t.h.steps[m.segment as usize & 7][(plane > 0) as usize];
    let base = ((tx * 2 + (plane > 0) as usize) * 2 + m.inter() as usize) * 108;
    let probs: &[u8; 108] = t.probs.coeff[base..][..108].try_into().unwrap();
    let counts: &mut [[u32; 2]; 108] = (&mut t.w.counts.coeff[base..][..108]).try_into().unwrap();
    let scan = &SCANS[tx][if kind == 3 { 0 } else { kind }][..];
    let values = &mut t.w.log.values[t.w.log.used..][..1024];
    let values: &mut [i32; 1024] = values.try_into().unwrap();
    // A copy can stay in registers.
    let mut reader = t.r.clone();

    let mut model = Model {
        probs,
        counts,
        depth: t.h.format.depth,
        energy: &mut t.w.energy,
        steps,
        tx,
    };
    let end = model.read(&mut reader, scan, ctx, values);
    t.r = reader;
    end
}

fn category(r: &mut Reader, p: &[u8; 8]) -> (usize, i32) {
    if !r.bit(p[3]) {
        if r.bit(p[4]) { (1, 7) } else { (0, 5) }
    } else if !r.bit(p[5]) {
        if r.bit(p[6]) { (3, 19) } else { (2, 11) }
    } else {
        if r.bit(p[7]) { (5, 67) } else { (4, 35) }
    }
}
/// Read a value above one, returning it and its class.
fn large(r: &mut Reader, p: &[u8; 8], depth: usize) -> (i32, u8) {
    if !r.bit(p[0]) {
        if !r.bit(p[1]) {
            return (2, 2);
        }
        return (3 + r.bit(p[2]) as i32, 3);
    }

    let (class, first) = category(r, p);
    let mut v = 0;
    if class == 5 {
        for _ in 8..depth {
            v = v * 2 + r.bit(255) as i32;
        }
    }
    for &p in EXTRA[class] {
        v = v * 2 + r.bit(p) as i32;
    }
    (first + v, if class < 2 { 4 } else { 5 })
}

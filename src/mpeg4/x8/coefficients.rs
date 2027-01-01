//! Windows X8 run codes, quantization and scan order.
use super::*;
/// Extra bits, whether they belong to the run, and the least run and level.
const LONG: [(u8, bool, u8, u8); 27] = [
    (3, true, 16, 0),
    (3, true, 24, 0),
    (2, true, 4, 1),
    (3, true, 8, 1),
    (5, true, 32, 0),
    (4, true, 16, 1),
    (2, false, 0, 4),
    (2, false, 0, 8),
    (2, false, 0, 12),
    (3, false, 0, 16),
    (3, false, 0, 24),
    (2, false, 1, 3),
    (3, false, 1, 7),
    (2, true, 16, 0),
    (2, true, 20, 0),
    (2, true, 24, 0),
    (2, true, 28, 0),
    (4, true, 32, 0),
    (4, true, 48, 0),
    (2, true, 4, 1),
    (3, true, 8, 1),
    (4, true, 16, 1),
    (2, false, 0, 4),
    (3, false, 0, 8),
    (4, false, 0, 16),
    (2, false, 1, 3),
    (3, false, 1, 7),
];
/// Pairs of a run and a level.
const PAIRS: [(u8, u8); 32] = [
    (2, 2),
    (3, 2),
    (3, 3),
    (5, 3),
    (2, 3),
    (4, 2),
    (4, 3),
    (6, 3),
    (2, 4),
    (5, 2),
    (3, 4),
    (7, 3),
    (2, 5),
    (6, 2),
    (4, 4),
    (8, 3),
    (2, 6),
    (7, 2),
    (3, 5),
    (5, 4),
    (2, 7),
    (8, 2),
    (4, 5),
    (6, 4),
    (2, 8),
    (9, 2),
    (3, 6),
    (7, 4),
    (2, 9),
    (10, 2),
    (4, 6),
    (8, 4),
];

fn short_run(i: usize) -> (usize, i32, bool) {
    let last = i > 22;
    let i = i % 23;
    let (run, level) = match i {
        ..16 => (i, 0),
        16..20 => (i - 16, 1),
        20..22 => (i - 20, 2),
        _ => (0, 3),
    };
    (run, level, last)
}

impl Picture {
    fn dc(&mut self, b: &mut Bits, mode: usize) -> Option<(i32, bool)> {
        let book = match self.dcs[mode] {
            Some(n) => n,
            None => *self.dcs[mode].insert(b.get(3)? + 8 * usize::from(self.quant < 13)),
        };
        let v = X8_DC[book].read(b)?;
        let (i, last) = (v % 17, v > 16);
        if i == 0 {
            return Some((0, last));
        }
        let n = i.div_ceil(2);
        let more = b.get(n - usize::from(n > 1))? as i32;
        let level = LEAST[i] + (more >> 1);
        Some((if more & 1 != 0 { -level } else { level }, last))
    }
    fn choose(&mut self, b: &mut Bits, mode: usize) -> Option<usize> {
        if self.runs[mode].is_none() {
            let base = 16 * usize::from(self.quant < 13) + 8 * (mode >> 1);
            self.runs[mode] = Some(base + b.get(3)?)
        }
        self.runs[mode]
    }
    /// Run, level less one and whether it is the last.
    fn run(&mut self, b: &mut Bits, book: usize) -> Option<(usize, i32, bool)> {
        let i = X8_RUNS[book].read(b)?;
        Some(match i {
            ..46 => short_run(i),
            46..73 => {
                let (n, runs, run, level) = LONG[i - 46];
                let more = b.get(n as usize)?;
                let (run, level) = (run as usize, level as i32);
                if runs {
                    (run + more, level, i > 58)
                } else {
                    (run, level + more as i32, i > 58)
                }
            }
            73 | 74 => {
                let (run, level) = PAIRS[b.get(5)?];
                (run as usize, level as i32, i == 74)
            }
            _ => {
                let level = b.get(if i == 75 { 4 } else { 7 })? as i32;
                (b.get(6)?, level, b.flag()?)
            }
        })
    }
    /// Read a block. Returns the number of coefficients and the DC level.
    pub(super) fn coefficients(
        &mut self,
        b: &mut Bits,
        k: usize,
        plan: &Plan,
        c: &mut Block,
    ) -> Option<(usize, i32)> {
        let mode = if k > 0 {
            2
        } else {
            usize::from(plan.count > 0)
        };
        let (dc, last) = self.dc(b, mode)?;
        if last {
            return Some((0, dc));
        }

        let n = self.ac(b, k, plan, c)?;
        Some((n, dc))
    }
    fn ac(&mut self, b: &mut Bits, k: usize, plan: &Plan, c: &mut Block) -> Option<usize> {
        let matrix = self.matrix && (k > 0 || plan.raw > 2);

        let (mode, most) = plan.run_mode(k);
        let mut book = self.choose(b, mode)?;
        let scan = plan.scan();
        let (mut n, mut at) = (0, 0);
        loop {
            n += 1;
            if n >= most {
                book = self.choose(b, 3)?
            }
            let (run, level, last) = self.run(b, book)?;
            at += run + 1;
            if at > 63 {
                return None;
            }
            let v = (level + 1) * 2 * self.quant + ((self.quant - 1) | 1);
            let v = if b.flag()? { -v } else { v };
            c[scan[at] as usize] = if matrix { (v * MATRIX[at]) >> 8 } else { v };
            if last {
                return Some(n);
            }
        }
    }
}
impl Plan {
    fn run_mode(&self, k: usize) -> (usize, usize) {
        match (k, self.raw, self.count) {
            (1.., ..) => (1, 64),
            (_, 5.., _) => (0, 64),
            (.., 2..) => (2, self.count),
            _ => (3, 64),
        }
    }
    fn scan(&self) -> &'static [u8; 64] {
        match self.turn {
            1 | 7 | 8 | 11 => &WMV_FROM_LEFT,
            3 | 4 | 5 | 10 => &WMV_FROM_ABOVE,
            _ => &WMV_INTER,
        }
    }
}
#[test]
fn short_runs_wrap_once_with_a_terminal_flag() {
    for code in 0..23 {
        let (run, level, last) = short_run(code);
        assert!(!last);
        assert_eq!(short_run(code + 23), (run, level, true));
    }
    assert_eq!(short_run(15), (15, 0, false));
    assert_eq!(short_run(16), (0, 1, false));
    assert_eq!(short_run(45), (0, 3, true));
}

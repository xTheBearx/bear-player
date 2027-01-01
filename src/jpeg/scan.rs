//! Sequential and progressive coefficient scans and restart handling.
use super::*;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    bits: u64,
    left: u32,
    /// Zero bits added after the end.
    extra: u32,
}
impl Reader<'_> {
    #[inline]
    fn fill(&mut self) {
        if self.left >= 32 {
            return;
        }
        if let Some(b) = self.data.get(self.pos..self.pos + 4) {
            let v = u32::from_be_bytes(b.try_into().unwrap());
            // Four bytes without a marker or escape.
            if (!v).wrapping_sub(0x0101_0101) & v & 0x8080_8080 == 0 {
                self.bits |= u64::from(v) << (32 - self.left);
                self.left += 32;
                self.pos += 4;
                return;
            }
        }
        while self.left <= 56 {
            match self.data.get(self.pos..) {
                Some([255, 0, ..]) => {
                    self.bits |= 255 << (56 - self.left);
                    self.pos += 2
                }
                Some([255, ..] | []) | None => self.extra += 8,
                Some(&[v, ..]) => {
                    self.bits |= u64::from(v) << (56 - self.left);
                    self.pos += 1
                }
            }
            self.left += 8
        }
    }
    #[inline]
    fn get(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.bits >> (64 - n);
        self.bits <<= n;
        self.left -= n;
        v as u32
    }
    fn bit(&mut self) -> bool {
        self.fill();
        self.get(1) != 0
    }
    // At most 16 bits, which leaves as many for a value.
    #[inline]
    fn symbol(&mut self, t: &Table) -> Option<usize> {
        self.fill();
        let (n, v) = t.fast[(self.bits >> (64 - FAST)) as usize];
        if n > 0 {
            self.get(n as u32);
            return Some(v as usize);
        }
        let v = (self.bits >> 48) as u32;
        let n = (1..=16).find(|&n| v < t.ends[n].0)?;
        let code = self.get(n as u32) as i32;
        t.symbols
            .get((code + t.ends[n].1) as usize)
            .map(|&v| v as usize)
    }
    #[inline]
    fn value(&mut self, n: usize) -> i32 {
        let v = self.get(n as u32) as i32;
        if n > 0 && v < 1 << (n - 1) {
            v + 1 - (1 << n)
        } else {
            v
        }
    }
    fn whole(&self) -> bool {
        self.left >= self.extra
    }
    /// Continue after the next restart marker and return its number.
    fn restart(&mut self) -> Option<usize> {
        let at = marker(self.data, self.pos)?;
        let n = self.data[at + 1];
        if !(0xd0..0xd8).contains(&n) {
            return None;
        }
        (self.pos, self.bits, self.left, self.extra) = (at + 2, 0, 0, 0);
        Some(n as usize & 7)
    }
}

type Band = (usize, usize, bool, u32);

fn spectral_band(progressive: bool, d: &[u8], n: usize) -> Option<Band> {
    let &[first, last, bits] = d.get(1 + 2 * n..4 + 2 * n)? else {
        return None;
    };
    let band = if progressive {
        let (first, last) = (first as usize, last as usize);
        if last > 63 || first > last || (first == 0) != (last == 0) || first > 0 && n > 1 {
            return None;
        }
        (first, last, bits >> 4 != 0, u32::from(bits & 15))
    } else {
        (0, 63, false, 0)
    };
    if band.3 > 13 {
        return None;
    }

    Some(band)
}

struct Scan {
    which: Vec<usize>,
    cols: usize,
    band: Band,
}
impl Scan {
    fn next(
        &self,
        r: &mut Reader,
        frame: &mut Frame,
        start: usize,
        interval: usize,
    ) -> Option<usize> {
        let Some(n) = r.restart() else {
            frame.damaged = true;
            return None;
        };
        // Later markers show how many intervals are missing.
        let lost = (n + 8 - (start / interval - 1) % 8) % 8;
        if lost > 0 {
            frame.damaged = true;
            if lost < 4 {
                return Some(start + lost * interval);
            }
        }
        Some(start)
    }
}
impl Decoder {
    fn components(&self, frame: &mut Frame, d: &[u8]) -> Option<Vec<usize>> {
        let n = *d.first()? as usize;
        if frame.parts.is_empty() || !(1..=4).contains(&n) {
            return None;
        }
        let mut which = vec![];
        for a in d.get(1..1 + 2 * n)?.as_chunks::<2>().0 {
            let i = frame.parts.iter().position(|c| c.id == a[0])?;
            let c = &mut frame.parts[i];
            (c.dc, c.ac) = ((a[1] >> 4) as usize & 3, 4 + (a[1] & 3) as usize);
            c.previous = 0;
            if c.steps.is_none() {
                c.steps = self.steps[c.quant]
            }
            c.steps?;
            if which.contains(&i) {
                return None;
            }
            which.push(i)
        }

        Some(which)
    }
    pub(super) fn scan(
        &self,
        frame: &mut Frame,
        d: &[u8],
        data: &[u8],
        pos: usize,
    ) -> Option<usize> {
        let which = self.components(frame, d)?;
        let n = which.len();
        let band = spectral_band(frame.progressive, d, n)?;
        let mut r = Reader {
            data,
            pos,
            bits: 0,
            left: 0,
            extra: 0,
        };
        // A scan of one component has no padding.
        let (cols, rows) = if n == 1 {
            frame.parts[which[0]].size
        } else {
            (frame.w.div_ceil(8 * frame.x), frame.h.div_ceil(8 * frame.y))
        };
        let total = cols * rows;
        let scan = Scan { which, cols, band };
        self.intervals(&mut r, frame, &scan, total);
        Some(r.pos)
    }
    fn intervals(&self, r: &mut Reader, frame: &mut Frame, scan: &Scan, total: usize) {
        let interval = if self.interval == 0 {
            total
        } else {
            self.interval
        };
        let mut start = 0;
        while start < total {
            let end = (start + interval).min(total);
            let mut run = 0;
            for unit in start..end {
                let at = (unit % scan.cols, unit / scan.cols);
                let good = self.read_unit((r, &mut run), frame, scan, at);
                if good.is_none() {
                    frame.damaged = true;
                    break;
                }
            }
            for &i in &scan.which {
                frame.parts[i].previous = 0
            }
            start = end;
            if start < total {
                let Some(next) = scan.next(r, frame, start, interval) else {
                    break;
                };
                start = next;
            }
        }
    }
    fn read_unit(
        &self,
        (r, run): (&mut Reader, &mut usize),
        frame: &mut Frame,
        scan: &Scan,
        at: (usize, usize),
    ) -> Option<()> {
        let n = scan.which.len();
        scan.which.iter().try_for_each(|&i| {
            let (c, progressive) = (&mut frame.parts[i], frame.progressive);
            let (x, y) = if n == 1 { (1, 1) } else { (c.x, c.y) };
            for k in 0..x * y {
                let block = (at.1 * y + k / x) * c.row + at.0 * x + k % x;
                if progressive {
                    self.refine(r, c, block, (scan.band, run))?
                } else {
                    self.block(r, c, block, frame.depth)?
                }
            }
            r.whole().then_some(())
        })
    }
    #[inline]
    fn block(&self, r: &mut Reader, c: &mut Component, at: usize, depth: usize) -> Option<()> {
        let (dc, ac) = (self.tables[c.dc].as_ref()?, self.tables[c.ac].as_ref()?);
        let steps = c.steps.as_ref()?;
        let n = r.symbol(dc)?;
        if n > 16 {
            return None;
        }
        c.previous = c.previous.wrapping_add(r.value(n));
        let mut a = [0i32; 64];
        a[0] = c.previous.wrapping_mul(steps[0]);
        let any = read_ac(r, ac, steps, &mut a)?;
        c.store(&mut a, at, depth, any);
        Some(())
    }

    fn dc(
        &self,
        r: &mut Reader,
        c: &mut Component,
        at: usize,
        (again, low): (bool, u32),
    ) -> Option<()> {
        let a = c.coefficients.get_mut(64 * at..64 * at + 64)?;
        let one = 1i16 << low;
        if again {
            if r.bit() {
                a[0] |= one
            }
        } else {
            let n = r.symbol(self.tables[c.dc].as_ref()?)?;
            if n > 16 {
                return None;
            }
            c.previous = c.previous.wrapping_add(r.value(n));
            a[0] = (c.previous << low) as i16
        }

        Some(())
    }
    // Annex G: first and following approximations of a band.
    fn refine(
        &self,
        r: &mut Reader,
        c: &mut Component,
        at: usize,
        ((first, last, again, low), run): (Band, &mut usize),
    ) -> Option<()> {
        if first == 0 {
            return self.dc(r, c, at, (again, low));
        }
        let a = c.coefficients.get_mut(64 * at..64 * at + 64)?;
        let ac = self.tables[c.ac].as_ref()?;
        progressive_ac(r, a, (ac, (first, last, again, low)), run)
    }
}
fn progressive_ac(
    r: &mut Reader,
    a: &mut [i16],
    (ac, (first, last, again, low)): (&Table, Band),
    run: &mut usize,
) -> Option<()> {
    let one = 1i16 << low;
    let mut i = first;
    while *run == 0 && i <= last {
        let token = r.symbol(ac)?;
        let (zeros, n) = (token >> 4, token & 15);
        if n == 0 && zeros < 15 {
            *run = (1 << zeros) + r.get(zeros as u32) as usize;
            break;
        }
        if !again {
            i = first_ac(r, a, i + zeros, (n, low))?;
            continue;
        }
        i = refine_ac(r, a, (i, last), (zeros, n, one))?;
    }
    if *run > 0 {
        *run -= 1;
        if again {
            correct_tail(r, a, (i, last), one);
        }
    }
    Some(())
}

fn first_ac(r: &mut Reader, a: &mut [i16], i: usize, (n, low): (usize, u32)) -> Option<usize> {
    if n > 0 {
        *a.get_mut(*Z.get(i)?)? = (r.value(n) << low) as i16;
    }
    Some(i + 1)
}
fn read_ac(r: &mut Reader, ac: &Table, steps: &[i32; 64], a: &mut [i32; 64]) -> Option<bool> {
    let mut i = 1;
    let mut any = false;
    while i < 64 {
        let token = r.symbol(ac)?;
        let n = token & 15;
        if n == 0 {
            if token != 0xf0 {
                break;
            }
            i += 16;
            continue;
        }
        i += token >> 4;
        if i > 63 {
            return None;
        }
        a[Z[i]] = r.value(n).wrapping_mul(steps[i]);
        any = true;
        i += 1
    }
    Some(any)
}
fn correct(r: &mut Reader, v: &mut i16, one: i16) {
    if r.bit() && *v & one == 0 {
        *v = v.wrapping_add(if *v > 0 { one } else { -one })
    }
}
fn refine_ac(
    r: &mut Reader,
    a: &mut [i16],
    (mut i, last): (usize, usize),
    (mut zeros, n, one): (usize, usize, i16),
) -> Option<usize> {
    let new = match n {
        0 => 0,
        1 if r.bit() => one,
        1 => -one,
        _ => return None,
    };
    while i <= last {
        let v = &mut a[Z[i]];
        i += 1;
        if *v != 0 {
            correct(r, v, one)
        } else if zeros == 0 {
            *v = new;
            break;
        } else {
            zeros -= 1
        }
    }

    Some(i)
}
fn correct_tail(r: &mut Reader, a: &mut [i16], (i, last): (usize, usize), one: i16) {
    for &k in &Z[i..=last] {
        if a[k] != 0 {
            correct(r, &mut a[k], one)
        }
    }
}

//! Decode the entropy-coded rows and reconstruct each independent FFV1 slice.
use super::*;
/// Two rows of samples with room for the neighbours outside.
struct Rows {
    above: Vec<i32>,
    row: Vec<i32>,
}
impl Rows {
    fn new(w: usize) -> Self {
        Self {
            above: vec![0; w + 3],
            row: vec![0; w + 3],
        }
    }
}
struct Run<'a> {
    index: &'a mut usize,
    count: i32,
    mode: u8,
}
impl Run<'_> {
    fn start(&mut self, b: &mut Bits, remaining: usize) -> Option<()> {
        let size = RUN[*self.index] as usize;
        if b.read(1)? == 1 {
            self.count = 1 << size;
            if self.count as usize <= remaining {
                *self.index = (*self.index + 1).min(40);
            }
        } else {
            self.count = b.read(size)? as i32;
            *self.index = self.index.saturating_sub(1);
            self.mode = 2;
        }
        Some(())
    }
    fn zero(&mut self, b: &mut Bits, remaining: usize) -> Option<bool> {
        if self.count == 0 && self.mode == 1 {
            self.start(b, remaining)?;
        }
        self.count -= 1;
        if self.count < 0 {
            self.mode = 0;
            self.count = 0;
            return Some(false);
        }
        Some(true)
    }
}

struct Line<'a> {
    c: &'a mut (usize, Probabilities, Vec<Mean>),
    set: &'a Set,
    steps: &'a Steps,
    bits: usize,
}
fn prediction([l, top, lt]: [i32; 3], signed: bool) -> i32 {
    // Samples of 16 bits were compared as signed numbers.
    let [l, top, lt] = if signed {
        [l, top, lt].map(|v| v as i16 as i32)
    } else {
        [l, top, lt]
    };
    let slope = l + top - lt;
    l.min(top).max(l.max(top).min(slope))
}
fn context(t: &Tables, (row, above): (&[i32], &[i32]), x: usize, more: bool) -> i32 {
    let (l, lt, top, rt) = (row[x - 1], above[x - 1], above[x], above[x + 1]);
    let step = |i: usize, v: i32| t[i][(v & 255) as usize] as i32;
    let mut context = step(0, l - lt) + step(1, lt - top) + step(2, top - rt);
    if more {
        // The row still holds the one before the last.
        context += step(3, row[x - 2] - l) + step(4, row[x] - top)
    }
    context
}
impl Line<'_> {
    fn difference(
        &mut self,
        source: &mut Source,
        run: &mut Run,
        context: i32,
        remaining: usize,
    ) -> Option<i32> {
        let place = context.unsigned_abs() as usize;

        match source {
            Source::Range(r) => r.signed(self.c.1.get_mut(place)?, self.steps),
            Source::Golomb(b) => {
                if context == 0 && run.mode == 0 {
                    run.mode = 1;
                }
                let coding_run = run.mode > 0;
                if coding_run && run.zero(b, remaining)? {
                    return Some(0);
                }
                let d = self.c.2.get_mut(place)?.read(b, self.bits)?;
                Some(d + i32::from(coding_run && d >= 0))
            }
        }
    }
    /// Decode a row. The buffers hold two samples before the first.
    #[inline(always)]
    fn decode(&mut self, source: &mut Source, rows: &mut Rows, index: &mut usize) -> Option<()> {
        let bits = self.bits;
        std::mem::swap(&mut rows.above, &mut rows.row);
        let n = rows.row.len();
        let (above, row) = (&mut rows.above[..n], &mut rows.row[..n]);
        let end = n - 1;
        above[end] = above[end - 1];
        row[1] = above[2];
        let set = self.set;
        let t = &set.tables;
        let more = t[3][127] != 0 || t[4][127] != 0;
        let mask = (1 << bits) - 1;
        let signed = bits == 16 && matches!(source, Source::Range(_));
        let mut run = Run {
            index,
            count: 0,
            mode: 0,
        };
        for x in 2..end {
            let context = context(t, (row, above), x, more);
            let diff = self.difference(source, &mut run, context, end - x)?;
            let diff = if context < 0 { -diff } else { diff };

            let guess = prediction([row[x - 1], above[x], above[x - 1]], signed);
            row[x] = (guess + diff) & mask
        }
        Some(())
    }
}

impl Slice {
    fn header(&mut self, s: &Setup, r: &mut Range, [w, h]: [usize; 2]) -> Option<[usize; 3]> {
        let kinds = 2 + s.alpha as usize;
        let mut sets = [0; 3];
        self.area = [0, 0, w, h];
        if s.version > 2 {
            let state = &mut [128; 32];
            let mut next = || r.number(state, &s.steps);
            let [x, y] = [next()?, next()?];
            let [right, bottom] = [x + next()? + 1, y + next()? + 1];
            if right > s.grid[0] || bottom > s.grid[1] {
                return None;
            }
            for set in &mut sets[..kinds] {
                *set = next()?;
                if *set >= s.sets.len() {
                    return None;
                }
            }
            // Fields and the shape of a pixel.
            for _ in 0..3 {
                next()?;
            }
            self.area = slice_area([w, h], s.grid, [x, y, right, bottom]);
        }
        let [_, _, w, h] = self.area;
        if w == 0 || h == 0 {
            return None;
        }
        Some(sets)
    }
    fn prepare(&mut self, s: &Setup, key: bool, sets: [usize; 3]) -> Option<()> {
        let kinds = 2 + s.alpha as usize;
        if key {
            self.contexts.resize(kinds, Default::default());
            for (c, &i) in self.contexts.iter_mut().zip(&sets) {
                let first = &s.sets[i].first;
                c.0 = i;
                if s.golomb {
                    c.2.clear();
                    c.2.resize(first.len(), FRESH)
                } else {
                    c.1.clone_from(first)
                }
            }
        } else if self.contexts.iter().zip(&sets).any(|(c, i)| c.0 != *i) {
            return None;
        }
        Some(())
    }
    pub(super) fn decode(
        &mut self,
        s: &Setup,
        key: bool,
        size: [usize; 2],
        mut r: Range,
    ) -> Option<()> {
        let sets = self.header(s, &mut r, size)?;
        self.prepare(s, key, sets)?;
        let [_, _, w, h] = self.area;
        let mut source = if s.golomb {
            if s.version > 2 && s.micro > 1 {
                r.bit(&mut 129, &s.steps);
            }
            Source::Golomb(Bits::new(r.data.get(r.pos - 1..)?))
        } else {
            Source::Range(&mut r)
        };
        self.out.resize(s.planes(), vec![]);
        if s.rgb {
            self.rgb(s, &mut source, w, h)?;
        } else {
            self.planar(s, &mut source, w, h)?;
        }
        let good = match source {
            Source::Range(r) => !r.over(),
            Source::Golomb(_) => true,
        };
        good.then_some(())
    }

    fn rgb(&mut self, s: &Setup, source: &mut Source, w: usize, h: usize) -> Option<()> {
        let mut lines: Vec<_> = (0..s.planes()).map(|_| Rows::new(w)).collect();
        let mut run = 0;
        self.out.iter_mut().for_each(|o| o.clear());
        for _ in 0..h {
            for (p, rows) in lines.iter_mut().enumerate() {
                let c = &mut self.contexts[p.div_ceil(2)];
                let set = &s.sets[c.0];
                let mut line = Line {
                    c,
                    set,
                    steps: &s.steps,
                    bits: s.depth + 1,
                };
                line.decode(source, rows, &mut run)?;
            }
            self.convert(s, &lines, w);
        }
        Some(())
    }
    fn convert(&mut self, s: &Setup, lines: &[Rows], w: usize) {
        let offset = 1 << s.depth;
        // The green and blue planes are exchanged at some depths.
        let swap = (9..=15).contains(&s.depth) && !s.alpha;
        let [green, blue, red] = [0, 1, 2].map(|p: usize| &lines[p].row[2..2 + w]);
        for ((&y, &b), &r) in green.iter().zip(blue).zip(red) {
            let (b, r) = (b - offset, r - offset);
            let g = y - ((b + r) >> 2);
            let (mut b, r) = (b + g, r + g);
            let mut g = g;
            if swap {
                std::mem::swap(&mut g, &mut b)
            }
            for (o, v) in self.out.iter_mut().zip([g, b, r]) {
                o.push(v as u16)
            }
        }
    }
    fn planar(&mut self, s: &Setup, source: &mut Source, w: usize, h: usize) -> Option<()> {
        for p in 0..s.planes() {
            let [w, h] = s.size(p, w, h);
            // Planes without colour come right before transparency.
            let kind = if p == 0 {
                0
            } else if !s.chroma || p == 3 {
                2
            } else {
                1
            };
            let c = &mut self.contexts[kind];
            let set = &s.sets[c.0];
            let mut rows = Rows::new(w);
            let mut run = 0;
            let out = &mut self.out[p];
            out.clear();
            let mut line = Line {
                c,
                set,
                steps: &s.steps,
                bits: s.depth,
            };
            for _ in 0..h {
                line.decode(source, &mut rows, &mut run)?;
                out.extend(rows.row[2..2 + w].iter().map(|&v| v as u16))
            }
        }
        Some(())
    }
}

fn slice_area(
    [w, h]: [usize; 2],
    grid: [usize; 2],
    [x, y, right, bottom]: [usize; 4],
) -> [usize; 4] {
    let at = |v: usize, all: usize, n: usize| v * all / n;
    let (x0, y0) = (at(x, w, grid[0]), at(y, h, grid[1]));
    [
        x0,
        y0,
        at(right, w, grid[0]) - x0,
        at(bottom, h, grid[1]) - y0,
    ]
}
#[test]
fn odd_grids_cover_every_pixel_without_overlap() {
    assert_eq!(slice_area([5, 7], [2, 2], [0, 0, 1, 1]), [0, 0, 2, 3]);
    assert_eq!(slice_area([5, 7], [2, 2], [1, 1, 2, 2]), [2, 3, 3, 4]);
}
#[test]
fn signed_prediction_crosses_the_sixteen_bit_boundary() {
    assert_eq!(prediction([65535, 1, 1], true), -1);
    assert_eq!(prediction([65535, 1, 1], false), 65535);
}

//! CFF Type 2 charstring interpreter for the caption rasterizer.
use super::data::{entry, long, short, signed};
use super::outlines::{Pen, Point};

const COMMANDS: usize = 100_000;
/// Runs the drawing commands of a glyph.
pub(super) struct Run<'a> {
    pub(super) b: &'a [u8],
    /// The local and the global subroutines.
    pub(super) lists: [Option<usize>; 2],
    pub(super) stack: Vec<f32>,
    pub(super) stems: usize,
    pub(super) at: Point,
    pub(super) commands: usize,
}
impl Run<'_> {
    fn line(&mut self, x: f32, y: f32, pen: &mut Pen) -> Option<()> {
        self.at = [self.at[0] + x, self.at[1] + y];
        pen.line(self.at)
    }
    fn curve(&mut self, d: [f32; 6], pen: &mut Pen) -> Option<()> {
        let a = [self.at[0] + d[0], self.at[1] + d[1]];
        let b = [a[0] + d[2], a[1] + d[3]];
        self.at = [b[0] + d[4], b[1] + d[5]];
        pen.cubic(a, b, self.at)
    }
    fn start(&mut self, x: f32, y: f32, pen: &mut Pen) -> Option<()> {
        pen.close();
        self.at = [self.at[0] + x, self.at[1] + y];
        self.stack.clear();
        pen.start(self.at)
    }
    /// Says whether the glyph has ended.
    pub(super) fn run(&mut self, code: &[u8], depth: usize, pen: &mut Pen) -> Option<bool> {
        let mut i = 0;
        while let Some(&op) = code.get(i) {
            i += 1;
            self.commands += 1;
            if self.commands > COMMANDS {
                return None;
            }

            if matches!(op, 28 | 32..=255) {
                self.push_number(op, code, &mut i)?;
                continue;
            }
            if let 10 | 29 = op {
                if self.subroutine(op, depth, pen)? {
                    return Some(true);
                }
                continue;
            }
            if op == 11 {
                return Some(false);
            }
            if op == 14 {
                self.stack.clear();
                return Some(true);
            }
            self.command(op, code, &mut i, pen)?;
        }
        Some(false)
    }
    fn command(&mut self, op: u8, code: &[u8], i: &mut usize, pen: &mut Pen) -> Option<()> {
        let s = std::mem::take(&mut self.stack);
        let n = s.len();
        match op {
            1 | 3 | 18 | 23 => self.stems += n / 2,
            19 | 20 => {
                self.stems += n / 2;
                *i += self.stems.div_ceil(8)
            }

            12 => {
                self.flex(*code.get(*i)?, &s, pen)?;
                *i += 1;
            }
            _ => self.draw(op, &s, pen)?,
        }
        Some(())
    }
    fn push_number(&mut self, op: u8, code: &[u8], offset: &mut usize) -> Option<()> {
        let mut i = *offset;
        let number = match op {
            28 => {
                i += 2;
                Some(signed(code, i - 2)?)
            }
            32..=246 => Some(op as f32 - 139.),
            247..=250 => {
                i += 1;
                Some((op as f32 - 247.) * 256. + *code.get(i - 1)? as f32 + 108.)
            }
            251..=254 => {
                i += 1;
                Some((251. - op as f32) * 256. - *code.get(i - 1)? as f32 - 108.)
            }
            255 => {
                i += 4;
                Some(long(code, i - 4)? as u32 as i32 as f32 / 65536.)
            }
            _ => None,
        }?;
        *offset = i;
        if self.stack.len() >= 513 {
            return None;
        }
        self.stack.push(number);

        Some(())
    }
    fn subroutine(&mut self, op: u8, depth: usize, pen: &mut Pen) -> Option<bool> {
        let list = self.lists[(op == 29) as usize]?;
        let bias = match short(self.b, list)? {
            0..1240 => 107.,
            1240..33900 => 1131.,
            _ => 32768.,
        };
        let n = self.stack.pop()? + bias;
        if n < 0. || depth >= 10 {
            return None;
        }

        self.run(entry(self.b, list, n as usize)?, depth + 1, pen)
    }
    fn draw(&mut self, op: u8, s: &[f32], pen: &mut Pen) -> Option<()> {
        let n = s.len();
        match op {
            // The width of the glyph may stand before the first numbers.
            21 => self.start(*s.get(n.checked_sub(2)?)?, s[n - 1], pen)?,
            22 => self.start(*s.last()?, 0., pen)?,
            4 => self.start(0., *s.last()?, pen)?,
            5 => self.lines(s, pen)?,
            6 | 7 => self.axis_lines(op, s, pen)?,
            8 | 24 => self.curves(op, s, pen)?,
            25 => {
                let (lines, last) = s.split_at(n.checked_sub(6)?);
                self.lines(lines, pen)?;
                self.curve(last.try_into().ok()?, pen)?
            }

            26 | 27 => self.axis_curves(op, s, pen)?,
            30 | 31 => self.alternating_curves(op, s, pen)?,
            _ => (),
        }
        Some(())
    }
    fn lines(&mut self, s: &[f32], pen: &mut Pen) -> Option<()> {
        for v in s.as_chunks::<2>().0.iter() {
            self.line(v[0], v[1], pen)?
        }
        Some(())
    }
    fn axis_lines(&mut self, op: u8, s: &[f32], pen: &mut Pen) -> Option<()> {
        for (k, &v) in s.iter().enumerate() {
            if (k % 2 == 0) == (op == 6) {
                self.line(v, 0., pen)?
            } else {
                self.line(0., v, pen)?
            }
        }
        Some(())
    }
    fn curves(&mut self, op: u8, s: &[f32], pen: &mut Pen) -> Option<()> {
        let n = s.len();
        for v in s.as_chunks::<6>().0.iter() {
            self.curve(*v, pen)?
        }
        if op == 24 && n % 6 == 2 {
            self.line(s[n - 2], s[n - 1], pen)?
        }
        Some(())
    }
    fn axis_curves(&mut self, op: u8, s: &[f32], pen: &mut Pen) -> Option<()> {
        let n = s.len();
        let (mut side, rest) = match n % 4 {
            1 => (s[0], &s[1..]),
            _ => (0., s),
        };
        for v in rest.as_chunks::<4>().0.iter() {
            let side = std::mem::take(&mut side);
            self.curve(
                if op == 26 {
                    [side, v[0], v[1], v[2], 0., v[3]]
                } else {
                    [v[0], side, v[1], v[2], v[3], 0.]
                },
                pen,
            )?
        }
        Some(())
    }
    fn alternating_curves(&mut self, op: u8, s: &[f32], pen: &mut Pen) -> Option<()> {
        let n = s.len();
        let mut across = op == 31;
        let count = n / 4;
        for (k, v) in s.as_chunks::<4>().0.iter().enumerate() {
            let last = if k + 1 == count && n % 4 == 1 {
                s[n - 1]
            } else {
                0.
            };
            self.curve(
                if across {
                    [v[0], 0., v[1], v[2], last, v[3]]
                } else {
                    [0., v[0], v[1], v[2], v[3], last]
                },
                pen,
            )?;
            across = !across
        }
        Some(())
    }
    fn flex(&mut self, op: u8, s: &[f32], pen: &mut Pen) -> Option<()> {
        let v = |k: usize| s.get(k).copied().unwrap_or(0.);
        let (a, b) = match op {
            34 => (
                [v(0), 0., v(1), v(2), v(3), 0.],
                [v(4), 0., v(5), -v(2), v(6), 0.],
            ),
            35 => (
                [v(0), v(1), v(2), v(3), v(4), v(5)],
                [v(6), v(7), v(8), v(9), v(10), v(11)],
            ),
            36 => (
                [v(0), v(1), v(2), v(3), v(4), 0.],
                [v(5), 0., v(6), v(7), v(8), -(v(1) + v(3) + v(7))],
            ),
            37 => Self::flex_one(v),
            // Arithmetic, which fonts do not use.
            _ => return None,
        };
        self.curve(a, pen)?;
        self.curve(b, pen)
    }
    fn flex_one(v: impl Fn(usize) -> f32) -> ([f32; 6], [f32; 6]) {
        let x = v(0) + v(2) + v(4) + v(6) + v(8);
        let y = v(1) + v(3) + v(5) + v(7) + v(9);
        let [ex, ey] = if x.abs() > y.abs() {
            [v(10), -y]
        } else {
            [-x, v(10)]
        };
        (
            [v(0), v(1), v(2), v(3), v(4), v(5)],
            [v(6), v(7), v(8), v(9), ex, ey],
        )
    }
}

#[cfg(test)]
fn interpreter() -> Run<'static> {
    Run {
        b: &[],
        lists: [None, None],
        stack: vec![],
        stems: 0,
        at: [0., 0.],
        commands: 0,
    }
}
#[test]
fn glyph_numbers_preserve_sign_and_limit_operands() {
    let mut run = interpreter();
    let mut pen = Pen::new(1.);
    assert_eq!(
        run.run(
            &[28, 255, 250, 247, 2, 251, 2, 255, 0, 1, 128, 0, 11],
            0,
            &mut pen
        ),
        Some(false)
    );
    assert_eq!(run.stack, [-6., 110., -110., 1.5]);
    assert_eq!(run.run(&[21, 140, 141, 5, 14], 0, &mut pen), Some(true));
    assert_eq!(run.at, [-109., 3.5]);
    for code in [&[28, 0][..], &[247], &[255, 1, 0], &[12], &[139; 514]] {
        assert_eq!(run.run(code, 0, &mut pen), None);
    }
}

#[test]
fn mask_skips_and_alternating_axes_leave_the_pen_at_the_endpoint() {
    let mut run = interpreter();
    let mut pen = Pen::new(1.);
    // The first 14 is the mask byte, the second is endchar.
    let code = [
        139, 140, 19, 14, 139, 139, 21, 141, 142, 143, 6, 140, 141, 142, 143, 144, 31, 14,
    ];
    assert_eq!(run.run(&code, 0, &mut pen), Some(true));
    assert_eq!(run.stems, 1);
    assert_eq!(run.at, [14., 10.]);
    assert_eq!(run.commands, code.len() - 1);
    assert!(run.stack.is_empty());
}

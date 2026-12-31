//! Addressing and skip state for one H.264 slice (section 7.3.4).
use super::*;

#[derive(Default)]
struct Skips {
    // CAVLC macroblocks still to skip, or None before the run was read.
    run: Option<usize>,
    // In CABAC the second skip flag may be read at the start of the pair.
    ahead: Option<bool>,
}

#[derive(Clone, Copy)]
struct Position {
    x: usize,
    y: usize,
    first: bool,
}

impl<P: Sample> Slice<'_, '_, P> {
    /// Decode every macroblock of the slice. Returns the number of decoded
    /// macroblocks and whether the data was valid to its end.
    pub fn run(&mut self) -> (usize, bool) {
        let h = self.i.header;
        let field = h.field();
        let total = self.cols * self.i.sps.rows / if field { 2 } else { 1 };
        let mut addr = h.first << self.mbaff as usize;
        let cabac = self.i.pps.cabac;
        if cabac {
            let r = &mut self.r[0];
            self.e = Engine::new(r.data, r.pos.div_ceil(8));
            self.ctx = *models(h.model, h.qp)
        }
        let mut done = 0;
        let mut state = Skips::default();
        while addr < total {
            let Some((pos, skip)) = self.decode_one(addr, total, &mut state) else {
                return (done, false);
            };
            done += 1;
            if !self.publish_row(pos.y) {
                return (done, false);
            }

            if self.ended(pos, skip, &state) {
                break;
            }
            addr = self.next_address(addr, total);
        }
        (done, self.good)
    }
    fn decode_one(
        &mut self,
        addr: usize,
        total: usize,
        state: &mut Skips,
    ) -> Option<(Position, bool)> {
        let pos = self.position(addr)?;
        let skip = self.skipped(pos, state, total - addr)?;
        self.decode_at(pos, skip).then_some((pos, skip))
    }
    fn ended(&mut self, pos: Position, skip: bool, state: &Skips) -> bool {
        if self.i.pps.cabac {
            (!self.mbaff || !pos.first) && self.e.terminate()
        } else {
            (!skip || state.run == Some(0)) && !self.r[0].more()
        }
    }
    fn next_address(&self, mut addr: usize, total: usize) -> usize {
        addr += 1;
        if let Some(map) = self.i.groups {
            let own = map[addr - 1];
            while addr < total && map[addr] != own {
                addr += 1
            }
        }
        addr
    }
    fn coordinates(&self, addr: usize) -> (usize, usize) {
        let h = self.i.header;
        let field = h.field();
        if self.mbaff {
            (addr / 2 % self.cols, addr / 2 / self.cols * 2 + addr % 2)
        } else {
            let row = addr / self.cols;
            (
                addr % self.cols,
                if field {
                    row * 2 + (h.side == 2) as usize
                } else {
                    row
                },
            )
        }
    }
    fn position(&mut self, addr: usize) -> Option<Position> {
        let field = self.i.header.field();
        let (x, y) = self.coordinates(addr);
        let first = !self.mbaff || addr % 2 == 0;
        self.s.field = field || self.s.field && self.mbaff;
        if self.mbaff && first {
            self.s.field = self.inferred(x, y)
        }
        self.locate(x, y);
        // The motion data of a field pair can be read by the other field.
        if self.motion.slice[self.s.at] != 0 {
            // A repeated macroblock means damage or a redundant copy.
            self.good = false;
            if self.follow.is_some() {
                return None;
            }
        }

        Some(Position { x, y, first })
    }
    fn remaining_run(&mut self, state: &Skips, remaining: usize) -> Option<usize> {
        let left = match state.run {
            Some(n) => n,
            None => {
                let n = self.r[0].ue() as usize;
                if n > remaining {
                    return None;
                }
                n
            }
        };
        Some(left)
    }
    fn skipped(&mut self, pos: Position, state: &mut Skips, remaining: usize) -> Option<bool> {
        if self.i.header.kind.intra() {
            return Some(false);
        }
        if self.i.pps.cabac {
            return Some(self.cabac_skip(pos, state));
        }
        let Position { x, y, first } = pos;
        let left = self.remaining_run(state, remaining)?;
        let skip = left > 0;
        state.run = if skip { Some(left - 1) } else { None };
        if left == 1 && self.mbaff && first && self.r[0].more() {
            self.s.field = self.r[0].flag();
            self.locate(x, y)
        }

        Some(skip)
    }
    fn cabac_skip(&mut self, pos: Position, state: &mut Skips) -> bool {
        let Position { x, y, first } = pos;
        let skip = match state.ahead.take() {
            Some(v) => v,
            None => self.skip_flag(),
        };
        if skip && self.mbaff && first {
            // The field flag of a pair follows the second skip
            // flag, but already affects the first macroblock.
            self.mark(SKIP);
            self.locate(x, y + 1);
            let next = self.skip_flag();
            state.ahead = Some(next);
            self.motion.slice[self.s.at - self.cols] = 0;
            self.locate(x, y);
            if !next {
                self.s.field = self.field_flag();
                self.locate(x, y)
            }
        }

        skip
    }
    fn decode_at(&mut self, pos: Position, skip: bool) -> bool {
        let Position { x, y, first } = pos;
        let cabac = self.i.pps.cabac;
        let ok = if skip {
            self.skip()
        } else {
            if self.mbaff && first {
                self.s.field = if cabac {
                    self.field_flag()
                } else {
                    self.r[0].flag()
                };
                self.locate(x, y)
            }
            self.macroblock()
        };
        let over = if cabac {
            self.e.over()
        } else {
            self.r.iter().any(Reader::over)
        };
        if ok.is_none() || over {
            self.motion.slice[self.s.at] = 0;
            self.coeffs.fill(0);
            return false;
        }

        true
    }
    fn publish_row(&mut self, y: usize) -> bool {
        if let Some(f) = &mut self.follow
            && f.trail.step(y)
        {
            f.trail.publish(self.motion, self.cols, f.pic);
            let filter = Filter {
                planes: self.planes,
                motion: self.motion,
                grid: self.grid,
                cols: self.cols,
                rows: self.i.sps.rows,
                side: self.i.header.side,
                mbaff: self.mbaff,
                format: self.format,
                luma: 0,
                depth: self.i.sps.depth,
            };
            f.trail.advance(filter, f.pic);
            if f.stop.load(Ordering::Relaxed) {
                return false;
            }
        }

        true
    }
}

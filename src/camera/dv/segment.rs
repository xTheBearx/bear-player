//! Read shared DV coefficient data and retry damaged segments separately.
use super::*;

/// Bits that may end anywhere. Zeros follow in the data.
struct Run<'a> {
    data: &'a [u8],
    pos: usize,
    end: usize,
}
impl Run<'_> {
    fn window(&self) -> u64 {
        let mut b = [0; 8];
        if let Some(rest) = self.data.get(self.pos / 8..) {
            let n = rest.len().min(8);
            b[..n].copy_from_slice(&rest[..n])
        }
        u64::from_be_bytes(b) << (self.pos % 8)
    }
}
/// Space left over by finished blocks.
struct Pool {
    data: [u8; 408],
    end: usize,
}
impl Pool {
    fn new() -> Self {
        Self {
            data: [0; 408],
            end: 0,
        }
    }
    fn take(&mut self, from: &mut Run) {
        while from.pos < from.end {
            let n = (from.end - from.pos).min(48);
            let word = from.window() >> (64 - n) << (64 - n) >> (self.end % 8);
            let at = self.end / 8;
            for (o, v) in self.data[at..].iter_mut().zip(word.to_be_bytes()) {
                *o |= v
            }
            self.end += n;
            from.pos += n
        }
    }
    fn run(&self) -> Run<'_> {
        Run {
            data: &self.data,
            pos: 0,
            end: self.end,
        }
    }
}
/// A block whose coefficients may continue in the space of others.
struct Cell<'a> {
    at: usize,
    /// Beginning of a word that was cut in two, and its length.
    rest: u64,
    held: usize,
    factors: &'a [i32; 64],
    fields: bool,
}
/// Position after the end mark, unlike that of a block with too many values.
pub(super) const DONE: usize = 127;
impl Cell<'_> {
    fn read(&mut self, b: &mut Run, block: &mut dct::Block) {
        let codes = &*CODES;
        let scan = if self.fields { &FIELDS } else { &dct::ZIGZAG };
        loop {
            let word = self.rest | b.window() >> self.held;
            let (n, run, level) = match codes.short[(word >> 54) as usize] {
                (0, ..) => codes.long[(word >> 48) as usize],
                v => v,
            };
            let have = self.held + b.end - b.pos;
            if n as usize > have {
                self.rest = word;
                self.held = have;
                b.pos = b.end;
                return;
            }
            b.pos += n as usize - self.held;
            (self.rest, self.held) = (0, 0);
            self.at += run as usize + 1;
            if self.at >= 64 {
                return;
            }
            let v = (level as i32).wrapping_mul(self.factors[self.at]);
            let k = scan[self.at];
            block[(k % 8 * 8 + k / 8) as usize] = (v.wrapping_add(1 << 13) >> 14) as i16
        }
    }
    fn open(&self) -> bool {
        self.at < 64
    }
    fn damaged(&self) -> bool {
        (64..DONE).contains(&self.at)
    }
}
/// Five macroblocks that share their space.
pub(super) struct Segment {
    pub(super) blocks: Vec<[u8; 64]>,
    /// High definition with separate fields.
    pub(super) fields: [bool; 5],
    pub(super) lost: [bool; 5],
}

/// Damage and field flags must survive the retry without shared data.
#[derive(Default)]
struct Status {
    apart: bool,
    spoiled: [bool; 5],
    fields: [bool; 5],
}

pub(super) fn segment(s: System, table: &[[i32; 64]], b: &[u8]) -> Segment {
    let count = s.blocks();
    let mut out = Segment {
        blocks: vec![[0; 64]; 5 * count],
        fields: [false; 5],
        lost: [false; 5],
    };
    let status = |m: usize| b[80 * m + 3] >> 4;
    for m in 0..5 {
        // Marked by the recorder as unusable, or never written.
        out.lost[m] = status(m) & 7 == 7 || b[80 * m..][..4] == [0; 4]
    }

    let mut state = Status {
        apart: (0..5).any(|m| status(m) == 14 || status(m) != status(0)),
        ..Status::default()
    };

    let mut decoded = state.decode(s, table, b);
    // After an error blocks keep to their own space.
    if state.apart {
        decoded = state.decode(s, table, b)
    }
    let (blocks, cells) = decoded;
    out.fields = state.fields;
    out.transform(&blocks, &cells);
    out
}
impl Segment {
    fn transform(&mut self, blocks: &[dct::Block], cells: &[Cell]) {
        for ((c, cell), o) in blocks.iter().zip(cells).zip(&mut self.blocks) {
            let mut wide = [0; 64];
            if cell.fields {
                dct::fields(c, &mut wide)
            } else {
                dct::store::<{ dct::EIGHT }>(c, 0, &mut wide, 8, 0, 255)
            }
            *o = wide.map(|v| v as u8)
        }
    }
}

impl Status {
    fn decode<'a>(
        &mut self,
        s: System,
        table: &'a [[i32; 64]],
        b: &[u8],
    ) -> (Vec<dct::Block>, Vec<Cell<'a>>) {
        let count = s.blocks();
        let mut blocks = vec![[0i16; 64]; 5 * count];
        let mut cells: Vec<Cell> = Vec::with_capacity(5 * count);
        let mut shared = Pool::new();
        for m in 0..5 {
            let dest = &mut blocks[m * count..][..count];
            let pool = self.macroblock((s, table), (&b[80 * m..][..80], m), dest, &mut cells);
            if self.spoiled[m] {
                continue;
            }
            self.finish(m, (&mut cells[m * count..], dest), pool.run(), &mut shared);
        }
        let mut run = shared.run();
        for (cell, block) in cells.iter_mut().zip(&mut blocks) {
            if cell.open() && run.pos < run.end && !self.apart {
                cell.read(&mut run, block)
            }
            self.apart |= cell.damaged()
        }

        (blocks, cells)
    }
    fn macroblock<'a>(
        &mut self,
        (s, table): (System, &'a [[i32; 64]]),
        (b, m): (&[u8], usize),
        blocks: &mut [dct::Block],
        cells: &mut Vec<Cell<'a>>,
    ) -> Pool {
        let sizes: &[usize] = if s.high() {
            &[10, 10, 10, 10, 10, 10, 8, 8]
        } else {
            &[14, 14, 14, 14, 10, 10]
        };
        let quantiser = (b[3] & 15) as usize;
        let mut data = &b[4..][..76];
        let mut pool = Pool::new();
        for (j, block) in blocks.iter_mut().enumerate() {
            let (own, rest) = data.split_at(sizes[j]);
            data = rest;

            let mut cell = self.head((s, table), (own, m), (j, quantiser), block);
            cell.start(own, block, &mut pool);
            if cell.damaged() {
                self.spoiled[m] = true;
                self.apart = true
            }
            cells.push(cell)
        }

        pool
    }

    fn head<'a>(
        &mut self,
        (s, table): (System, &'a [[i32; 64]]),
        (own, m): (&[u8], usize),
        (j, quantiser): (usize, usize),
        block: &mut dct::Block,
    ) -> Cell<'a> {
        let head = u16::from_be_bytes([own[0], own[1]]);
        // Nine bits of the first value, the transform and the class.
        block[0] = ((head as i16 >> 7) << 2) + 1024;
        let fields = head & 64 != 0;
        let class = (head >> 4 & 3) as usize;
        let place = if s.high() {
            if j == 0 {
                self.fields[m] = fields
            }
            usize::from(j > 3) * 64 + class * 16 + quantiser
        } else {
            let row = quantiser + [6, 3, 0, 1][class];
            usize::from(class == 3) * 44 + usize::from(fields) * 22 + row
        };
        Cell {
            at: 0,
            rest: 0,
            held: 0,
            factors: &table[place],
            fields: fields && !s.high(),
        }
    }
    fn finish(
        &mut self,
        m: usize,
        (cells, blocks): (&mut [Cell], &mut [dct::Block]),
        mut run: Run,
        shared: &mut Pool,
    ) {
        // Finish blocks with what the others of the macroblock left.
        let mut open = false;
        for (cell, block) in cells.iter_mut().zip(blocks) {
            if cell.open() && run.pos < run.end {
                cell.read(&mut run, block);
                if cell.open() {
                    open = true;
                    break;
                }
                if cell.damaged() {
                    self.spoiled[m] = true;
                    self.apart = true
                }
            }
        }
        if !open {
            shared.take(&mut run)
        }
    }
}

impl Cell<'_> {
    fn start(&mut self, own: &[u8], block: &mut dct::Block, pool: &mut Pool) {
        let mut run = Run {
            data: own,
            pos: 12,
            end: own.len() * 8,
        };
        self.read(&mut run, block);
        if !self.open() {
            pool.take(&mut run)
        }
    }
}

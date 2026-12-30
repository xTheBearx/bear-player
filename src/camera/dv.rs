//! DV after IEC 61834, SMPTE 314M and 370M: 25, 50 and 100 Mb/s. Frames have
//! a fixed size. Pictures, sound and other data share blocks of 80 bytes.
use super::{crew, dct, each};
use crate::{Media, color::Chroma};
use std::sync::{
    LazyLock,
    atomic::{AtomicUsize, Ordering},
};
/// One of the tape formats.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct System {
    pub w: usize,
    pub h: usize,
    pub chroma: Chroma,
    /// 625 lines or 50 Hz.
    pub fifty: bool,
    /// Streams of 25 Mb/s side by side.
    channels: usize,
    /// Bytes of a frame.
    pub size: usize,
    pub fps: f64,
}
impl System {
    /// Sequences of 150 blocks in a channel.
    fn sequences(self) -> usize {
        if self.fifty { 12 } else { 10 }
    }
    fn high(self) -> bool {
        self.h >= 720
    }
    /// Eight blocks belong to a macroblock of high definition, else six.
    fn blocks(self) -> usize {
        if self.high() { 8 } else { 6 }
    }
    pub fn name(self) -> &'static str {
        match (self.channels, self.high(), self.chroma) {
            (_, true, _) => "DVCPRO HD",
            (2, ..) => "DVCPRO50",
            (_, _, Chroma::C411) if self.fifty => "DVCPRO (25 Mb/s)",
            _ => "DV (25 Mb/s)",
        }
    }
}
/// Bytes that tell the format of a frame.
pub(crate) const HEAD: usize = 80 * 6;
/// Whether a frame begins here: the header block of the first sequence.
pub(crate) fn begins(b: &[u8]) -> bool {
    b.len() >= 4 && b[0] == 0x1f && b[1] & 0xf3 == 3 && b[2] == 0 && b[3] & 0x7f == 0x3f
}
/// The format of a frame from its first blocks and its size if known.
pub(crate) fn system(b: &[u8], size: Option<usize>) -> Option<System> {
    let b = b.get(..HEAD)?;
    let source = b[80 * 5 + 51];
    let kind = source & 31;
    // Some writers forget the mark in the header.
    let fifty = b[3] & 128 != 0 || kind == 0 && source & 32 != 0 && size == Some(144_000);
    let make = |w, h, chroma, channels, pace: f64| {
        let sequences = if fifty { 12 } else { 10 };
        let rate = if fifty { 25. } else { 30000. / 1001. };
        Some(System {
            w,
            h,
            chroma,
            fifty,
            channels,
            size: 12000 * sequences * channels,
            fps: rate * pace,
        })
    };
    let lines = if fifty { 576 } else { 480 };
    // DVCPRO uses the American sampling with 625 lines as well.
    let narrow = !fifty || kind == 0 && b[4] & 7 != 0;
    let usual = if narrow { Chroma::C411 } else { Chroma::C420 };
    match kind {
        0 => make(720, lines, usual, 1, 1.),
        1 if fifty => make(720, lines, usual, 1, 1.),
        4 => make(720, lines, Chroma::C422, 2, 1.),
        0x14 => make(if fifty { 1440 } else { 1280 }, 1080, Chroma::C422, 4, 1.),
        0x18 => make(960, 720, Chroma::C422, 2, 2.),
        // Early QuickTime left out the description of the picture.
        _ if source == 255 => make(720, lines, usual, 1, 1.),
        _ => None,
    }
}
/// The video control pack: its aspect and field bytes.
fn control(b: &[u8]) -> Option<[u8; 2]> {
    let p = b.get(80 * 5 + 53..80 * 5 + 58)?;
    (p[0] == 0x61).then_some([p[2], p[3]])
}
/// Whether the picture was made for wide screens.
pub(crate) fn wide(b: &[u8]) -> bool {
    control(b).is_some_and(|[v, _]| v & 7 == 2 || b[4] & 7 == 0 && v & 7 == 7)
}
/// Time code of the frame as recorded.
pub(crate) fn timecode(b: &[u8]) -> Option<String> {
    let p = b.get(80 + 6..80 + 11).filter(|p| p[0] == 0x13)?;
    let digits = |v: u8, tens: u8| (v >> 4 & tens) * 10 + (v & 15);
    let list = [
        digits(p[4], 3),
        digits(p[3], 7),
        digits(p[2], 7),
        digits(p[1], 3),
    ];
    if list[0] > 23 || list[1] > 59 || list[2] > 59 {
        return None;
    }
    let mark = if p[1] & 64 != 0 && b[3] & 128 == 0 {
        ';'
    } else {
        ':'
    };
    let [h, m, s, f] = list;
    Some(format!("{h:02}:{m:02}:{s:02}{mark}{f:02}"))
}
/// Lengths of the code words of common runs and levels, in the order of the
/// words. Longer words hold the run or the level itself.
const WORDS: [(u8, u8, u8); 89] = [
    (2, 0, 1),
    (3, 0, 2),
    (4, 127, 0),
    (4, 1, 1),
    (4, 0, 3),
    (4, 0, 4),
    (5, 2, 1),
    (5, 1, 2),
    (5, 0, 5),
    (5, 0, 6),
    (6, 3, 1),
    (6, 4, 1),
    (6, 0, 7),
    (6, 0, 8),
    (7, 5, 1),
    (7, 6, 1),
    (7, 2, 2),
    (7, 1, 3),
    (7, 1, 4),
    (7, 0, 9),
    (7, 0, 10),
    (7, 0, 11),
    (8, 7, 1),
    (8, 8, 1),
    (8, 9, 1),
    (8, 10, 1),
    (8, 3, 2),
    (8, 4, 2),
    (8, 2, 3),
    (8, 1, 5),
    (8, 1, 6),
    (8, 1, 7),
    (8, 0, 12),
    (8, 0, 13),
    (8, 0, 14),
    (8, 0, 15),
    (8, 0, 16),
    (8, 0, 17),
    (9, 11, 1),
    (9, 12, 1),
    (9, 13, 1),
    (9, 14, 1),
    (9, 5, 2),
    (9, 6, 2),
    (9, 3, 3),
    (9, 4, 3),
    (9, 2, 4),
    (9, 2, 5),
    (9, 1, 8),
    (9, 0, 18),
    (9, 0, 19),
    (9, 0, 20),
    (9, 0, 21),
    (9, 0, 22),
    (10, 5, 3),
    (10, 3, 4),
    (10, 3, 5),
    (10, 2, 6),
    (10, 1, 9),
    (10, 1, 10),
    (10, 1, 11),
    (11, 0, 0),
    (11, 1, 0),
    (11, 6, 3),
    (11, 4, 4),
    (11, 3, 6),
    (11, 1, 12),
    (11, 1, 13),
    (11, 1, 14),
    (12, 2, 0),
    (12, 3, 0),
    (12, 4, 0),
    (12, 5, 0),
    (12, 7, 2),
    (12, 8, 2),
    (12, 9, 2),
    (12, 10, 2),
    (12, 7, 3),
    (12, 8, 3),
    (12, 4, 5),
    (12, 3, 7),
    (12, 2, 7),
    (12, 2, 8),
    (12, 2, 9),
    (12, 2, 10),
    (12, 2, 11),
    (12, 1, 15),
    (12, 1, 16),
    (12, 1, 17),
];
/// Length, run and level by the next ten and sixteen bits. A sign counts as
/// part of a word, an empty entry in the short table stands for longer ones.
struct Codes {
    short: Vec<(u8, u8, i16)>,
    long: Vec<(u8, u8, i16)>,
}
static CODES: LazyLock<Codes> = LazyLock::new(|| {
    let mut long = vec![];
    let mut add =
        |n: u8, run: u8, level: i16| long.resize(long.len() + (1 << (16 - n)), (n, run, level));
    let mut word = |n: u8, run: u8, level: u8| {
        if level == 0 {
            add(n, run, 0)
        } else {
            add(n + 1, run, level as i16);
            add(n + 1, run, -(level as i16))
        }
    };
    for (n, run, level) in WORDS {
        word(n, run, level)
    }
    (0..64).for_each(|run| word(13, run, 0));
    (0..=255).for_each(|level| word(15, 0, level));
    let short = long.iter().step_by(64);
    let short = short.map(|&v| if v.0 > 10 { (0, 0, 0) } else { v });
    Codes {
        short: short.collect(),
        long,
    }
});
/// Order of the coefficients with separate fields. The sums and differences
/// of the fields take alternate lines.
const FIELDS: [u8; 64] = [
    0, 8, 1, 9, 16, 24, 2, 10, 17, 25, 32, 40, 48, 56, 33, 41, 18, 26, 3, 11, 4, 12, 19, 27, 34,
    42, 49, 57, 50, 58, 35, 43, 20, 28, 5, 13, 6, 14, 21, 29, 36, 44, 51, 59, 52, 60, 37, 45, 22,
    30, 7, 15, 23, 31, 38, 46, 53, 61, 54, 62, 39, 47, 55, 63,
];
/// Inverse weights in the order of the scan, whole pictures and fields.
const WEIGHTS: [[u16; 64]; 2] = [
    [
        32768, 16705, 16705, 17734, 17032, 17734, 18205, 18081, 18081, 18205, 18725, 18562, 19195,
        18562, 18725, 19266, 19091, 19705, 19705, 19091, 19266, 21407, 19643, 20267, 20228, 20267,
        19643, 21407, 22725, 21826, 20853, 20806, 20806, 20853, 21826, 22725, 23170, 23170, 21407,
        21400, 21407, 23170, 23170, 24598, 23786, 22018, 22018, 23786, 24598, 25251, 24465, 22654,
        24465, 25251, 25972, 25172, 25172, 25972, 26722, 27969, 26722, 29692, 29692, 31521,
    ],
    [
        32768, 16384, 16705, 16705, 17734, 17734, 17734, 17734, 18081, 18081, 18725, 18725, 21407,
        21407, 19091, 19091, 19195, 19195, 18205, 18205, 18725, 18725, 19705, 19705, 20267, 20267,
        21826, 21826, 23170, 23170, 20806, 20806, 20267, 20267, 19266, 19266, 21407, 21407, 20853,
        20853, 21400, 21400, 23786, 23786, 24465, 24465, 22018, 22018, 23170, 23170, 22725, 22725,
        24598, 24598, 24465, 24465, 25172, 25172, 27969, 27969, 25972, 25972, 29692, 29692,
    ],
];
/// Weights of high definition: 1080 lines and 720 lines, luma and colour.
const HIGH: [[[u16; 64]; 2]; 2] = [
    [
        [
            128, 16, 16, 17, 17, 17, 18, 18, 18, 18, 18, 18, 19, 18, 18, 19, 19, 19, 19, 19, 19,
            42, 38, 40, 40, 40, 38, 42, 44, 43, 41, 41, 41, 41, 43, 44, 45, 45, 42, 42, 42, 45, 45,
            48, 46, 43, 43, 46, 48, 49, 48, 44, 48, 49, 101, 98, 98, 101, 104, 109, 104, 116, 116,
            123,
        ],
        [
            128, 16, 16, 17, 17, 17, 25, 25, 25, 25, 26, 25, 26, 25, 26, 26, 26, 27, 27, 26, 26,
            42, 38, 40, 40, 40, 38, 42, 44, 43, 41, 41, 41, 41, 43, 44, 91, 91, 84, 84, 84, 91, 91,
            96, 93, 86, 86, 93, 96, 197, 191, 177, 191, 197, 203, 197, 197, 203, 209, 219, 209,
            232, 232, 246,
        ],
    ],
    [
        [
            128, 16, 16, 17, 17, 17, 18, 18, 18, 18, 18, 18, 19, 18, 18, 19, 19, 19, 19, 19, 19,
            42, 38, 40, 40, 40, 38, 42, 44, 43, 41, 41, 41, 41, 43, 44, 68, 68, 63, 63, 63, 68, 68,
            96, 92, 86, 86, 92, 96, 98, 96, 88, 96, 98, 202, 196, 196, 202, 208, 218, 208, 232,
            232, 246,
        ],
        [
            128, 24, 24, 26, 26, 26, 36, 36, 36, 36, 36, 36, 38, 36, 36, 38, 38, 38, 38, 38, 38,
            84, 76, 80, 80, 80, 76, 84, 88, 86, 82, 82, 82, 82, 86, 88, 182, 182, 168, 168, 168,
            182, 182, 192, 186, 192, 172, 186, 192, 394, 382, 354, 382, 394, 406, 394, 394, 406,
            418, 438, 418, 464, 464, 492,
        ],
    ],
];
/// Shifts of the four areas of the scan by quantiser and class.
const SHIFTS: [[u8; 4]; 22] = [
    [3, 3, 4, 4],
    [3, 3, 4, 4],
    [2, 3, 3, 4],
    [2, 3, 3, 4],
    [2, 2, 3, 3],
    [2, 2, 3, 3],
    [1, 2, 2, 3],
    [1, 2, 2, 3],
    [1, 1, 2, 2],
    [1, 1, 2, 2],
    [0, 1, 1, 2],
    [0, 1, 1, 2],
    [0, 0, 1, 1],
    [0, 0, 1, 1],
    [0, 0, 0, 1],
    [0; 4],
    [0; 4],
    [0; 4],
    [0; 4],
    [0; 4],
    [0; 4],
    [0; 4],
];
const STEPS: [i32; 16] = [1, 1, 2, 3, 4, 5, 6, 7, 8, 16, 18, 20, 22, 24, 28, 52];
/// Factors of the coefficients with 14 bits of fraction. Standard definition
/// orders them by class 3, transform and quantiser, high definition by
/// colour, class and quantiser.
fn factors(s: System) -> Vec<[i32; 64]> {
    let mut out = vec![];
    if s.high() {
        for weights in &HIGH[usize::from(s.h == 720)] {
            for class in 0..4 {
                for step in STEPS {
                    out.push(weights.map(|w| (step << (class + 9)) * w as i32))
                }
            }
        }
        return out;
    }
    for double in 0..2 {
        for weights in &WEIGHTS {
            for shifts in SHIFTS {
                out.push(std::array::from_fn(|i| {
                    let area = [6, 21, 43].iter().filter(|&&n| i >= n).count();
                    (weights[i] as i32) << (shifts[area] + 1 + double)
                }))
            }
        }
    }
    out
}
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
const DONE: usize = 127;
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
struct Segment {
    blocks: Vec<[u8; 64]>,
    /// High definition with separate fields.
    fields: [bool; 5],
    lost: [bool; 5],
}
fn segment(s: System, table: &[[i32; 64]], b: &[u8]) -> Segment {
    let count = s.blocks();
    let sizes: &[usize] = if s.high() {
        &[10, 10, 10, 10, 10, 10, 8, 8]
    } else {
        &[14, 14, 14, 14, 10, 10]
    };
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
    let mut spoiled = [false; 5];
    let mut apart = (0..5).any(|m| status(m) == 14 || status(m) != status(0));
    let mut again = false;
    let (blocks, cells) = loop {
        let mut blocks = vec![[0i16; 64]; 5 * count];
        let mut cells: Vec<Cell> = Vec::with_capacity(5 * count);
        let mut shared = Pool::new();
        for m in 0..5 {
            let quantiser = (b[80 * m + 3] & 15) as usize;
            let mut data = &b[80 * m + 4..][..76];
            let mut pool = Pool::new();
            let blocks = &mut blocks[m * count..][..count];
            for (j, block) in blocks.iter_mut().enumerate() {
                let (own, rest) = data.split_at(sizes[j]);
                data = rest;
                let head = u16::from_be_bytes([own[0], own[1]]);
                // Nine bits of the first value, the transform and the class.
                block[0] = ((head as i16 >> 7) << 2) + 1024;
                let fields = head & 64 != 0;
                let class = (head >> 4 & 3) as usize;
                let place = if s.high() {
                    if j == 0 {
                        out.fields[m] = fields
                    }
                    usize::from(j > 3) * 64 + class * 16 + quantiser
                } else {
                    let row = quantiser + [6, 3, 0, 1][class];
                    usize::from(class == 3) * 44 + usize::from(fields) * 22 + row
                };
                let mut cell = Cell {
                    at: 0,
                    rest: 0,
                    held: 0,
                    factors: &table[place],
                    fields: fields && !s.high(),
                };
                let mut run = Run {
                    data: own,
                    pos: 12,
                    end: own.len() * 8,
                };
                cell.read(&mut run, block);
                if !cell.open() {
                    pool.take(&mut run)
                }
                if cell.damaged() {
                    spoiled[m] = true;
                    apart = true
                }
                cells.push(cell)
            }
            if spoiled[m] {
                continue;
            }
            // Finish blocks with what the others of the macroblock left.
            let mut run = pool.run();
            let mut open = false;
            for (cell, block) in cells[m * count..].iter_mut().zip(blocks) {
                if cell.open() && run.pos < run.end {
                    cell.read(&mut run, block);
                    if cell.open() {
                        open = true;
                        break;
                    }
                    if cell.damaged() {
                        spoiled[m] = true;
                        apart = true
                    }
                }
            }
            if !open {
                shared.take(&mut run)
            }
        }
        let mut run = shared.run();
        for (cell, block) in cells.iter_mut().zip(&mut blocks) {
            if cell.open() && run.pos < run.end && !apart {
                cell.read(&mut run, block)
            }
            apart |= cell.damaged()
        }
        // After an error blocks keep to their own space.
        if !apart || again {
            break (blocks, cells);
        }
        again = true
    };
    for ((c, cell), o) in blocks.iter().zip(&cells).zip(&mut out.blocks) {
        let mut wide = [0; 64];
        if cell.fields {
            dct::fields(c, &mut wide)
        } else {
            dct::store::<{ dct::EIGHT }>(c, 0, &mut wide, 8, 0, 255)
        }
        *o = wide.map(|v| v as u8)
    }
    out
}
/// Where the five macroblocks of a segment stand, in units of eight samples.
fn places(s: System, channel: usize, sequence: usize, slot: usize) -> [(usize, usize); 5] {
    const TURN: [usize; 5] = [2, 6, 8, 0, 4];
    /// Down and up again.
    fn fold(k: usize, n: usize) -> usize {
        let k = k % (2 * n);
        if k < n { k } else { 2 * n - 1 - k }
    }
    std::array::from_fn(|m| {
        let turn = TURN[m];
        // Macroblocks are spread over the width in this order.
        let part = [2, 1, 3, 0, 4][m];
        let row = (sequence + turn) % s.sequences();
        match (s.w, s.chroma) {
            (1440, _) => {
                let n = (channel * 11 + sequence) * 27 + slot;
                let (x, y) = if channel == 0 && sequence == 11 {
                    // The first and the last lines are treated apart.
                    match m * 27 + slot {
                        x if x < 90 => (x, 0),
                        x => ((x - 90) * 2, 67),
                    }
                } else {
                    let row = (4 * channel + n + turn) % 11;
                    let k = n / 11 % 27;
                    (
                        part * 18 + channel % 2 * 9 + k % 9,
                        (row * 3 + k / 9) * 2 + channel / 2 + 1,
                    )
                };
                (2 * x, 2 * y)
            }
            (1280, _) => {
                let n = (channel * 10 + sequence) * 27 + slot;
                let row = (4 * channel + sequence / 5 + 2 * n + turn) % 10;
                let k = n / 5 % 27;
                let mut x = part * 18 + channel % 2 * 9 + k % 9;
                let mut y = (row * 3 + k / 9) * 2 + channel / 2 + 4;
                if x >= 80 {
                    // What stands out at the right fills the first four and
                    // the last four rows, ten at a time.
                    let i = y - 4;
                    (x, y) = match i {
                        0..32 => (i / 4 * 10 + x - 80, i % 4),
                        32..56 => ((i - 32) / 3 * 10 + x - 80, 64 + (i - 32) % 3),
                        _ => ((i - 56) * 20 + (x - 80) * 2, 67),
                    }
                }
                (2 * x, 2 * y)
            }
            (960, _) => {
                let n = (channel * 10 + sequence) * 27 + slot;
                let row = (4 * channel + sequence / 5 + 2 * n + turn) % 10;
                let k = n / 5 % 27 + row % 2 * 3;
                let x = part * 12 + k % 6 + channel % 2 * 6;
                let y = (row * 9).div_ceil(2) - usize::from(row % 4 == 1 || row % 4 == 3) + k / 6;
                (2 * x, 2 * (y + channel / 2 * 45))
            }
            (_, Chroma::C422) => {
                let y = fold(slot, 3) + (2 * row + channel) * 3;
                (2 * (part * 9 + slot / 3), y)
            }
            (_, Chroma::C420) => (2 * (part * 9 + slot / 3), 2 * (fold(slot, 3) + row * 3)),
            _ => {
                let k = slot + if m == 1 || m == 2 { 3 } else { 0 };
                let x = [9, 4, 13, 0, 18][m] + k / 6;
                let mut y = fold(k, 6) + row * 6;
                if x > 21 {
                    // The last column is half as wide and twice as high.
                    y = y * 2 - row * 6
                }
                (4 * x, y)
            }
        }
    })
}
/// Number of the first block of every segment that holds pictures, with the
/// places of its macroblocks.
fn segments(s: System) -> Vec<(usize, [(usize, usize); 5])> {
    let mut out = vec![];
    for channel in 0..s.channels {
        for sequence in 0..s.sequences() {
            if s.w == 1440 && channel > 0 && sequence == 11 || s.h == 720 && s.fifty && sequence > 9
            {
                continue;
            }
            for slot in 0..27 {
                // Every 15 blocks of video follow one of sound.
                let block = (channel * s.sequences() + sequence) * 150 + 7 + slot * 5 + slot / 3;
                out.push((block, places(s, channel, sequence, slot)))
            }
        }
    }
    out
}
/// Copy lines of a block to every `step` lines of a plane.
struct Canvas<'a> {
    planes: [&'a mut [u8]; 3],
    strides: [usize; 3],
}
impl Canvas<'_> {
    fn put(&mut self, plane: usize, (x, y): (usize, usize), step: usize, block: &[[u8; 8]]) {
        let stride = self.strides[plane];
        for (i, line) in block.iter().enumerate() {
            let at = (y + i * step) * stride + x;
            if let Some(o) = self.planes[plane].get_mut(at..at + 8) {
                o.copy_from_slice(line)
            }
        }
    }
    fn macroblock(&mut self, s: System, (x, y): (usize, usize), b: &[[u8; 64]], fields: bool) {
        let line = |i: usize| b[i].as_chunks::<8>().0;
        let (px, py) = (x * 8, y * 8);
        let colour = s.blocks() - 4;
        if s.high() {
            // Red comes before blue.
            for (plane, first, width) in [(0, 0, 2), (2, 4, 1), (1, 6, 1)] {
                let px = if plane > 0 { px / 2 } else { px };
                for i in 0..2 * width {
                    let (column, half) = (i % width * 8, i / width);
                    let block = line(first + i);
                    let at = (px + column, py);
                    if y != 134 {
                        let (down, step) = if fields { (half, 2) } else { (half * 8, 1) };
                        self.put(plane, (at.0, at.1 + down), step, block)
                    } else if !fields {
                        // The last row has eight lines and twice the width.
                        self.put(plane, (at.0 + half * width * 8, at.1), 1, block)
                    } else {
                        let (left, right) = block.split_at(4);
                        self.put(plane, (at.0, at.1 + half), 2, left);
                        self.put(plane, (at.0 + width * 8, at.1 + half), 2, right)
                    }
                }
            }
            return;
        }
        let square = s.chroma == Chroma::C420 || s.chroma == Chroma::C411 && x >= 88;
        for i in 0..4 {
            if s.chroma == Chroma::C422 {
                if i % 2 == 0 {
                    self.put(0, (px + i * 4, py), 1, line(i))
                }
            } else if square {
                self.put(0, (px + i % 2 * 8, py + i / 2 * 8), 1, line(i))
            } else {
                self.put(0, (px + i * 8, py), 1, line(i))
            }
        }
        for i in 0..colour {
            let (plane, block) = (2 - i, line(4 + i));
            match s.chroma {
                Chroma::C420 => self.put(plane, (px / 2, py / 2), 1, block),
                Chroma::C422 => self.put(plane, (px / 2, py), 1, block),
                _ if !square => self.put(plane, (px / 4, py), 1, block),
                _ => {
                    // The right half continues below the left one.
                    let stride = self.strides[plane];
                    for (k, line) in block.iter().enumerate() {
                        for (half, v) in line.as_chunks::<4>().0.iter().enumerate() {
                            let at = (py + half * 8 + k) * stride + px / 4;
                            if let Some(o) = self.planes[plane].get_mut(at..at + 4) {
                                o.copy_from_slice(v)
                            }
                        }
                    }
                }
            }
        }
    }
}
#[derive(Default)]
pub(crate) struct Decoder {
    system: Option<System>,
    factors: Vec<[i32; 64]>,
    segments: Vec<(usize, [(usize, usize); 5])>,
    out: Vec<u8>,
}
impl Decoder {
    pub fn picture(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        let last = self.system.filter(|s| s.size == data.len());
        let s = system(data, Some(data.len())).or(last)?;
        if self.system != Some(s) {
            self.system = Some(s);
            self.factors = factors(s);
            self.segments = segments(s);
            self.out = vec![128; s.chroma.samples(s.w, s.h)];
            self.out[..s.w * s.h].fill(16)
        }
        // Pictures of 720 lines take turns in filling two halves of a tape
        // frame, the second of which begins further down.
        let shifted = s.h == 720 && data[1] & 12 == 0;
        // The end of the last frame of a file may be missing.
        let absent = AtomicUsize::new(0);
        let segments = self.segments.chunks(27);
        let mut done: Vec<Vec<Option<Segment>>> = segments.clone().map(|_| vec![]).collect();
        let items = done.iter_mut().zip(segments).collect();
        each(
            items,
            crew(s.w * s.h),
            || (),
            |_, (done, list)| {
                for (block, _) in list {
                    let data = data.get(block * 80..block * 80 + 400);
                    let one = data.map(|b| segment(s, &self.factors, b));
                    if one.is_none() {
                        absent.fetch_add(1, Ordering::Relaxed);
                    }
                    done.push(one)
                }
            },
        );
        let absent = absent.into_inner();
        if absent > 0 && !m.recovery || absent == self.segments.len() {
            return None;
        }
        let (y, rest) = self.out.split_at_mut(s.w * s.h);
        let (u, v) = rest.split_at_mut(rest.len() / 2);
        let width = s.w / s.chroma.factors()?.0;
        let mut canvas = Canvas {
            planes: [y, u, v],
            strides: [s.w, width, width],
        };
        let mut lost = absent > 0;
        for ((_, places), one) in self.segments.iter().zip(done.iter().flatten()) {
            let Some(one) = one else { continue };
            for (i, &(x, y)) in places.iter().enumerate() {
                // What the last picture shows is the best replacement.
                if one.lost[i] {
                    lost = true;
                    continue;
                }
                let y = match shifted {
                    true if y >= 36 => y - 36,
                    true => y + 144,
                    _ => y,
                };
                let blocks = &one.blocks[i * s.blocks()..][..s.blocks()];
                canvas.macroblock(s, (x, y), blocks, one.fields[i])
            }
        }
        m.recovered += u64::from(lost);
        let flags = control(data).map_or(0, |v| v[1]);
        m.first_field = match s.h {
            720 => None,
            1080 => Some(usize::from(flags & 64 == 0)),
            _ => (flags & 16 != 0).then_some(usize::from(flags & 64 != 0)),
        };
        let mut signal = m.signal;
        if s.high() && matches!(signal.matrix, 0 | 2) {
            signal.matrix = 1
        }
        super::show(m, &self.out, 8, s.chroma, signal, (s.w, s.h))
    }
}
/// The sound inside a frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Voice {
    pub rate: usize,
    /// Sample frames of this video frame.
    pub count: usize,
    /// Pairs of channels on the tape.
    pub pairs: usize,
    /// Twelve bits on a curved scale instead of sixteen.
    twelve: bool,
}
/// Bytes from the start of a frame that `voice` reads.
pub(crate) const VOICE: usize = 80 * 6 + 80 * 16 * 3 + 8;
pub(crate) fn voice(b: &[u8], s: System) -> Option<Voice> {
    // Even sequences keep the description in the fourth sound block, odd
    // ones in the first.
    let pack = (0..s.sequences()).find_map(|i| {
        let at = i * 12000 + 80 * 6 + if i % 2 == 0 { 80 * 48 } else { 0 } + 3;
        b.get(at..at + 5).filter(|p| p[0] == 0x50)
    })?;
    let low = [[1580, 1452, 1053], [1896, 1742, 1264]][usize::from(s.fifty)];
    let kind = (pack[4] >> 3 & 7) as usize;
    let twelve = match pack[4] & 7 {
        0 => false,
        1 => true,
        _ => return None,
    };
    let pairs = match pack[3] & 31 {
        0 if twelve && kind == 2 => 2,
        0 => 1,
        2 => 2,
        3 => 4,
        _ => return None,
    };
    Some(Voice {
        rate: *[48000, 44100, 32000].get(kind)?,
        count: low[kind] + (pack[1] & 63) as usize,
        pairs,
        twelve,
    })
}
impl Voice {
    pub fn bits(self) -> usize {
        if self.twelve { 12 } else { 16 }
    }
}
/// Frames of 720 lines take turns in holding the first and the last two
/// pairs of channels.
pub(crate) fn half(b: &[u8], s: System) -> usize {
    usize::from(s.h == 720 && b[1] & 12 == 0)
}
/// Twelve bits are linear near zero and coarser beyond.
fn expand(v: u16) -> i16 {
    if v == 0x800 {
        return 0;
    }
    let v = (v << 4) as i16 >> 4;
    let size = if v < 0 { !v } else { v };
    let shift = (size >> 8) - 1;
    let size = if shift > 0 {
        (size - 256 * shift) << shift
    } else {
        size
    };
    if v < 0 { !size } else { size }
}
/// Unpack one pair of channels of a frame.
pub(crate) fn sound(b: &[u8], pair: usize, out: &mut crate::Pcm) -> Option<()> {
    let s = system(b, Some(b.len()))?;
    let v = voice(b, s)?;
    let sequences = s.sequences();
    let half = sequences / 2;
    // In high definition frames of 720 lines the pairs three and four have
    // frames of their own.
    let pair = if s.h == 720 { pair % 2 } else { pair };
    let (channel, side) = if v.twelve {
        (pair / 2, pair % 2)
    } else {
        (pair, 0)
    };
    if channel >= s.channels {
        return None;
    }
    let start = out.len();
    out.resize(start + v.count);
    let out = &mut out[start..];
    let (step, turn) = if s.fifty {
        (36, [0, 26, 16])
    } else {
        (30, [0, 20, 10])
    };
    let list = if v.twelve {
        side * half..(side + 1) * half
    } else {
        0..sequences
    };
    for i in list {
        for j in 0..9 {
            let at = ((channel * sequences + i) * 150 + 6 + j * 16) * 80 + 8;
            let Some(data) = b.get(at..at + 72) else {
                continue;
            };
            // Samples are spread so that a scratch leaves neighbours.
            let first = (6 * (i % half) + turn[j / 3]) % step + j % 3 * step;
            let mut put = |k: usize, side: usize, v: i16| {
                // Pairs of samples alternate, two at a time.
                let place = first + k * step * 3;
                if let Some(o) = out.get_mut(place / 2) {
                    o[side] = v as f32 / 32768.
                }
            };
            if v.twelve {
                for (k, d) in data.as_chunks::<3>().0.iter().enumerate() {
                    let low = [d[2] >> 4, d[2] & 15];
                    for side in 0..2 {
                        let v = (d[side] as u16) << 4 | low[side] as u16;
                        put(k, side, expand(v))
                    }
                }
            } else {
                for (k, d) in data.as_chunks::<2>().0.iter().enumerate() {
                    let v = i16::from_be_bytes(*d);
                    put(k, i / half, if v == i16::MIN { 0 } else { v })
                }
            }
        }
    }
    Some(())
}
#[cfg(test)]
fn example(fifty: bool, source: u8) -> Vec<u8> {
    let mut b = vec![0; 576_000];
    b[..4].copy_from_slice(&[0x1f, 7, 0, 0x3f | (fifty as u8) << 7]);
    b[80 * 5 + 51] = source;
    b
}
#[test]
fn code_table_is_full() {
    assert_eq!(CODES.long.len(), 1 << 16);
    assert_eq!(CODES.short.len(), 1 << 10);
    assert!(DONE >= 64 + 62 && 127 + 1 >= DONE);
}
#[test]
fn every_place_is_used_once() {
    for (fifty, source) in [
        (false, 0),
        (true, 0),
        (false, 4),
        (true, 4),
        (false, 0x14),
        (true, 0x14),
        (false, 0x18),
        (true, 0x18),
    ] {
        for narrow in [0, 1] {
            let mut b = example(fifty, source);
            b[4] = narrow;
            let s = system(&b, None).unwrap();
            let mut seen = vec![0u8; s.chroma.samples(s.w, s.h)];
            let (y, rest) = seen.split_at_mut(s.w * s.h);
            let (u, v) = rest.split_at_mut(rest.len() / 2);
            let width = s.w / s.chroma.factors().unwrap().0;
            let mut c = Canvas {
                planes: [y, u, v],
                strides: [s.w, width, width],
            };
            let blocks = [[1; 64]; 8];
            for (_, places) in segments(s) {
                for (x, y) in places {
                    c.macroblock(s, (x, y), &blocks, false)
                }
            }
            let empty = seen.iter().filter(|&&v| v == 0).count();
            assert_eq!(empty, 0, "{s:?}");
            let mut places: Vec<_> = segments(s).iter().flat_map(|s| s.1).collect();
            let count = places.len();
            places.sort();
            places.dedup();
            assert_eq!(count, places.len());
        }
    }
}
#[test]
fn sound_samples_have_places() {
    for fifty in [false, true] {
        let mut b = example(fifty, 0);
        b.truncate(if fifty { 144_000 } else { 120_000 });
        for i in 0..if fifty { 12 } else { 10 } {
            for j in 0..9 {
                let at = i * 12000 + (6 + j * 16) * 80;
                b[at + 3] = 0x50;
                b[at + 4] = if fifty { 24 } else { 22 };
                b[at + 8..at + 80].fill(0x40)
            }
        }
        let mut out = crate::Pcm::default();
        sound(&b, 0, &mut out).unwrap();
        assert_eq!(out.len(), if fifty { 1920 } else { 1602 });
        let level = 0x4040 as f32 / 32768.;
        assert!(out.iter().all(|v| *v == [level; 2]), "{:?}", &out[..90]);
    }
    assert_eq!(expand(0x800), 0);
    assert_eq!(
        [expand(0x1ff), expand(0x200), expand(0x7ff)],
        [511, 512, 32704]
    );
    assert_eq!([expand(0xfff), expand(0x801)], [-1, -32641]);
}

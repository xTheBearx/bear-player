// MPEG-1/2/2.5 Layer III. Decode granules in bit-reservoir order, then apply
// stereo processing, hybrid synthesis and the 32-band polyphase bank.
use crate::{Media, bits::Bits};
use std::f64::consts::PI;
const LONG_LSF: [usize; 23] = [
    0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522,
    576,
];
const SHORT_LSF: [usize; 14] = [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192];
const LONG: [[usize; 23]; 9] = [
    [
        0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288, 342,
        418, 576,
    ],
    [
        0, 4, 8, 12, 16, 20, 24, 30, 36, 42, 50, 60, 72, 88, 106, 128, 156, 190, 230, 276, 330,
        384, 576,
    ],
    [
        0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 54, 66, 82, 102, 126, 156, 194, 240, 296, 364, 448,
        550, 576,
    ],
    LONG_LSF,
    [
        0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 114, 136, 162, 194, 232, 278, 332, 394, 464,
        540, 576,
    ],
    LONG_LSF,
    LONG_LSF,
    LONG_LSF,
    [
        0, 12, 24, 36, 48, 60, 72, 88, 108, 132, 160, 192, 232, 280, 336, 400, 476, 566, 568, 570,
        572, 574, 576,
    ],
];
const SHORT: [[usize; 14]; 9] = [
    [0, 4, 8, 12, 16, 22, 30, 40, 52, 66, 84, 106, 136, 192],
    [0, 4, 8, 12, 16, 22, 28, 38, 50, 64, 80, 100, 126, 192],
    [0, 4, 8, 12, 16, 22, 30, 42, 58, 78, 104, 138, 180, 192],
    [0, 4, 8, 12, 18, 24, 32, 42, 56, 74, 100, 132, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 136, 180, 192],
    SHORT_LSF,
    SHORT_LSF,
    SHORT_LSF,
    [0, 8, 16, 24, 36, 52, 72, 96, 124, 160, 162, 164, 166, 192],
];
fn rate_index(b: &[u8]) -> Option<usize> {
    if *b.first()? != 255 || *b.get(1)? & 230 != 226 {
        return None;
    }
    let group = match b[1] >> 3 & 3 {
        3 => 0,
        2 => 1,
        0 => 2,
        _ => return None,
    };
    let idx = b.get(2)? >> 2 & 3;
    (idx < 3).then_some(group * 3 + idx as usize)
}
pub fn header(b: &[u8]) -> Option<(usize, usize)> {
    let i = rate_index(b)?;
    let rate = [44100, 48000, 32000][i % 3] >> (i / 3);
    let kb = if i < 3 {
        [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ]
    } else {
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]
    };
    let value = *kb.get((b[2] >> 4) as usize)?;
    (value > 0).then_some((
        rate,
        if i < 3 { 144000 } else { 72000 } * value / rate + (b[2] as usize >> 1 & 1),
    ))
}
/// Rate and padding of a free format header, which omits its bitrate.
pub(super) fn free(b: &[u8]) -> Option<(usize, usize)> {
    let i = rate_index(b)?;
    let v = *b.get(2)?;
    (v >> 4 == 0).then_some((
        [44100, 48000, 32000][i % 3] >> (i / 3),
        (v >> 1 & 1) as usize,
    ))
}
/// Samples to drop at both ends if this frame is an encoder's index instead
/// of sound. The decoder itself delays its output by 529 samples.
pub(super) fn gapless(frame: &[u8]) -> Option<(usize, usize)> {
    let side = match (rate_index(frame)? < 3, *frame.get(3)? >> 6 == 3) {
        (true, false) => 32,
        (false, true) => 9,
        _ => 17,
    };
    if frame.get(36..40)? == b"VBRI" {
        return Some((0, 0));
    }
    let b = frame.get(4 + side + if frame[1] & 1 == 0 { 2 } else { 0 }..)?;
    let b = match b.get(..4)? {
        b"Xing" | b"Info" => b,
        _ => frame.get(4 + side..)?,
    };
    if !matches!(b.get(..4)?, b"Xing" | b"Info") {
        return None;
    }
    padding(b)
}
fn padding(b: &[u8]) -> Option<(usize, usize)> {
    let flags = b.get(7)?;
    let at = 8 + [4, 4, 100, 4]
        .into_iter()
        .enumerate()
        .map(|(i, n)| if flags >> i & 1 != 0 { n } else { 0 })
        .sum::<usize>();
    let known = b
        .get(at..at + 4)
        .is_some_and(|v| matches!(v, b"LAME" | b"Lavf" | b"Lavc" | b"GOGO" | b"L3.9"));
    let (Some(v), true) = (b.get(at + 21..at + 24), known) else {
        return Some((0, 0));
    };
    let delay = (v[0] as usize) << 4 | v[1] as usize >> 4;
    let padding = (v[1] as usize & 15) << 8 | v[2] as usize;
    Some((delay + 529, padding.saturating_sub(529)))
}
pub fn offset(b: &[u8]) -> Option<usize> {
    if !b.starts_with(b"ID3") {
        return Some(0);
    }
    let mut n = 0;
    for &v in b.get(6..10)? {
        if v >= 128 {
            return None;
        }
        n = n * 128 + v as usize
    }
    // A footer repeats the header.
    Some(10 + n + if b.get(5)? & 16 != 0 { 10 } else { 0 })
}
#[derive(Default, Clone, Copy)]
struct Info {
    len: usize,
    pairs: usize,
    gain: i32,
    sc: usize,
    kind: usize,
    mixed: bool,
    books: [usize; 3],
    sub: [usize; 3],
    split: [usize; 2],
    pre: bool,
    scale: i32,
    quad: usize,
}
impl Info {
    fn parse(b: &mut Bits, rate: usize) -> Option<Self> {
        let mut i = Self {
            len: b.get(12)?,
            pairs: b.get(9)?,
            gain: b.get(8)? as i32 - 210,
            sc: b.get(if rate < 3 { 4 } else { 9 })?,
            ..Default::default()
        };
        if i.pairs > 288 {
            return None;
        }
        i.regions(b, rate)?;
        i.pre = if rate < 3 { b.flag()? } else { i.sc >= 500 };
        i.scale = if b.flag()? { 4 } else { 2 };
        i.quad = b.get(1)? + 15;
        Some(i)
    }
    fn regions(&mut self, b: &mut Bits, rate: usize) -> Option<()> {
        if b.flag()? {
            self.kind = b.get(2)?;
            if self.kind == 0 {
                return None;
            }
            self.mixed = b.flag()?;
            self.books = [b.get(5)?, b.get(5)?, 0];
            self.sub = [b.get(3)?, b.get(3)?, b.get(3)?];
            self.split = [
                if self.kind == 2 {
                    if rate == 8 { 72 } else { 36 }
                } else if rate == 8 {
                    108
                } else if rate >= 3 {
                    54
                } else {
                    36
                },
                576,
            ]
        } else {
            self.books = [b.get(5)?, b.get(5)?, b.get(5)?];
            let a = b.get(4)? + 1;
            let c = a + 1 + b.get(3)?;
            self.split = [LONG[rate][a], LONG[rate][c.min(22)]]
        }
        Some(())
    }
}
const NOWHERE: usize = usize::MAX;
mod synthesis;
pub(crate) use synthesis::Bank;
#[derive(Default)]
pub struct Decoder {
    banks: [Bank; 2],
    reservoir: Vec<u8>,
}
impl Decoder {
    pub fn reset_signal(&mut self) {
        let bytes = std::mem::take(&mut self.reservoir);
        *self = Self::default();
        self.reservoir = bytes[bytes.len().saturating_sub(511)..].to_vec();
    }
    pub fn frame(&mut self, frame: &[u8], out: &mut crate::surround::Pcm) -> Option<()> {
        let (layout, start) = Layout::read(frame)?;
        let old = self.reservoir.len();
        self.reservoir.extend_from_slice(&frame[start..]);
        // Streams cut out of longer ones begin without their reservoir.
        let lost = layout.back > old;
        let mut r = Bits::new(&self.reservoir[old.saturating_sub(layout.back)..]);
        let mut scales = [Scales::default(); 2];
        for (g, group) in layout.info.iter().take(layout.granules).enumerate() {
            let spectra = layout.granule(&mut r, &mut scales, g, lost);
            let l = self.banks[0].render(spectra[0], group[0]);
            let h = if layout.nc == 1 {
                l
            } else {
                self.banks[1].render(spectra[1], group[1])
            };
            out.extend(l.into_iter().zip(h).map(|(a, b)| [a, b]))
        }
        self.reservoir
            .drain(..self.reservoir.len().saturating_sub(511));
        Some(())
    }
}

struct Layout {
    rate: usize,
    granules: usize,
    nc: usize,
    joint: u8,
    back: usize,
    reuse: [usize; 2],
    info: [[Info; 2]; 2],
}
impl Layout {
    fn read(frame: &[u8]) -> Option<(Self, usize)> {
        let rate = rate_index(frame)?;
        let granules = if rate < 3 { 2 } else { 1 };
        let mode = *frame.get(3)? >> 6;
        let nc = if mode == 3 { 1 } else { 2 };
        let joint = if mode == 1 { frame[3] >> 4 & 3 } else { 0 };
        let mut b = Bits::new(frame.get(if frame[1] & 1 == 0 { 6 } else { 4 }..)?);
        let back = b.get(if rate < 3 { 9 } else { 8 })?;
        let reuse = Self::reuse(&mut b, rate, nc)?;
        let mut info = [[Info::default(); 2]; 2];
        for gr in &mut info[..granules] {
            for i in &mut gr[..nc] {
                *i = Info::parse(&mut b, rate)?
            }
        }
        let layout = Self {
            rate,
            granules,
            nc,
            joint,
            back,
            reuse,
            info,
        };
        let start = frame.len() - b.data.len() + b.pos / 8;
        Some((layout, start))
    }
    fn reuse(b: &mut Bits, rate: usize, nc: usize) -> Option<[usize; 2]> {
        b.skip(if rate >= 3 {
            nc
        } else if nc == 1 {
            5
        } else {
            3
        })?;
        let mut reuse = [0; 2];
        for v in &mut reuse[..if rate < 3 { nc } else { 0 }] {
            *v = b.get(4)?
        }
        Some(reuse)
    }
    fn granule(
        &self,
        r: &mut Bits,
        scales: &mut [Scales; 2],
        g: usize,
        lost: bool,
    ) -> [[f64; 576]; 2] {
        let group = &self.info[g];
        let mut spectra = [[0.; 576]; 2];
        for ch in 0..self.nc {
            let end = r.pos + group[ch].len;
            if lost || end > r.data.len() * 8 {
                r.pos = end;
                continue;
            }
            r.end = end;
            // A damaged granule is silent.
            let reuse = if g == 0 { 0 } else { self.reuse[ch] };
            let intensity = self.rate >= 3 && ch == 1 && self.joint & 1 != 0;
            spectra[ch] = group[ch]
                .spectral(r, self.rate, &mut scales[ch], (reuse, intensity))
                .unwrap_or([0.; 576]);
            r.pos = end;
        }
        if self.joint != 0 {
            group[1].stereo(&mut spectra, self.rate, self.joint, &scales[1])
        }
        spectra
    }
}
pub fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    crate::packets::decode(m, b)
}
mod spectral;
mod stereo;

#[derive(Default, Clone, Copy)]
struct Scales {
    long: [usize; 23],
    short: [[usize; 3]; 13],
}

struct Band {
    start: usize,
    end: usize,
    step: usize,
    position: usize,
    window: usize,
    offset: i32,
    pre: usize,
}
impl Band {
    fn indices(&self) -> impl Iterator<Item = usize> {
        (self.start..self.end).step_by(self.step)
    }
}
impl Info {
    fn long_count(&self, rate: usize) -> usize {
        match (self.kind, self.mixed) {
            (2, true) => {
                if rate < 3 {
                    8
                } else {
                    6
                }
            }
            (2, false) => 0,
            _ => 22,
        }
    }
    fn first_short(&self) -> usize {
        if self.mixed { 3 } else { 0 }
    }
    fn bands(&self, rate: usize, scales: &Scales, mut visit: impl FnMut(Band)) {
        for j in 0..self.long_count(rate) {
            let pre = if self.pre {
                [
                    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0,
                ][j]
            } else {
                0
            };
            visit(Band {
                start: LONG[rate][j],
                end: LONG[rate][j + 1],
                step: 1,
                position: scales.long[j],
                window: 0,
                offset: 0,
                pre,
            });
        }
        if self.kind == 2 {
            self.short_bands(rate, scales, visit)
        }
    }
    fn short_bands(&self, rate: usize, scales: &Scales, mut visit: impl FnMut(Band)) {
        for (j, row) in scales.short.iter().enumerate().skip(self.first_short()) {
            for (w, &position) in row.iter().enumerate() {
                visit(Band {
                    start: SHORT[rate][j] * 3 + w,
                    end: SHORT[rate][j + 1] * 3,
                    step: 3,
                    position,
                    window: w,
                    offset: 8 * self.sub[w] as i32,
                    pre: 0,
                });
            }
        }
    }
}
#[test]
fn encoder_delay() {
    let mut f = vec![0xff, 0xfb, 0x90, 0x40];
    f.resize(36, 0);
    f.extend(b"Info\0\0\0\x0f");
    f.resize(f.len() + 112, 0);
    f.extend(b"LAME3.100");
    f.resize(f.len() + 12, 0);
    f.extend([0x24, 0x04, 0x64]);
    // 576 samples of delay and 1124 of padding.
    assert_eq!(gapless(&f), Some((576 + 529, 1124 - 529)));
    f[36] = b'x';
    assert_eq!(gapless(&f), None);
    f[36..40].copy_from_slice(b"VBRI");
    assert_eq!(gapless(&f), Some((0, 0)));
}
#[test]
fn intensity_positions() {
    let g = Info::default();
    let mut long = [0; 23];
    long[21] = 6;
    let mut x = [[0.; 576]; 2];
    x[0][0] = 1.;
    x[0][400] = 1.;
    x[1][0] = 0.5;
    g.stereo(
        &mut x,
        0,
        3,
        &Scales {
            long,
            ..Default::default()
        },
    );
    assert!((x[0][0] - 1.5 / 2f64.sqrt()).abs() < 1e-9);
    // Position zero belongs to the right channel alone.
    assert_eq!((x[0][400], x[1][400]), (0., 1.));
}
#[cfg(test)]
mod tests;

// Layer II. ISO 11172-3 tables B.2a-d and B.4, ISO 13818-3 LSF.
use crate::{bits::Bits, mp3::Bank};
pub(super) fn header(b: &[u8]) -> Option<(usize, usize, usize)> {
    let [255, h, r, m] = *b.first_chunk::<4>()? else {
        return None;
    };
    // Layer I shares everything but the frame layout.
    let first = h & 6 == 6;
    if !matches!(h & 0xfe, 0xfc | 0xf4 | 0xfe | 0xf6) {
        return None;
    }
    let low = h & 8 == 0;
    let rate = [44100, 48000, 32000].get((r as usize >> 2) & 3)? >> usize::from(low);
    if first {
        return layer1_rate(low, r, rate);
    }
    layer2_rate(low, r, m, rate)
}
fn layer1_rate(low: bool, r: u8, rate: usize) -> Option<(usize, usize, usize)> {
    let i = r as usize >> 4;
    let kbps = if low {
        *[
            0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
        ]
        .get(i)?
    } else {
        32 * (i % 15)
    };
    let slots = 12000 * kbps / rate + ((r as usize >> 1) & 1);
    (slots >= 8).then_some((rate, 4 * slots, 5))
}
fn layer2_rate(low: bool, r: u8, m: u8, rate: usize) -> Option<(usize, usize, usize)> {
    let kbps = *(if low {
        &[0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]
    } else {
        &[
            0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
        ]
    })
    .get(r as usize >> 4)?;
    if kbps == 0 {
        return None;
    }
    let per = if m >> 6 == 3 { kbps } else { kbps / 2 };
    let table = if low {
        4
    } else if per <= 48 {
        if rate == 32000 { 3 } else { 2 }
    } else if rate == 48000 || per <= 80 {
        0
    } else {
        1
    };
    Some((rate, 144000 * kbps / rate + ((r as usize >> 1) & 1), table))
}
fn allocation(table: usize, i: usize) -> &'static [usize] {
    match table {
        0 | 1 if i < 3 => &[
            0, 3, 7, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16383, 32767, 65535,
        ],
        0 | 1 if i < 11 => &[
            0, 3, 5, 7, 9, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 65535,
        ],
        0 | 1 if i < 23 => &[0, 3, 5, 7, 9, 15, 31, 65535],
        0 | 1 => &[0, 3, 5, 65535],
        4 if i < 4 => &[
            0, 3, 5, 7, 9, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16383,
        ],
        4 if i >= 11 => &[0, 3, 5, 9],
        2 | 3 if i < 2 => &[
            0, 3, 5, 9, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16383, 32767,
        ],
        _ => &[0, 3, 5, 9, 15, 31, 63, 127],
    }
}
fn triplet(b: &mut Bits, n: usize) -> Option<[f64; 3]> {
    let mut result = [0.; 3];
    if n == 0 {
        return Some(result);
    }
    let width = match n {
        3 => 5,
        5 => 7,
        9 => 10,
        _ => 0,
    };
    let mut packed = b.get(width)?;
    if width > 0 && packed >= n * n * n {
        return None;
    }
    for x in &mut result {
        let q = if width > 0 {
            let v = packed % n;
            packed /= n;
            v
        } else {
            b.get((n + 1).ilog2() as usize)?
        };
        *x = ((2 * q + 1) as f64 - n as f64) / n as f64;
    }
    Some(result)
}
type Allocations = [[usize; 2]; 32];
type Scales = [[[f64; 3]; 2]; 32];
struct Layout {
    channels: usize,
    bound: usize,
    count: usize,
}
impl Layout {
    fn read(data: &[u8], count: usize) -> Option<(Self, Bits<'_>)> {
        let mut b = Bits::new(data);
        b.skip(if data[1] & 1 == 0 { 48 } else { 32 })?;
        let mode = data[3] >> 6;
        let channels = if mode == 3 { 1 } else { 2 };
        let bound = if mode == 1 {
            4 + 4 * ((data[3] as usize >> 4) & 3)
        } else {
            count
        };

        Some((
            Self {
                channels,
                bound,
                count,
            },
            b,
        ))
    }

    fn allocations(&self, mut read: impl FnMut(usize) -> Option<usize>) -> Option<Allocations> {
        let mut alloc = [[0; 2]; 32];
        for (i, row) in alloc.iter_mut().enumerate().take(self.count) {
            row[0] = read(i)?;
            if self.channels == 2 {
                row[1] = if i >= self.bound { row[0] } else { read(i)? };
            }
        }
        Some(alloc)
    }

    fn emit(&self, banks: &mut [Bank; 2], out: &mut crate::surround::Pcm, bands: [[f64; 32]; 2]) {
        let l = banks[0].synthesize(bands[0]);
        let r = if self.channels == 2 {
            banks[1].synthesize(bands[1])
        } else {
            l
        };
        out.extend((0..32).map(|i| [l[i], r[i]]));
    }
    fn layer1_bands(
        &self,
        b: &mut Bits,
        bits: &Allocations,
        scale: &[[f64; 2]; 32],
    ) -> Option<[[f64; 32]; 2]> {
        let mut bands = [[0.; 32]; 2];
        for i in 0..32 {
            let mut v = 0.;
            for c in 0..self.channels {
                if bits[i][c] == 0 {
                    continue;
                }
                if c == 0 || i < self.bound {
                    let top = (1 << bits[i][c]) - 1;
                    v = (2 * b.get(bits[i][c])? as i32 + 1 - top) as f64 / top as f64;
                }
                bands[c][i] = v * scale[i][c];
            }
        }

        Some(bands)
    }
}
fn layer1(data: &[u8], banks: &mut [Bank; 2], out: &mut crate::surround::Pcm) -> Option<()> {
    let (layout, mut b) = Layout::read(data, 32)?;
    let bits = layout.allocations(|_| {
        Some(match b.get(4)? {
            0 => 0,
            15 => return None,
            n => n + 1,
        })
    })?;
    let mut scale = [[0.; 2]; 32];
    for (row, bits) in scale.iter_mut().zip(&bits) {
        for c in 0..layout.channels {
            if bits[c] != 0 {
                row[c] = 2f64.powf(1. - b.get(6)? as f64 / 3.)
            }
        }
    }
    for _ in 0..12 {
        layout.emit(banks, out, layout.layer1_bands(&mut b, &bits, &scale)?);
    }
    Some(())
}
/// Layers I and II.
#[derive(Default)]
pub(super) struct Decoder {
    banks: [Bank; 2],
}
impl Decoder {
    pub(super) fn reset(&mut self) {
        *self = Self::default()
    }
    pub(super) fn frame(&mut self, data: &[u8], out: &mut crate::surround::Pcm) -> Option<()> {
        let table = header(data)?.2;
        if table == 5 {
            layer1(data, &mut self.banks, out)
        } else {
            layer2(data, table, &mut self.banks, out)
        }
    }
}
fn read_scales(b: &mut Bits, mode: usize) -> Option<[f64; 3]> {
    let mut read = || {
        let v = b.get(6)?;
        Some(if v == 63 {
            0.
        } else {
            2f64.powf(1. - v as f64 / 3.)
        })
    };
    let a = read()?;
    Some(match mode {
        0 => [a, read()?, read()?],
        1 => [a, a, read()?],
        2 => [a; 3],
        _ => {
            let z = read()?;
            [a, z, z]
        }
    })
}
impl Layout {
    fn scales(&self, b: &mut Bits, alloc: &Allocations) -> Option<Scales> {
        let mut scfsi = [[0; 2]; 32];
        let mut scale = [[[0.; 3]; 2]; 32];
        for i in 0..self.count {
            for c in 0..self.channels {
                if alloc[i][c] != 0 {
                    scfsi[i][c] = b.get(2)?
                }
            }
        }

        for i in 0..self.count {
            for c in 0..self.channels {
                if alloc[i][c] != 0 {
                    scale[i][c] = read_scales(b, scfsi[i][c])?;
                }
            }
        }
        Some(scale)
    }
    fn layer2_bands(
        &self,
        b: &mut Bits,
        alloc: &Allocations,
        scale: &Scales,
        g: usize,
    ) -> Option<[[[f64; 32]; 3]; 2]> {
        let mut bands = [[[0.; 32]; 3]; 2];
        for i in 0..self.count {
            let mut t = [0.; 3];
            for c in 0..self.channels {
                if c == 0 || i < self.bound {
                    t = triplet(b, alloc[i][c])?
                }
                for (row, value) in bands[c].iter_mut().zip(t) {
                    row[i] = value * scale[i][c][g / 4]
                }
            }
        }

        Some(bands)
    }
}
fn layer2(
    data: &[u8],
    table: usize,
    banks: &mut [Bank; 2],
    out: &mut crate::surround::Pcm,
) -> Option<()> {
    let count = [27, 30, 8, 12, 30][table];
    let (layout, mut b) = Layout::read(data, count)?;
    let alloc = layout.allocations(|i| {
        let row = allocation(table, i);
        Some(row[b.get(row.len().ilog2() as usize)?])
    })?;
    let scale = layout.scales(&mut b, &alloc)?;
    for g in 0..12 {
        let [left, right] = layout.layer2_bands(&mut b, &alloc, &scale, g)?;
        for (l, r) in left.into_iter().zip(right) {
            layout.emit(banks, out, [l, r]);
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joint_stereo_silent_frames_preserve_layer_sample_counts() {
        for (h, samples) in [(0xff, 384), (0xfd, 1152)] {
            let mut frame = vec![0xff, h, 0x90, 0x40];
            frame.resize(header(&frame).unwrap().1, 0);
            let mut decoder = Decoder::default();
            let mut out = crate::surround::Pcm::default();
            assert!(decoder.frame(&frame[..5], &mut out).is_none());
            decoder.frame(&frame, &mut out).unwrap();
            assert_eq!(out.len(), samples);
            assert!(out.iter().all(|&p| p == [0.; 2]));
        }
    }

    #[test]
    fn rejects_invalid_layer_one_allocation_and_invalid_grouped_triplet() {
        let mut out = crate::surround::Pcm::default();
        let mut decoder = Decoder::default();
        assert!(
            decoder
                .frame(&[255, 255, 0x90, 0xc0, 0xf0], &mut out)
                .is_none()
        );
        for levels in [3, 5, 9] {
            assert!(triplet(&mut Bits::new(&[255; 2]), levels).is_none());
        }
    }
}

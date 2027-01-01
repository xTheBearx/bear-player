//! Uncompressed pictures from AVI, QuickTime and Matroska files.
use super::*;

pub(super) struct Format<'a> {
    pub four: &'a [u8; 4],
    pub header: &'a [u8],
    pub bits: usize,
}

fn packed((w, h): (usize, usize), d: &[u8], order: [usize; 4]) -> Option<Vec<u8>> {
    let cw = w.div_ceil(2);
    // Two pixels share four bytes. Rows may be padded.
    let stride = if d.len() >= h * (cw * 4).next_multiple_of(4) && h > 0 {
        (d.len() / h / 4 * 4)
            .min((cw * 4).next_multiple_of(16))
            .max(cw * 4)
    } else {
        return None;
    };
    let stride = if d.len() == h * stride {
        stride
    } else {
        cw * 4
    };
    let mut out = vec![0; w * h + 2 * cw * h];
    let (y, c) = out.split_at_mut(w * h);
    let (u, v) = c.split_at_mut(cw * h);
    for (r, row) in d.chunks(stride).take(h).enumerate() {
        for (i, p) in row[..cw * 4].as_chunks::<4>().0.iter().enumerate() {
            y[r * w + 2 * i] = p[order[0]];
            if 2 * i + 1 < w {
                y[r * w + 2 * i + 1] = p[order[2]]
            }
            u[r * cw + i] = p[order[1]];
            v[r * cw + i] = p[order[3]]
        }
    }
    Some(out)
}

fn rgb16(header: &[u8], quick: bool, b: [u8; 2]) -> [u8; 3] {
    let v = if quick {
        u16::from_be_bytes(b)
    } else {
        u16::from_le_bytes(b)
    };
    // Mode 3 names its masks: five or six bits of green.
    if le(header, 16) == Some(3) && le(header, 44) == Some(0x7e0) {
        let [r, g, b] = [v >> 11, v >> 5 & 63, v & 31];
        [r * 255 / 31, g * 255 / 63, b * 255 / 31].map(|v| v as u8)
    } else {
        [v >> 10 & 31, v >> 5 & 31, v & 31].map(|v| (v * 255 / 31) as u8)
    }
}
fn packed_or_other(m: &mut Media, upper: &[u8; 4], d: &[u8]) -> Option<()> {
    let (w, h) = (m.w, m.h);
    let packed = |order| packed((w, h), d, order);
    match upper {
        b"YUY2" | b"YUYV" | b"YUVS" => {
            m.yuv(&packed([0, 1, 2, 3])?, b"422")?;
        }
        b"YVYU" => {
            m.yuv(&packed([0, 3, 2, 1])?, b"422")?;
        }
        b"UYVY" | b"HDYC" | b"2VUY" | b"Y422" => {
            m.yuv(&packed([1, 0, 3, 2])?, b"422")?;
        }
        b"YUV2" => {
            // QuickTime stores signed colour differences here.
            let mut v = packed([0, 1, 2, 3])?;
            v[w * h..].iter_mut().for_each(|c| *c ^= 128);
            m.yuv(&v, b"422")?;
        }
        _ => images::raw(m, upper, d)?,
    }
    Some(())
}

fn planar(m: &mut Media, upper: &[u8; 4], d: &[u8]) -> Option<()> {
    let (w, h) = (m.w, m.h);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let swap = |n: usize| -> Option<Vec<u8>> {
        // Red difference comes before blue difference.
        let y = d.get(..w * h)?;
        let c = d.get(w * h..w * h + 2 * n)?;
        Some([y, &c[n..], &c[..n]].concat())
    };
    let pairs = |first: usize| -> Option<Vec<u8>> {
        let y = d.get(..w * h)?;
        let c = d.get(w * h..w * h + 2 * cw * ch)?;
        let half = |k: usize| c.iter().skip(k).step_by(2).copied().collect::<Vec<_>>();
        Some([y, &half(first), &half(1 - first)].concat())
    };

    match upper {
        b"I420" | b"IYUV" | b"J420" => m.yuv(d, b"420")?,
        b"YV12" => m.yuv(&swap(cw * ch)?, b"420")?,
        b"YV16" => m.yuv(&swap(cw * h)?, b"422")?,
        b"NV12" => m.yuv(&pairs(0)?, b"420")?,
        b"NV21" => m.yuv(&pairs(1)?, b"420")?,
        _ => return packed_or_other(m, upper, d),
    };
    Some(())
}
impl Format<'_> {
    fn pixel(&self, row: &[u8], x: usize, bits: usize) -> Option<[u8; 3]> {
        let quick = self.four == b"raw ";
        let header = self.header;
        let palette = header.get(40..).unwrap_or_default();
        let value = match (bits, quick) {
            (24, false) => [row[3 * x + 2], row[3 * x + 1], row[3 * x]],
            (24, true) => [row[3 * x], row[3 * x + 1], row[3 * x + 2]],
            (32, false) => [row[4 * x + 2], row[4 * x + 1], row[4 * x]],
            (32, true) => [row[4 * x + 1], row[4 * x + 2], row[4 * x + 3]],
            (16, _) => rgb16(header, quick, [row[2 * x], row[2 * x + 1]]),
            (1 | 2 | 4 | 8, false) => {
                let per = 8 / bits;
                let v = row[x / per] >> (8 - bits - x % per * bits) & (255 >> (8 - bits));
                let c = palette.get(v as usize * 4..v as usize * 4 + 3)?;
                [c[2], c[1], c[0]]
            }
            // Shades of grey from white to black.
            (40 | 8, true) => [if bits == 40 { 255 - row[x] } else { row[x] }; 3],
            _ => return None,
        };
        Some(value)
    }

    fn rgb(&self, m: &mut Media, d: &[u8]) -> Option<()> {
        let (w, h) = (m.w, m.h);
        let Self { four, header, bits } = *self;
        let quick = four == b"raw ";
        let bits = if quick {
            bits & 63
        } else {
            short(header, 14).filter(|&b| b > 0).unwrap_or(24)
        };
        let line = (w * bits).div_ceil(8);
        let stride = if quick {
            (d.len() / h).max(line)
        } else {
            line.next_multiple_of(4)
        };
        let flip = !quick && le(header, 8).is_none_or(|h| (h as u32 as i32) > 0);
        m.room()?;
        let mut rgb = vec![0; w * h * 3];
        for (r, out) in rgb.chunks_exact_mut(w * 3).enumerate() {
            let r = if flip { h - 1 - r } else { r };
            let row = d.get(r * stride..r * stride + line)?;
            for (x, p) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let value = self.pixel(row, x, bits)?;
                p.copy_from_slice(&value)
            }
        }
        m.frames.push(rgb);
        Some(())
    }

    pub(super) fn draw(&self, m: &mut Media, d: &[u8]) -> Option<()> {
        let Self { four, header, .. } = *self;
        let (w, h) = (m.w, m.h);
        if w == 0 || h == 0 {
            return None;
        }
        let upper = four.map(|c| c.to_ascii_uppercase());
        match &upper {
            [0, 0, 0, 0] if header.len() >= 40 => {
                m.room()?;
                let rgb = images::dib(header, d)?;
                if rgb.len() != w * h * 3 {
                    return None;
                }
                m.frames.push(rgb)
            }
            [0, 0, 0, 0] | b"RAW " => self.rgb(m, d)?,
            _ => planar(m, &upper, d)?,
        }
        Some(())
    }
}

#[test]
fn odd_width_packed_rows_respect_padding_and_chroma_order() {
    let row = [1, 10, 2, 20, 3, 11, 4, 21, 0, 0, 0, 0];
    let rows = [row, row].concat();
    assert_eq!(
        packed((3, 2), &rows, [0, 1, 2, 3]).unwrap(),
        [1, 2, 3, 1, 2, 3, 10, 11, 10, 11, 20, 21, 20, 21]
    );
    assert!(packed((3, 2), &rows[..15], [0, 1, 2, 3]).is_none());
}

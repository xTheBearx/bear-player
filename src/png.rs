// RGB8 noninterlaced PNG with a zlib stream of stored DEFLATE blocks.
use std::io::{self, Write};
fn crc(data: impl Iterator<Item = u8>) -> u32 {
    let mut c = !0u32;
    for b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(c & 1));
        }
    }
    !c
}
pub(super) fn adler(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &v in chunk {
            a += v as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}
fn chunk(out: &mut impl Write, tag: &[u8; 4], data: &[u8]) -> io::Result<()> {
    out.write_all(&(data.len() as u32).to_be_bytes())?;
    out.write_all(tag)?;
    out.write_all(data)?;
    out.write_all(&crc(tag.iter().chain(data).copied()).to_be_bytes())
}
pub fn encode(mut out: impl Write, w: usize, h: usize, rgb: &[u8]) -> io::Result<()> {
    if w == 0 || h == 0 || w > 8192 || h > 8192 || rgb.len() != 3 * w * h {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    out.write_all(b"\x89PNG\r\n\x1a\n")?;
    let mut header = [0; 13];
    header[..4].copy_from_slice(&(w as u32).to_be_bytes());
    header[4..8].copy_from_slice(&(h as u32).to_be_bytes());
    header[8] = 8;
    header[9] = 2;
    chunk(&mut out, b"IHDR", &header)?;
    let mut data = Vec::with_capacity(rgb.len() + h);
    for row in rgb.chunks_exact(3 * w) {
        data.push(0);
        data.extend_from_slice(row);
    }
    let mut blocks = data.chunks(65535).peekable();
    let mut block = Vec::with_capacity(65548);
    block.extend([120, 1]);
    while let Some(bytes) = blocks.next() {
        let last = blocks.peek().is_none();
        block.push(last as u8);
        let n = bytes.len() as u16;
        block.extend(n.to_le_bytes());
        block.extend((!n).to_le_bytes());
        block.extend(bytes);
        if last {
            block.extend(adler(&data).to_be_bytes())
        }
        chunk(&mut out, b"IDAT", &block)?;
        block.clear();
    }
    chunk(&mut out, b"IEND", &[])?;
    out.flush()
}
#[test]
fn checksums() {
    assert_eq!(crc(b"123456789".iter().copied()), 0xcbf43926);
    assert_eq!(adler(b"Wikipedia"), 0x11e60398);
    let mut out = vec![];
    encode(&mut out, 257, 100, &[255; 77100]).unwrap();
    assert_eq!(&out[out.len() - 4..], &[174, 66, 96, 130]);
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i32 + b as i32 - c as i32;
    [a, b, c]
        .into_iter()
        .min_by_key(|&x| (p - x as i32).abs())
        .unwrap()
}
pub(crate) fn decode(m: &mut crate::Media, b: &[u8]) -> Option<()> {
    if !b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut s = &b[8..];
    let mut idat = vec![];
    let mut palette = &[][..];
    let mut alpha = &[][..];
    let mut header = None;
    loop {
        let n = crate::be(s, 0)?;
        let tag = s.get(4..8)?;
        let data = s.get(8..8 + n)?;
        if crc(s[4..8 + n].iter().copied()) != crate::be(s, 8 + n)? as u32 {
            return None;
        }
        s = &s[12 + n..];
        match tag {
            b"IHDR" if header.is_none() && n == 13 => header = Some(data),
            b"IDAT" => idat.extend_from_slice(data),
            b"PLTE" => palette = data,
            b"tRNS" => alpha = data,
            b"IEND" if n == 0 => break,
            _ if tag[0] & 32 != 0 => (),
            _ => return None,
        }
    }
    let header = header?;
    let (w, h) = (crate::be(header, 0)?, crate::be(header, 4)?);
    m.dimensions(w, h, 0.2)?;
    let depth = header[8] as usize;
    let kind = header[9];
    let channels = match kind {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => return None,
    };
    if !matches!(depth, 1 | 2 | 4 | 8 | 16)
        || depth < 8 && channels != 1
        || depth == 16 && kind == 3
        || header[10..12] != [0, 0]
        || header[12] > 1
    {
        return None;
    }
    let passes: &[(usize, usize, usize, usize)] = if header[12] == 0 {
        &[(0, 0, 1, 1)]
    } else {
        &[
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ]
    };
    let mut layout = vec![];
    let mut size = 0;
    for &(x, y, dx, dy) in passes {
        if x >= w || y >= h {
            continue;
        }
        let cols = (w - x).div_ceil(dx);
        let stride = (cols * channels * depth).div_ceil(8);
        size += (stride + 1) * (h - y).div_ceil(dy);
        layout.push((x, y, dx, dy, stride));
    }
    if size > crate::LIMIT {
        return None;
    }
    let bytes = crate::inflate::unpack(&idat, size)?;
    let mut cursor = 0;
    let mut rgb = vec![0; 3 * w * h];
    let step = (channels * depth).div_ceil(8);
    for (x0, y0, dx, dy, stride) in layout {
        let mut above = vec![0; stride];
        let mut row = vec![0; stride];
        for y in (y0..h).step_by(dy) {
            let filter = bytes[cursor];
            cursor += 1;
            for i in 0..stride {
                let (a, c) = if i >= step {
                    (row[i - step], above[i - step])
                } else {
                    (0, 0)
                };
                let b = above[i];
                row[i] = bytes[cursor + i].wrapping_add(match filter {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((a as u16 + b as u16) / 2) as u8,
                    4 => paeth(a, b, c),
                    _ => return None,
                });
            }
            cursor += stride;
            for (i, x) in (x0..w).step_by(dx).enumerate() {
                let sample = |k: usize| -> usize {
                    let bit = (i * channels + k) * depth;
                    if depth == 16 {
                        u16::from_be_bytes([row[bit / 8], row[bit / 8 + 1]]) as usize
                    } else {
                        (row[bit / 8] as usize >> (8 - depth - bit % 8)) & ((1 << depth) - 1)
                    }
                };
                let color = |k| (sample(k) * 255 / ((1 << depth) - 1)) as u8;
                let transparent = |n: usize| {
                    alpha.len() == 2 * n
                        && (0..n).all(|k| {
                            sample(k)
                                == u16::from_be_bytes([alpha[2 * k], alpha[2 * k + 1]]) as usize
                        })
                };
                let (pixel, opacity) = match kind {
                    3 => {
                        let j = sample(0);
                        (
                            <[u8; 3]>::try_from(palette.get(3 * j..3 * j + 3)?).ok()?,
                            alpha.get(j).copied().unwrap_or(255),
                        )
                    }
                    0 | 4 => (
                        [color(0); 3],
                        if kind == 4 {
                            color(1)
                        } else if transparent(1) {
                            0
                        } else {
                            255
                        },
                    ),
                    _ => (
                        [color(0), color(1), color(2)],
                        if kind == 6 {
                            color(3)
                        } else if transparent(3) {
                            0
                        } else {
                            255
                        },
                    ),
                };
                let off = 3 * (y * w + x);
                rgb[off..off + 3].copy_from_slice(
                    &pixel.map(|v| ((v as u16 * opacity as u16 + 127) / 255) as u8),
                );
            }
            std::mem::swap(&mut above, &mut row);
        }
    }
    m.frames.push(rgb);
    Some(())
}
#[test]
fn roundtrip() {
    let pixels = (0..(257 * 100 * 3))
        .map(|i| (i * 139) as u8)
        .collect::<Vec<_>>();
    let mut out = vec![];
    encode(&mut out, 257, 100, &pixels).unwrap();
    let m = crate::Media::decode(&out).unwrap();
    assert_eq!(m.frames[0], pixels);
    out[50] ^= 1;
    assert!(crate::Media::decode(&out).is_none());
}

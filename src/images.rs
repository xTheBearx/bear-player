use super::*;
fn word(b: &[u8], offset: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(offset..offset + 2)?.try_into().ok()?) as usize)
}
pub(super) fn bmp(m: &mut Media, b: &[u8]) -> Option<()> {
    let offset = le(b, 10)?;
    let dib = le(b, 14)?;
    if dib < 40 || offset < 14 + dib || word(b, 26)? != 1 || le(b, 30)? != 0 {
        return None;
    }
    let w = le(b, 18)?;
    let signed = le(b, 22)? as i32;
    let h = signed.unsigned_abs() as usize;
    m.dimensions(w, h, 0.2)?;
    let depth = word(b, 28)?;
    if !matches!(depth, 1 | 4 | 8 | 16 | 24 | 32) {
        return None;
    }
    let stride = (w * depth).div_ceil(32) * 4;
    let palette = b.get(14 + dib..offset)?;
    let image = b.get(offset..offset + stride * h)?;
    let mut pixels = Vec::with_capacity(3 * w * h);
    for y in 0..h {
        let start = stride * if signed < 0 { y } else { h - 1 - y };
        let row = &image[start..start + stride];
        for x in 0..w {
            let i = x * depth / 8;
            if depth == 16 {
                let c = word(row, i)?;
                pixels
                    .extend([10, 5, 0].map(|shift| ((((c >> shift) & 31) * 255 + 15) / 31) as u8));
                continue;
            }
            let p = if depth <= 8 {
                let index = (row[i] as usize >> (8 - depth - x * depth % 8)) & ((1 << depth) - 1);
                palette.get(4 * index..4 * index + 4)?
            } else {
                &row[i..]
            };
            pixels.extend([p[2], p[1], p[0]]);
        }
    }
    m.frames.push(pixels);
    Some(())
}
fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (s, tail) = b.split_at_checked(n)?;
    *b = tail;
    Some(s)
}
fn blocks(b: &mut &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![];
    loop {
        let n = take(b, 1)?[0] as usize;
        if n == 0 {
            return Some(out);
        }
        out.extend_from_slice(take(b, n)?);
    }
}
// GIF uses low-bit-first LZW with clear and end-of-information codes.
fn lzw(data: &[u8], bits: usize, limit: usize) -> Option<Vec<u8>> {
    if !(2..=8).contains(&bits) {
        return None;
    }
    let mut r = inflate::Reader {
        bytes: data,
        bit: 0,
    };
    let clear = 1 << bits;
    let mut next = clear + 2;
    let mut width = bits + 1;
    let mut prefix = [0usize; 4096];
    let mut suffix = [0u8; 4096];
    let mut prev = None;
    let mut out = vec![];
    let mut expansion = vec![];
    loop {
        let code = r.get(width)?;
        if code == clear {
            next = clear + 2;
            width = bits + 1;
            prev = None;
            continue;
        }
        if code == clear + 1 {
            break;
        }
        if code > next {
            return None;
        }
        let mut value = if code == next { prev? } else { code };
        expansion.clear();
        while value >= clear {
            if value >= next || expansion.len() >= 4096 {
                return None;
            }
            expansion.push(suffix[value]);
            value = prefix[value];
        }
        let first = value as u8;
        expansion.push(first);
        if out.len() + expansion.len() + usize::from(code == next) > limit {
            return None;
        }
        out.extend(expansion.iter().rev().copied());
        if code == next {
            out.push(first)
        }
        if let Some(previous) = prev
            && next < 4096
        {
            prefix[next] = previous;
            suffix[next] = first;
            next += 1;
            if next == 1 << width && width < 12 {
                width += 1
            }
        }
        prev = Some(code);
    }
    (out.len() == limit).then_some(out)
}
fn table<'a>(b: &mut &'a [u8], flags: u8) -> Option<&'a [u8]> {
    if flags & 128 != 0 {
        take(b, 6 << (flags & 7))
    } else {
        Some(&[])
    }
}
pub(super) fn gif(m: &mut Media, mut b: &[u8]) -> Option<()> {
    let header = take(&mut b, 13)?;
    if !matches!(&header[..6], b"GIF87a" | b"GIF89a") {
        return None;
    }
    let (w, h) = (word(header, 6)?, word(header, 8)?);
    m.dimensions(w, h, 10.)?;
    let global = table(&mut b, header[10])?;
    let bg = header[11] as usize * 3;
    let background = global.get(bg..bg + 3).unwrap_or(&[0, 0, 0]);
    let mut canvas = background.repeat(w * h);
    let mut transparent = None;
    let mut disposal = 0;
    let mut delay = 0.1;
    let mut times = vec![];
    let mut elapsed = 0.;
    let mut tail = 0.1;
    loop {
        match take(&mut b, 1)?[0] {
            0x3b => break,
            0x21 => {
                let kind = take(&mut b, 1)?[0];
                let ext = blocks(&mut b)?;
                if kind == 0xf9 {
                    let control = *ext.first()?;
                    disposal = (control >> 2) & 7;
                    transparent = if control & 1 != 0 {
                        Some(*ext.get(3)?)
                    } else {
                        None
                    };
                    let cs = word(&ext, 1)?;
                    delay = if cs == 0 { 0.1 } else { cs as f64 / 100. };
                }
            }
            0x2c => {
                if (m.frames.len() + 1) * w * h * 3 > LIMIT || m.frames.len() >= 100000 {
                    return None;
                }
                let d = take(&mut b, 9)?;
                let (x, y, cols, rows) = (word(d, 0)?, word(d, 2)?, word(d, 4)?, word(d, 6)?);
                if cols == 0 || rows == 0 || x + cols > w || y + rows > h {
                    return None;
                }
                let local = table(&mut b, d[8])?;
                let palette = if local.is_empty() { global } else { local };
                let bits = take(&mut b, 1)?[0] as usize;
                let values = lzw(&blocks(&mut b)?, bits, cols * rows)?;
                let saved = (disposal == 3).then(|| canvas.clone());
                if times.is_empty() && transparent.is_some() {
                    canvas.fill(0)
                }
                let passes: &[(usize, usize)] = if d[8] & 64 == 0 {
                    &[(0, 1)]
                } else {
                    &[(0, 8), (4, 8), (2, 4), (1, 2)]
                };
                let mut pos = 0;
                for &(start, step) in passes {
                    for row in (start..rows).step_by(step) {
                        for col in 0..cols {
                            let v = values[pos];
                            pos += 1;
                            if Some(v) == transparent {
                                continue;
                            }
                            let off = 3 * ((row + y) * w + x + col);
                            let j = 3 * v as usize;
                            canvas[off..off + 3].copy_from_slice(palette.get(j..j + 3)?)
                        }
                    }
                }
                times.push(elapsed);
                elapsed += delay;
                tail = delay;
                m.frames.push(canvas.clone());
                if let Some(old) = saved {
                    canvas = old
                } else if disposal == 2 {
                    for row in y..y + rows {
                        for i in row * w + x..row * w + x + cols {
                            canvas[3 * i..3 * i + 3].copy_from_slice(if transparent.is_some() {
                                &[0, 0, 0]
                            } else {
                                background
                            });
                        }
                    }
                }
                disposal = 0;
                transparent = None;
                delay = 0.1;
            }
            _ => return None,
        }
    }
    if times.len() == 1 {
        tail = 5.
    }
    m.timeline = Timeline::ordered(times, tail)?.0;
    Some(())
}
pub(super) fn jpeg(m: &mut Media, data: &[u8]) -> Option<()> {
    let mut tail = data.get(2..)?;
    loop {
        let marker = tail.get(..2)?;
        if marker[0] != 255 {
            return None;
        }
        let n = u16::from_be_bytes(tail.get(2..4)?.try_into().ok()?) as usize;
        if n < 2 {
            return None;
        }
        if marker[1] == 192 {
            let h = u16::from_be_bytes(tail.get(5..7)?.try_into().ok()?) as usize;
            let w = u16::from_be_bytes(tail.get(7..9)?.try_into().ok()?) as usize;
            m.dimensions(w, h, 0.2)?;
            m.frames.push(crate::jpeg::decode(data, w, h)?);
            return Some(());
        }
        tail = tail.get(n + 2..)?;
    }
}

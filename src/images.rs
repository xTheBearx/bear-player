// Decode bitmap and compressed images into player frames.
use super::*;
fn word(b: &[u8], offset: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(offset..offset + 2)?.try_into().ok()?) as usize)
}
pub(super) fn bmp(m: &mut Media, b: &[u8]) -> Option<()> {
    let header = b.get(14..)?;
    let h = (le(header, 8)? as i32).unsigned_abs() as usize;
    m.dimensions(le(header, 4)?, h, 0.2)?;
    m.frames.push(dib(header, b.get(le(b, 10)?..)?)?);
    Some(())
}
/// Pixels of a Windows bitmap after a BITMAPINFOHEADER, which its masks and
/// palette follow, as in files and in AVI.
pub(super) fn dib(f: &[u8], image: &[u8]) -> Option<Vec<u8>> {
    let size = le(f, 0)?;
    let (w, rows) = (le(f, 4)?, le(f, 8)? as i32);
    let h = rows.unsigned_abs() as usize;
    let (depth, kind) = (word(f, 14)?, le(f, 16)?);
    let depth = if depth == 15 { 16 } else { depth };
    if size < 40 || w == 0 || w * h * 3 > crate::LIMIT || f.len() < size {
        return None;
    }
    let masks: [usize; 3] = match (depth, kind) {
        (1 | 4 | 8 | 24, 0) | (8, 1) | (4, 2) => [0; 3],
        (16, 0) => [31 << 10, 31 << 5, 31],
        (32, 0) => [255 << 16, 255 << 8, 255],
        (16 | 32, 3 | 6) => [le(f, 40)?, le(f, 44)?, le(f, 48)?],
        _ => return None,
    };
    // Scale a masked value to 8 bits.
    let part = |v: usize, mask: usize| {
        let top = mask >> mask.trailing_zeros().min(31);
        let v = (v & mask) >> mask.trailing_zeros().min(31);
        ((v * 255 + top / 2).checked_div(top)).unwrap_or(0) as u8
    };
    let palette = f.get(size..).unwrap_or(&[]);
    let color = |i: usize| match palette.get(4 * i..4 * i + 3) {
        Some(p) => [p[2], p[1], p[0]],
        // Without a palette the indices are levels of gray.
        None if palette.is_empty() => [(i * 255 / ((1 << depth) - 1)) as u8; 3],
        None => [0; 3],
    };
    let unpacked;
    let (image, depth, stride) = if matches!(kind, 1 | 2) {
        unpacked = runs(image, w, h, depth == 4);
        (&unpacked[..], 8, w)
    } else {
        (image, depth, (w * depth).div_ceil(32) * 4)
    };
    let image = image.get(..stride * h)?;
    let mut pixels = Vec::with_capacity(3 * w * h);
    for y in 0..h {
        let start = stride * if rows < 0 { y } else { h - 1 - y };
        let row = &image[start..start + stride];
        for x in 0..w {
            pixels.extend(match depth {
                16 | 32 => {
                    let v = if depth == 16 {
                        word(row, 2 * x)?
                    } else {
                        le(row, 4 * x)?
                    };
                    masks.map(|mask| part(v, mask))
                }
                24 => [row[3 * x + 2], row[3 * x + 1], row[3 * x]],
                _ => {
                    let v = row[x * depth / 8] as usize >> (8 - depth - x * depth % 8);
                    color(v & ((1 << depth) - 1))
                }
            })
        }
    }
    Some(pixels)
}
// Run lengths of 8-bit or 4-bit indices, from the bottom row up.
fn runs(mut b: &[u8], w: usize, h: usize, small: bool) -> Vec<u8> {
    let mut out = vec![0; w * h];
    let (mut x, mut y) = (0, 0);
    while let Some((&[n, v], tail)) = b.split_first_chunk::<2>() {
        b = tail;
        let mut put = |v: u8| {
            if x < w && y < h {
                out[y * w + x] = v;
                x += 1
            }
        };
        let half = |v: u8, i: usize| {
            if !small {
                v
            } else if i.is_multiple_of(2) {
                v >> 4
            } else {
                v & 15
            }
        };
        match (n, v) {
            (0, 0) => (x, y) = (0, y + 1),
            (0, 1) => break,
            (0, 2) => {
                let Some((d, tail)) = b.split_first_chunk::<2>() else {
                    break;
                };
                b = tail;
                (x, y) = (x + d[0] as usize, y + d[1] as usize)
            }
            (0, n) => {
                let n = n as usize;
                let bytes = if small { n.div_ceil(2) } else { n };
                for i in 0..n {
                    let at = if small { i / 2 } else { i };
                    put(half(*b.get(at).unwrap_or(&0), i))
                }
                b = b.get(bytes.next_multiple_of(2)..).unwrap_or(&[])
            }
            _ => (0..n as usize).for_each(|i| put(half(v, i))),
        }
    }
    out
}
/// Show uncompressed video of AVI, Matroska or QuickTime with a FourCC.
/// Bitmaps without one go through `dib`.
pub(super) fn raw(m: &mut Media, tag: &[u8], data: &[u8]) -> Option<()> {
    use color::Chroma::*;
    let (w, h) = (m.w, m.h);
    // Positions of both luma samples, blue and red difference in 4:2:2.
    let packed = match &tag.to_ascii_uppercase()[..] {
        b"YUY2" | b"YUYV" | b"YUNV" | b"V422" | b"YUVS" => Some([0, 2, 1, 3]),
        b"UYVY" | b"UYNV" | b"HDYC" | b"2VUY" | b"Y422" | b"AVUI" => Some([1, 3, 0, 2]),
        b"YVYU" => Some([0, 2, 3, 1]),
        _ => None,
    };
    if let Some([a, b, u, v]) = packed {
        let stride = w.next_multiple_of(2) * 2;
        let (mut luma, mut blue, mut red) = (vec![], vec![], vec![]);
        for row in data.get(..stride * h)?.chunks_exact(stride) {
            let start = luma.len();
            for p in row.as_chunks::<4>().0 {
                luma.extend([p[a], p[b]]);
                blue.push(p[u]);
                red.push(p[v])
            }
            luma.truncate(start + w)
        }
        luma.extend(blue);
        luma.extend(red);
        return m.picture(&luma, 8, C422, m.signal);
    }
    if tag.eq_ignore_ascii_case(b"v210") {
        // Three samples of ten bits in a word, rows of 48 pixels.
        let stride = w.div_ceil(48) * 128;
        let half = w.div_ceil(2);
        let mut planes = [vec![], vec![], vec![]];
        for row in data.get(..stride * h)?.chunks_exact(stride) {
            let values = row.as_chunks::<4>().0.iter().flat_map(|b| {
                let v = u32::from_le_bytes(*b);
                [0, 10, 20].map(|s| ((v >> s & 1023) as u16).to_le_bytes())
            });
            for (i, v) in values.enumerate() {
                let (plane, at, n) = match i % 4 {
                    0 => (1, i / 4, half),
                    2 => (2, i / 4, half),
                    _ => (0, i / 2, w),
                };
                if at < n {
                    planes[plane].extend(v)
                }
            }
        }
        return m.picture(&planes.concat(), 10, C422, m.signal);
    }
    // Positions of red, green and blue in whole pixels.
    let whole = match tag {
        b"RGB3" => Some((3, [0, 1, 2])),
        b"BGR3" => Some((3, [2, 1, 0])),
        b"RGBA" => Some((4, [0, 1, 2])),
        b"BGRA" => Some((4, [2, 1, 0])),
        b"ARGB" => Some((4, [1, 2, 3])),
        b"ABGR" => Some((4, [3, 2, 1])),
        _ => None,
    };
    if let Some((n, [r, g, b])) = whole {
        let stride = (data.len() / h.max(1)).max(w * n);
        let mut planes = [vec![], vec![], vec![]];
        for row in data.get(..stride * h)?.chunks_exact(stride) {
            for (plane, at) in planes.iter_mut().zip([g, b, r]) {
                plane.extend(row[..w * n].chunks_exact(n).map(|p| p[at]))
            }
        }
        let mut signal = m.signal;
        signal.full = true;
        return m.picture(&planes.concat(), 8, Rgb, signal);
    }
    // The planes, whether red comes first and samples alternate.
    let (chroma, swapped, paired, depth) = match &tag.to_ascii_uppercase()[..] {
        b"I420" | b"IYUV" | b"YV12" => (C420, tag[1] == b'V', false, 8),
        b"NV12" | b"NV21" => (C420, tag[3] == b'1', true, 8),
        b"P010" => (C420, false, true, 16),
        b"P210" => (C422, false, true, 16),
        b"YV16" | b"422P" | b"I422" | b"Y42B" => (C422, tag[1] == b'V', false, 8),
        b"YV24" | b"444P" | b"I444" => (C444, tag[1] == b'V', false, 8),
        b"411P" | b"Y41B" | b"I411" => (C411, false, false, 8),
        b"Y800" | b"Y8  " | b"GREY" | b"GRAY" => (Mono, false, false, 8),
        _ => return None,
    };
    let bytes = depth / 8;
    let (dx, dy) = chroma.factors().unwrap_or((w, h));
    let (cw, ch) = (w.div_ceil(dx) * bytes, h.div_ceil(dy));
    let total = chroma.samples(w, h) * bytes;
    // Some writers align rows to four bytes.
    let aligned = |n: usize| {
        if data.len() > total && !paired {
            n.next_multiple_of(4)
        } else {
            n
        }
    };
    let (full, small) = (aligned(w * bytes), aligned(cw));
    let parts = if chroma == Mono { 0 } else { 2 };
    let packed = data.len() < full * h + parts * small * ch;
    let (full, small) = if packed {
        (w * bytes, cw)
    } else {
        (full, small)
    };
    let mut out = Vec::with_capacity(total);
    let mut copy = |from: usize, stride: usize, n: usize, rows: usize| {
        for row in data.get(from..from + stride * rows)?.chunks_exact(stride) {
            out.extend_from_slice(&row[..n])
        }
        Some(())
    };
    copy(0, full, w * bytes, h)?;
    if parts > 0 && !paired {
        for i in [usize::from(swapped), usize::from(!swapped)] {
            copy(full * h + i * small * ch, small, cw, ch)?
        }
    } else if parts > 0 {
        let pairs = data.get(full * h..full * h + 2 * cw * ch)?;
        for i in [usize::from(swapped), usize::from(!swapped)] {
            for pair in pairs.chunks_exact(2 * bytes) {
                out.extend_from_slice(&pair[i * bytes..][..bytes])
            }
        }
    }
    let mut signal = m.signal;
    // Cameras write luma alone with the full range.
    signal.full |= chroma == Mono;
    m.picture(&out, depth, chroma, signal)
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
    let mut p = crate::jpeg::decode(data, 0)?;
    // Show what there is of a file which was cut off.
    m.recovered += u64::from(p.damaged);
    p.upright();
    m.dimensions(p.w, p.h, 0.2)?;
    p.show(m)
}

#[test]
fn bitmaps_and_raw_video() {
    let mut f = vec![0; 40];
    for (at, v) in [(0, 40), (4, 3), (8, 2), (12, 1), (14, 8), (16, 1)] {
        f[at] = v
    }
    f.extend([0, 0, 0, 0, 30, 20, 10, 0]);
    // A run, a literal with padding, the end of a row and a jump.
    let data = [2, 1, 1, 0, 0, 0, 0, 2, 1, 0, 1, 1, 0, 1];
    let row = |v: [usize; 3]| v.into_iter().flat_map(|i| [i * 10, i * 20, i * 30]);
    let expected: Vec<_> = row([0, 1, 0]).chain(row([1, 1, 0])).collect();
    let pixels = dib(&f, &data).unwrap();
    assert!(pixels.iter().map(|&v| v as usize).eq(expected));
    assert_eq!(dib(&f, &[]).unwrap(), [0; 18]);
    f[16] = 0;
    assert!(dib(&f, &[0; 7]).is_none());
    // Interleaved chroma gives the same picture as planes in either order.
    let show = |tag: &[u8], data: &[u8]| {
        let mut m = Media::default();
        m.dimensions(4, 2, 25.).unwrap();
        raw(&mut m, tag, data).map(|_| m.frames.remove(0))
    };
    let luma = [50, 60, 70, 80, 90, 100, 110, 120];
    let with = |chroma: [u8; 4]| [&luma[..], &chroma[..]].concat();
    let planes = show(b"I420", &with([100, 110, 150, 160])).unwrap();
    assert_eq!(show(b"NV12", &with([100, 150, 110, 160])).unwrap(), planes);
    assert_eq!(show(b"YV12", &with([150, 160, 100, 110])).unwrap(), planes);
    assert!(show(b"I420", &luma).is_none());
    let row = |y: &[u8]| [y[0], 100, y[1], 150, y[2], 110, y[3], 160];
    let packed = [row(&luma[..4]), row(&luma[4..])].concat();
    assert_eq!(show(b"YUY2", &packed).unwrap(), planes);
}

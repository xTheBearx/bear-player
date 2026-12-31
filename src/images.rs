// Decode bitmap and compressed images into player frames.
use super::*;
use crate::jpeg::Picture;
mod raw;
pub(super) use raw::decode as raw;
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
mod gif;
pub(super) use gif::decode as gif;
pub(super) fn jpeg(m: &mut Media, data: &[u8], playback: bool) -> Option<()> {
    let p = if playback && data.get(4..8) != Some(b"mjpg") {
        crate::jpeg::photo(m, data)?
    } else {
        crate::jpeg::decode(data, 0)?
    };
    show_jpeg(m, p)
}
pub(super) fn show_jpeg(m: &mut Media, mut p: Picture) -> Option<()> {
    // Show what there is of a file which was cut off.
    m.recovered += u64::from(p.damaged);
    p.upright();
    m.dimensions(p.w, p.h, 0.2)?;
    if p.depth > 8 {
        m.push_photo(crate::photos::deep_jpeg(&p)?);
    }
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

#[test]
fn raw_video_keeps_odd_row_padding_out_of_the_frame() {
    let show = |tag: &[u8], data: &[u8]| {
        let mut media = Media::default();
        media.dimensions(3, 1, 25.).unwrap();
        raw(&mut media, tag, data).map(|_| media.frames.remove(0))
    };
    let rgb = show(b"RGB3", &[10, 20, 30, 11, 21, 31, 12, 22, 32]).unwrap();
    let bgra = [30, 20, 10, 0, 31, 21, 11, 0, 32, 22, 12, 0, 255, 255];
    assert_eq!(show(b"BGRA", &bgra).unwrap(), rgb);
    let planar = show(b"I422", &[16, 32, 64, 100, 110, 150, 160]).unwrap();
    let uyvy = [100, 16, 150, 32, 110, 64, 160, 255];
    assert_eq!(show(b"uyvy", &uyvy).unwrap(), planar);
    assert!(show(b"uyvy", &uyvy[..7]).is_none());
    assert!(show(b"BGRA", &bgra[..11]).is_none());
}

#[test]
fn ten_bit_video_respects_row_and_word_boundaries() {
    let show = |tag: &[u8], data: &[u8]| {
        let mut media = Media::default();
        media.dimensions(2, 1, 25.).unwrap();
        raw(&mut media, tag, data).map(|_| media.frames.remove(0))
    };
    let mut words = [0; 128];
    words[..4].copy_from_slice(&(512u32 | 100 << 10 | 512 << 20).to_le_bytes());
    words[4..8].copy_from_slice(&800u32.to_le_bytes());
    let packed = show(b"v210", &words).unwrap();
    assert!(show(b"v210", &words[..127]).is_none());
    let values = [100u16, 800, 512, 512];
    let planes = values.map(|v| (v << 6).to_le_bytes());
    assert_eq!(show(b"P210", planes.as_flattened()).unwrap(), packed);
    assert!(show(b"P210", &planes.as_flattened()[..7]).is_none());
}

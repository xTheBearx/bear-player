//! Decode packed, planar and interleaved raw video samples.
use crate::{Media, color::Chroma::*};

fn packed_order(tag: &[u8]) -> Option<[usize; 4]> {
    // Positions of both luma samples, blue and red difference in 4:2:2.
    match &tag.to_ascii_uppercase()[..] {
        b"YUY2" | b"YUYV" | b"YUNV" | b"V422" | b"YUVS" => Some([0, 2, 1, 3]),
        b"UYVY" | b"UYNV" | b"HDYC" | b"2VUY" | b"Y422" | b"AVUI" => Some([1, 3, 0, 2]),
        b"YVYU" => Some([0, 2, 3, 1]),
        _ => None,
    }
}
fn whole_order(tag: &[u8]) -> Option<(usize, [usize; 3])> {
    // Positions of red, green and blue in whole pixels.
    match tag {
        b"RGB3" => Some((3, [0, 1, 2])),
        b"BGR3" => Some((3, [2, 1, 0])),
        b"RGBA" => Some((4, [0, 1, 2])),
        b"BGRA" => Some((4, [2, 1, 0])),
        b"ARGB" => Some((4, [1, 2, 3])),
        b"ABGR" => Some((4, [3, 2, 1])),
        _ => None,
    }
}
/// Show uncompressed video of AVI, Matroska or QuickTime with a FourCC.
/// Bitmaps without one go through `dib`.
pub(crate) fn decode(m: &mut Media, tag: &[u8], data: &[u8]) -> Option<()> {
    if let Some(order) = packed_order(tag) {
        return packed_422(m, data, order);
    }
    if tag.eq_ignore_ascii_case(b"v210") {
        return v210(m, data);
    }
    if let Some((n, order)) = whole_order(tag) {
        return rgb(m, data, n, order);
    }
    planar(m, tag, data)
}

fn packed_422(m: &mut Media, data: &[u8], [a, b, u, v]: [usize; 4]) -> Option<()> {
    let (w, h) = (m.w, m.h);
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
    m.picture(&luma, 8, C422, m.signal)
}

fn v210(m: &mut Media, data: &[u8]) -> Option<()> {
    let (w, h) = (m.w, m.h);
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
    m.picture(&planes.concat(), 10, C422, m.signal)
}

fn rgb(m: &mut Media, data: &[u8], n: usize, [r, g, b]: [usize; 3]) -> Option<()> {
    let (w, h) = (m.w, m.h);
    let stride = (data.len() / h.max(1)).max(w * n);
    let mut planes = [vec![], vec![], vec![]];
    for row in data.get(..stride * h)?.chunks_exact(stride) {
        for (plane, at) in planes.iter_mut().zip([g, b, r]) {
            plane.extend(row[..w * n].chunks_exact(n).map(|p| p[at]))
        }
    }
    let mut signal = m.signal;
    signal.full = true;
    m.picture(&planes.concat(), 8, Rgb, signal)
}

struct Layout {
    chroma: crate::color::Chroma,
    swapped: bool,
    paired: bool,
    depth: usize,
}
impl Layout {
    fn from_tag(tag: &[u8]) -> Option<Self> {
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
        Some(Self {
            chroma,
            swapped,
            paired,
            depth,
        })
    }
    fn strides(
        &self,
        (w, h): (usize, usize),
        (cw, ch): (usize, usize),
        len: usize,
        total: usize,
    ) -> (usize, usize) {
        let bytes = self.depth / 8;
        // Some writers align rows to four bytes.
        let aligned = |n: usize| {
            if len > total && !self.paired {
                n.next_multiple_of(4)
            } else {
                n
            }
        };
        let (full, small) = (aligned(w * bytes), aligned(cw));
        let parts = if self.chroma == Mono { 0 } else { 2 };
        let packed = len < full * h + parts * small * ch;
        if packed {
            (w * bytes, cw)
        } else {
            (full, small)
        }
    }
}
fn copy_rows(
    data: &[u8],
    out: &mut Vec<u8>,
    from: usize,
    (stride, n, rows): (usize, usize, usize),
) -> Option<()> {
    for row in data.get(from..from + stride * rows)?.chunks_exact(stride) {
        out.extend_from_slice(&row[..n])
    }
    Some(())
}
fn split_pairs(pairs: &[u8], out: &mut Vec<u8>, swapped: bool, bytes: usize) {
    for i in [usize::from(swapped), usize::from(!swapped)] {
        for pair in pairs.chunks_exact(2 * bytes) {
            out.extend_from_slice(&pair[i * bytes..][..bytes])
        }
    }
}
fn planar(m: &mut Media, tag: &[u8], data: &[u8]) -> Option<()> {
    let (w, h) = (m.w, m.h);
    let layout = Layout::from_tag(tag)?;

    let (chroma, depth) = (layout.chroma, layout.depth);
    let bytes = depth / 8;
    let (dx, dy) = chroma.factors().unwrap_or((w, h));
    let (cw, ch) = (w.div_ceil(dx) * bytes, h.div_ceil(dy));
    let total = chroma.samples(w, h) * bytes;
    let (full, small) = layout.strides((w, h), (cw, ch), data.len(), total);
    let parts = chroma != Mono;
    let mut out = Vec::with_capacity(total);

    copy_rows(data, &mut out, 0, (full, w * bytes, h))?;
    if parts && !layout.paired {
        for i in [usize::from(layout.swapped), usize::from(!layout.swapped)] {
            copy_rows(data, &mut out, full * h + i * small * ch, (small, cw, ch))?
        }
    } else if parts {
        let pairs = data.get(full * h..full * h + 2 * cw * ch)?;
        split_pairs(pairs, &mut out, layout.swapped, bytes)
    }
    let mut signal = m.signal;
    // Cameras write luma alone with the full range.
    signal.full |= chroma == Mono;
    m.picture(&out, depth, chroma, signal)
}

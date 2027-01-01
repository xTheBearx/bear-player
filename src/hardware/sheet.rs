//! Unpack cropped hardware surfaces for native and converted picture delivery.
use super::*;

impl Sheet {
    /// A visible part as planes in the form that `Media::picture` takes.
    pub fn planar(&self, [x, y, w, h]: [usize; 4]) -> Vec<u8> {
        let size = if self.depth > 8 { 2 } else { 1 };
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        // With room for what may follow, so that it need not move.
        let bytes = (w * h + 2 * cw * ch) * size;
        let mut out = Vec::with_capacity(bytes + 16);
        out.resize(bytes, 0);
        let (luma, chroma) = out.split_at_mut(w * h * size);

        if size == 1 {
            self.samples8([x, y, w, h], luma, chroma);
        } else {
            self.samples16([x, y, w, h], luma, chroma);
        }
        out
    }
    fn samples8(&self, [x, y, w, h]: [usize; 4], luma: &mut [u8], chroma: &mut [u8]) {
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let line = |at: usize| &self.data[at * self.stride..];
        for (r, to) in luma.chunks_exact_mut(w).enumerate() {
            to.copy_from_slice(&line(y + r)[x..x + w])
        }
        let (u, v) = chroma.split_at_mut(cw * ch);
        for (r, (u, v)) in (u.chunks_exact_mut(cw).zip(v.chunks_exact_mut(cw))).enumerate() {
            let from = &self.data[self.chroma + (y / 2 + r) * self.stride..][x / 2 * 2..];
            for ((u, v), p) in u.iter_mut().zip(v).zip(from.as_chunks::<2>().0.iter()) {
                (*u, *v) = (p[0], p[1])
            }
        }
    }
    fn samples16(&self, [x, y, w, h]: [usize; 4], luma: &mut [u8], chroma: &mut [u8]) {
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let line = |at: usize| &self.data[at * self.stride..];
        let shift = 16 - self.depth;
        let get = |p: &[u8]| (u16::from_le_bytes([p[0], p[1]]) >> shift).to_le_bytes();
        for (r, to) in luma.chunks_exact_mut(2 * w).enumerate() {
            let from = line(y + r)[2 * x..].as_chunks::<2>().0.iter();
            for (to, p) in to.as_chunks_mut::<2>().0.iter_mut().zip(from) {
                to.copy_from_slice(&get(p))
            }
        }
        let (u, v) = chroma.split_at_mut(2 * cw * ch);
        let rows = u.chunks_exact_mut(2 * cw).zip(v.chunks_exact_mut(2 * cw));
        for (r, (u, v)) in rows.enumerate() {
            let from = &self.data[self.chroma + (y / 2 + r) * self.stride..][x / 2 * 4..];
            let to = u
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(v.as_chunks_mut::<2>().0.iter_mut());
            for ((u, v), p) in to.zip(from.as_chunks::<4>().0.iter()) {
                u.copy_from_slice(&get(p));
                v.copy_from_slice(&get(&p[2..]))
            }
        }
    }
    /// Queue a picture, whose size may not be that of the video.
    pub fn show(
        &self,
        m: &mut Media,
        (w, h): (usize, usize),
        signal: crate::color::Signal,
    ) -> Option<()> {
        let chroma = crate::color::Chroma::C420;
        if (w, h) != (m.w, m.h) {
            return crate::planar::show(m, &self.planes(w, h), (self.depth, chroma), signal);
        }
        m.native = Some((self.depth, chroma, signal));
        m.picture_sized(
            self.planar([0, 0, w, h]).into(),
            (self.depth, chroma),
            signal,
            (m.w, m.h),
        )
    }
    /// The planes as wide samples.
    pub fn planes(&self, w: usize, h: usize) -> [crate::planar::Plane; 3] {
        let bytes = self.planar([0, 0, w, h]);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let mut at = 0;
        [(w, h), (cw, ch), (cw, ch)].map(|(w, h)| {
            let n = w * h;
            let data = if self.depth > 8 {
                let part = &bytes[2 * at..2 * (at + n)];
                let pairs = part.as_chunks::<2>().0.iter();
                pairs.map(|p| u16::from_le_bytes([p[0], p[1]])).collect()
            } else {
                bytes[at..at + n].iter().map(|&v| v as u16).collect()
            };
            at += n;
            crate::planar::Plane {
                data,
                stride: w,
                w,
                h,
            }
        })
    }
}
#[test]
fn sheets_become_planes() {
    let data: Vec<u8> = (0..16 * 12).map(|v| v as u8).collect();
    let mut s = Sheet {
        data,
        stride: 16,
        chroma: 128,
        depth: 8,
    };
    let p = s.planar([2, 2, 5, 3]);
    assert_eq!(p[..5], [34, 35, 36, 37, 38]);
    assert_eq!(p[10..15], [66, 67, 68, 69, 70]);
    assert_eq!(
        p[15..],
        [146, 148, 150, 162, 164, 166, 147, 149, 151, 163, 165, 167]
    );
    s.depth = 10;
    let p = s.planar([2, 0, 2, 2]);
    assert_eq!(p.len(), 12);
    assert_eq!(p[..2], ((5 << 8 | 4u16) >> 6).to_le_bytes());
    let [y, u, v] = s.planes(4, 4);
    assert_eq!((y.data.len(), u.data.len(), v.data.len()), (16, 4, 4));
}

#[test]
fn ten_bit_crop_keeps_odd_row_and_last_chroma_pair() {
    let data = (1u16..=20).flat_map(|v| (v << 6).to_le_bytes()).collect();
    let sheet = Sheet {
        data,
        stride: 8,
        chroma: 24,
        depth: 10,
    };
    let bytes = sheet.planar([0, 0, 3, 3]);
    let samples = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect::<Vec<_>>();
    assert_eq!(
        samples,
        [1, 2, 3, 5, 6, 7, 9, 10, 11, 13, 15, 17, 19, 14, 16, 18, 20]
    );
}

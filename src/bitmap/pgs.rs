//! PGS palette updates, object fragments and timed display sets.
use super::*;

fn run(b: &mut &[u8], flags: u8) -> Option<(usize, u8)> {
    let mut n = (flags & 63) as usize;
    if flags & 64 != 0 {
        n = n * 256 + byte(b)? as usize
    }
    Some((n, if flags & 128 != 0 { byte(b)? } else { 0 }))
}
fn read_row(b: &mut &[u8], out: &mut Vec<u8>, end: usize) -> Option<()> {
    loop {
        let v = byte(b)?;
        let (n, color) = if v != 0 {
            (1, v)
        } else {
            let flags = byte(b)?;
            if flags == 0 {
                return (out.len() == end).then_some(());
            }
            run(b, flags)?
        };
        if n == 0 || out.len() + n > end {
            return None;
        }
        out.resize(out.len() + n, color)
    }
}
fn pgs_pixels(mut b: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || w * h > 16 << 20 {
        return None;
    }
    let mut out = vec![];
    for row in 1..=h {
        read_row(&mut b, &mut out, row * w)?;
    }
    Some(out)
}
/// Decode a PGS subtitle stream into timed rectangles. Returns `None` for
/// malformed or unsupported data.
pub fn pgs(mut b: &[u8]) -> Option<Vec<Bitmap>> {
    let mut display = DisplaySet::default();
    while !b.is_empty() {
        if b.get(..2)? != b"PG" {
            return None;
        }
        let t = u32::from_be_bytes(b.get(2..6)?.try_into().ok()?) as f64 / 90000.;
        let kind = *b.get(10)?;
        let n = word(b, 11)?;
        let data = b.get(13..13 + n)?;
        b = &b[13 + n..];
        match kind {
            0x16 => display.composition(data, t)?,
            0x14 => display.palette(data)?,
            0x15 => display.object(data)?,
            0x80 => display.finish()?,
            _ => (),
        }
    }

    (!display.out.is_empty()).then_some(display.out)
}

struct Image<D> {
    w: usize,
    h: usize,
    pixels: D,
}

#[derive(Default)]
struct DisplaySet {
    palettes: HashMap<u8, Arc<Palette>>,
    objects: HashMap<usize, Image<Arc<Vec<u8>>>>,
    pending: HashMap<usize, Image<Vec<u8>>>,
    entries: Vec<(usize, usize, usize)>,
    out: Vec<Bitmap>,
    canvas: (usize, usize),
    start: f64,
    id: u8,
    total: usize,
    first: usize,
}

impl DisplaySet {
    fn composition(&mut self, data: &[u8], t: f64) -> Option<()> {
        for old in &mut self.out[self.first..] {
            old.end = t;
        }
        self.first = self.out.len();
        self.start = t;
        self.canvas = (word(data, 0)?, word(data, 2)?);
        if self.canvas.0 == 0 || self.canvas.1 == 0 {
            return None;
        }
        if *data.get(7)? & 128 != 0 {
            self.objects.clear();
            self.palettes.clear();
            self.pending.clear();
        }
        self.id = *data.get(9)?;
        self.entries.clear();
        let mut p = 11;
        for _ in 0..*data.get(10)? {
            let obj = word(data, p)?;
            let flags = *data.get(p + 3)?;
            self.entries
                .push((obj, word(data, p + 4)?, word(data, p + 6)?));
            p += if flags & 128 != 0 { 16 } else { 8 };
        }

        Some(())
    }
    fn palette(&mut self, data: &[u8]) -> Option<()> {
        let key = *data.first()?;
        let mut table = self
            .palettes
            .get(&key)
            .map_or([[0; 4]; 256], |v: &Arc<Palette>| **v);
        for p in data.get(2..)?.as_chunks::<5>().0.iter() {
            let y = (p[1] as i32 - 16) * 298;
            let v = p[2] as i32 - 128;
            let u = p[3] as i32 - 128;
            let rgb = if self.canvas.1 >= 720 {
                [y + 459 * v, y - 55 * u - 136 * v, y + 541 * u]
            } else {
                [y + 409 * v, y - 100 * u - 208 * v, y + 516 * u]
            };
            let [r, g, b] = rgb.map(|c| ((c + 128) >> 8).clamp(0, 255) as u8);
            table[p[0] as usize] = [r, g, b, p[4]];
        }
        self.palettes.insert(key, Arc::new(table));

        Some(())
    }
    fn object(&mut self, data: &[u8]) -> Option<()> {
        let key = word(data, 0)?;
        let flags = *data.get(3)?;
        if flags & 128 != 0 {
            self.pending.insert(
                key,
                Image {
                    w: word(data, 7)?,
                    h: word(data, 9)?,
                    pixels: data.get(11..)?.to_vec(),
                },
            );
        } else {
            self.pending
                .get_mut(&key)?
                .pixels
                .extend_from_slice(data.get(4..)?);
        }
        if flags & 64 != 0 {
            self.finish_object(key)?;
        }
        Some(())
    }
    fn finish_object(&mut self, key: usize) -> Option<()> {
        let Image { w, h, pixels } = self.pending.remove(&key)?;
        self.total = self.total.checked_add(w.checked_mul(h)?)?;
        if self.total > MAX {
            return None;
        }

        self.objects.insert(
            key,
            Image {
                w,
                h,
                pixels: Arc::new(pgs_pixels(&pixels, w, h)?),
            },
        );
        Some(())
    }
    fn finish(&mut self) -> Option<()> {
        let (canvas, start) = (self.canvas, self.start);
        for &(key, x, y) in &self.entries {
            let Image { w, h, pixels } = self.objects.get(&key)?;
            if x + w > canvas.0 || y + h > canvas.1 || self.out.len() >= 100000 {
                return None;
            }
            self.out.push(Bitmap {
                start,
                end: start + 5.,
                canvas,
                x,
                y,
                w: *w,
                h: *h,
                pixels: Arc::clone(pixels),
                palette: Arc::clone(self.palettes.get(&self.id)?),
            });
        }

        Some(())
    }
}
#[test]
fn sup_segments() {
    let mut stream = vec![];
    let mut segment = |kind, pts: u32, payload: &[u8]| {
        stream.extend(b"PG");
        stream.extend(pts.to_be_bytes());
        stream.extend([0; 4]);
        stream.push(kind);
        stream.extend((payload.len() as u16).to_be_bytes());
        stream.extend(payload);
    };
    segment(
        0x16,
        90000,
        &[0, 8, 0, 6, 0, 0, 0, 128, 0, 0, 1, 0, 1, 0, 0, 0, 3, 0, 2],
    );
    segment(0x14, 90000, &[0, 0, 1, 235, 128, 128, 128]);
    segment(0x15, 90000, &[0, 1, 0, 128, 0, 0, 8, 0, 2, 0, 1, 1]);
    segment(0x15, 90000, &[0, 1, 0, 64, 1, 0, 0]);
    segment(0x80, 90000, &[]);
    segment(0x16, 270000, &[0, 8, 0, 6, 0, 0, 1, 0, 0, 0, 0]);
    segment(0x80, 270000, &[]);
    let frames = pgs(&stream).unwrap();
    let f = &frames[0];
    assert_eq!((f.start, f.end, f.x, f.y), (1., 3., 3, 2));
    assert_eq!(f.rgba(), [255, 255, 255, 128, 255, 255, 255, 128]);
    for n in 0..stream.len() {
        let _ = pgs(&stream[..n]);
    }
    assert!(pgs_pixels(&[0, 5, 0, 0], 2, 1).is_none());
}
#[test]
fn palette_changes_apply_only_to_later_display_sets() {
    let mut stream = vec![];
    let mut push = |t: u32, kind, data: &[u8]| {
        stream.extend(b"PG");
        stream.extend(t.to_be_bytes());
        stream.extend([0; 4]);
        stream.push(kind);
        stream.extend((data.len() as u16).to_be_bytes());
        stream.extend(data);
    };
    let position = [0, 8, 0, 6, 0, 0, 0, 0, 0, 2, 1, 0, 1, 0, 0, 0, 0, 0, 0];
    push(0, 0x16, &position);
    push(0, 0x14, &[2, 0, 1, 235, 128, 128, 255]);
    push(0, 0x15, &[0, 1, 0, 192, 0, 0, 7, 0, 1, 0, 1, 1, 0, 0]);
    push(0, 0x80, &[]);
    push(90000, 0x16, &position);
    push(90000, 0x14, &[2, 1, 1, 16, 128, 128, 64]);
    push(90000, 0x80, &[]);
    let frames = pgs(&stream).unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].end, frames[1].start);
    assert_eq!(frames[0].rgba(), [255, 255, 255, 255]);
    assert_eq!(frames[1].rgba(), [0, 0, 0, 64]);
    assert!(Arc::ptr_eq(&frames[0].pixels, &frames[1].pixels));
}

#[test]
fn long_coloured_run_requires_both_count_and_colour() {
    let data = [0, 0xc1, 1, 7, 0, 0];
    assert_eq!(pgs_pixels(&data, 257, 1).unwrap(), vec![7; 257]);
    for end in 0..data.len() {
        assert!(pgs_pixels(&data[..end], 257, 1).is_none());
    }
    assert!(pgs_pixels(&data, 256, 1).is_none());
}

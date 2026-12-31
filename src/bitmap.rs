// External bitmap subtitle tracks. Keep the indexed pixels and their palette
// together so palette changes never recolor earlier display sets.
use std::{collections::HashMap, io::Read, path::Path, sync::Arc};
type Palette = [[u8; 4]; 256];
const MAX: usize = 128 << 20;
/// Timed subtitle rectangle with its own indexed pixels and shared palette.
pub struct Bitmap {
    /// Cue start in seconds.
    pub start: f64,
    /// Cue end in seconds.
    pub end: f64,
    /// Reference canvas width and height in pixels.
    pub canvas: (usize, usize),
    /// Left edge in canvas pixels.
    pub x: usize,
    /// Top edge in canvas pixels.
    pub y: usize,
    /// Subtitle width in pixels.
    pub w: usize,
    /// Subtitle height in pixels.
    pub h: usize,
    pixels: Arc<Vec<u8>>,
    palette: Arc<Palette>,
}
impl Bitmap {
    /// Expand the palette into a fresh buffer of RGBA bytes in row order.
    pub fn rgba(&self) -> Vec<u8> {
        self.pixels
            .iter()
            .flat_map(|&v| self.palette[v as usize])
            .collect()
    }
}
fn word(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize)
}
fn byte(b: &mut &[u8]) -> Option<u8> {
    let (v, rest) = b.split_first()?;
    *b = rest;
    Some(*v)
}
fn pgs_pixels(mut b: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || w * h > 16 << 20 {
        return None;
    }
    let mut out = vec![];
    for row in 1..=h {
        loop {
            let v = byte(&mut b)?;
            let (n, color) = if v != 0 {
                (1, v)
            } else {
                let flags = byte(&mut b)?;
                if flags == 0 {
                    if out.len() != row * w {
                        return None;
                    }
                    break;
                }
                let mut n = (flags & 63) as usize;
                if flags & 64 != 0 {
                    n = n * 256 + byte(&mut b)? as usize
                }
                (n, if flags & 128 != 0 { byte(&mut b)? } else { 0 })
            };
            if n == 0 || out.len() + n > row * w {
                return None;
            }
            out.resize(out.len() + n, color)
        }
    }
    Some(out)
}
/// Decode a PGS subtitle stream into timed rectangles. Returns `None` for
/// malformed or unsupported data.
pub fn pgs(mut b: &[u8]) -> Option<Vec<Bitmap>> {
    let mut palettes = HashMap::new();
    let mut objects = HashMap::new();
    let mut pending = HashMap::new();
    let mut entries = vec![];
    let mut out: Vec<Bitmap> = vec![];
    let mut canvas = (0, 0);
    let mut start = 0.;
    let mut id = 0;
    let mut total = 0;
    let mut first = 0;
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
            0x16 => {
                for old in &mut out[first..] {
                    old.end = t;
                }
                first = out.len();
                start = t;
                canvas = (word(data, 0)?, word(data, 2)?);
                if canvas.0 == 0 || canvas.1 == 0 {
                    return None;
                }
                if *data.get(7)? & 128 != 0 {
                    objects.clear();
                    palettes.clear();
                    pending.clear();
                }
                id = *data.get(9)?;
                entries.clear();
                let mut p = 11;
                for _ in 0..*data.get(10)? {
                    let obj = word(data, p)?;
                    let flags = *data.get(p + 3)?;
                    entries.push((obj, word(data, p + 4)?, word(data, p + 6)?));
                    p += if flags & 128 != 0 { 16 } else { 8 };
                }
            }
            0x14 => {
                let key = *data.first()?;
                let mut table = palettes
                    .get(&key)
                    .map_or([[0; 4]; 256], |v: &Arc<Palette>| **v);
                for p in data.get(2..)?.as_chunks::<5>().0.iter() {
                    let y = (p[1] as i32 - 16) * 298;
                    let v = p[2] as i32 - 128;
                    let u = p[3] as i32 - 128;
                    let rgb = if canvas.1 >= 720 {
                        [y + 459 * v, y - 55 * u - 136 * v, y + 541 * u]
                    } else {
                        [y + 409 * v, y - 100 * u - 208 * v, y + 516 * u]
                    };
                    let [r, g, b] = rgb.map(|c| ((c + 128) >> 8).clamp(0, 255) as u8);
                    table[p[0] as usize] = [r, g, b, p[4]];
                }
                palettes.insert(key, Arc::new(table));
            }
            0x15 => {
                let key = word(data, 0)?;
                let flags = *data.get(3)?;
                if flags & 128 != 0 {
                    pending.insert(
                        key,
                        (word(data, 7)?, word(data, 9)?, data.get(11..)?.to_vec()),
                    );
                } else {
                    pending.get_mut(&key)?.2.extend_from_slice(data.get(4..)?);
                }
                if flags & 64 != 0 {
                    let (w, h, raw) = pending.remove(&key)?;
                    total += w * h;
                    if total > MAX {
                        return None;
                    }
                    objects.insert(key, (w, h, Arc::new(pgs_pixels(&raw, w, h)?)));
                }
            }
            0x80 => {
                for &(key, x, y) in &entries {
                    let (w, h, pixels) = objects.get(&key)?;
                    if x + w > canvas.0 || y + h > canvas.1 || out.len() >= 100000 {
                        return None;
                    }
                    out.push(Bitmap {
                        start,
                        end: start + 5.,
                        canvas,
                        x,
                        y,
                        w: *w,
                        h: *h,
                        pixels: Arc::clone(pixels),
                        palette: Arc::clone(palettes.get(&id)?),
                    });
                }
            }
            _ => (),
        }
    }
    (!out.is_empty()).then_some(out)
}
fn nibble(b: &[u8], pos: &mut usize) -> Option<usize> {
    let v = b.get(*pos / 2)?;
    let n = if *pos % 2 == 0 { v >> 4 } else { v & 15 };
    *pos += 1;
    Some(n as usize)
}
fn spu(b: &[u8], canvas: (usize, usize), colors: &[[u8; 3]; 16], base: f64) -> Option<Bitmap> {
    let end = word(b, 0)?;
    let b = b.get(..end)?;
    let commands = word(b, 2)?;
    let (mut p, mut start, mut stop) = (commands, base, base + 5.);
    let (mut indices, mut alpha) = (0x3210, 0xfff0);
    let (mut offsets, mut bounds) = (None, None);
    for _ in 0..64 {
        let t = base + word(b, p)? as f64 * 1024. / 90000.;
        let next = word(b, p + 2)?;
        let prev = p;
        p += 4;
        loop {
            let command = *b.get(p)?;
            p += 1;
            match command {
                0 | 1 => start = t,
                2 => stop = t,
                3 => {
                    indices = word(b, p)?;
                    p += 2
                }
                4 => {
                    alpha = word(b, p)?;
                    p += 2
                }
                5 => {
                    bounds = Some((
                        word(b, p)? >> 4,
                        word(b, p + 1)? & 4095,
                        word(b, p + 3)? >> 4,
                        word(b, p + 4)? & 4095,
                    ));
                    p += 6;
                }
                6 => {
                    offsets = Some([word(b, p)?, word(b, p + 2)?]);
                    p += 4;
                }
                255 => break,
                _ => return None,
            }
        }
        if next <= prev {
            break;
        }
        p = next;
    }
    let (x, right, y, bottom) = bounds?;
    if right >= canvas.0 || bottom >= canvas.1 || right < x || bottom < y {
        return None;
    }
    let (w, h) = (right + 1 - x, bottom + 1 - y);
    let mut palette = [[0; 4]; 256];
    for i in 0..4 {
        let [r, g, b] = colors[(indices >> (4 * i)) & 15];
        palette[i] = [r, g, b, ((alpha >> (4 * i)) & 15) as u8 * 17];
    }
    let mut pixels = vec![0; w * h];
    for (field, offset) in offsets?.into_iter().enumerate() {
        let mut pos = offset * 2;
        let plane = b.get(..commands)?;
        for line in (field..h).step_by(2) {
            let mut x = 0;
            while x < w {
                let mut code = nibble(plane, &mut pos)?;
                for limit in [4, 16, 64] {
                    if code >= limit {
                        break;
                    }
                    code = code * 16 + nibble(plane, &mut pos)?;
                }
                let count = if code < 4 { w - x } else { code >> 2 };
                if x + count > w {
                    return None;
                }
                pixels[line * w + x..line * w + x + count].fill((code & 3) as u8);
                x += count;
            }
            pos = pos.next_multiple_of(2);
        }
    }
    Some(Bitmap {
        start,
        end: stop,
        canvas,
        x,
        y,
        w,
        h,
        pixels: Arc::new(pixels),
        palette: Arc::new(palette),
    })
}
pub(crate) fn menu_spu(
    data: &[u8],
    canvas: (usize, usize),
    colors: &[[u8; 3]; 16],
) -> Option<Bitmap> {
    spu(&pes(data, 0x20)?, canvas, colors, 0.)
}
impl Bitmap {
    pub(crate) fn indexed(&self) -> (&[u8], &[[u8; 4]]) {
        (&self.pixels, &self.palette[..4])
    }
}
fn pes(mut bytes: &[u8], stream: u8) -> Option<Vec<u8>> {
    let mut out = vec![];
    while !bytes.is_empty() {
        let at = bytes.windows(4).position(|s| s == [0, 0, 1, 0xbd])?;
        let size = word(bytes, at + 4)?;
        let packet = bytes.get(at + 6..at + 6 + size)?;
        bytes = &bytes[at + 6 + size..];
        let off = 3 + *packet.get(2)? as usize;
        if *packet.get(off)? != stream {
            continue;
        }
        out.extend_from_slice(&packet[off + 1..]);
        if out.len() >= 2 && out.len() >= word(&out, 0)? {
            return Some(out);
        }
    }
    None
}
/// Decode VobSub rectangles from index text and its matching binary stream.
/// Returns `None` when the index or packets cannot be decoded.
pub fn vobsub(idx: &str, sub: &[u8]) -> Option<Vec<Bitmap>> {
    let mut canvas = (720, 480);
    let mut colors = [[0; 3]; 16];
    let mut track = 0;
    let mut out = vec![];
    let mut total = 0;
    for line in idx.lines().map(str::trim) {
        if let Some(size) = line.strip_prefix("size: ") {
            let (w, h) = size.split_once('x')?;
            canvas = (w.parse().ok()?, h.parse().ok()?);
        } else if let Some(s) = line.strip_prefix("palette: ") {
            for (i, color) in s.split(',').take(16).enumerate() {
                let v = u32::from_str_radix(color.trim(), 16).ok()?;
                colors[i] = [(v >> 16) as u8, (v >> 8) as u8, v as u8];
            }
        } else if line.starts_with("id:") {
            if !out.is_empty() {
                break;
            }
            track = line
                .split_once("index:")?
                .1
                .trim()
                .parse::<u8>()
                .ok()?
                .min(31);
        } else if let Some(s) = line.strip_prefix("timestamp: ") {
            let (t, pos) = s.split_once(", filepos:")?;
            let offset = usize::from_str_radix(pos.trim(), 16).ok()?;
            let (stamp, ms) = t.rsplit_once(':')?;
            let start = stamp
                .split(':')
                .try_fold(0., |n, v| Some(n * 60. + v.parse::<u32>().ok()? as f64))?
                + ms.parse::<u32>().ok()? as f64 / 1000.;
            let packet = pes(sub.get(offset..)?, 0x20 + track)?;
            let bitmap = spu(&packet, canvas, &colors, start)?;
            total += bitmap.w * bitmap.h;
            if total > MAX || out.len() >= 100000 {
                return None;
            }
            out.push(bitmap)
        }
    }
    (!out.is_empty()).then_some(out)
}
fn read(path: &Path) -> Option<Vec<u8>> {
    let file = crate::system::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX as u64 {
        return None;
    }
    // The file may still be growing after the size check.
    let mut data = vec![];
    file.take(MAX as u64 + 1).read_to_end(&mut data).ok()?;
    (data.len() <= MAX).then_some(data)
}
/// Read a local `.sup` file or a matching `.idx` and `.sub` pair. Returns
/// `None` on read or decode failure or if a file exceeds 128 MiB.
pub fn load(path: &Path) -> Option<Vec<Bitmap>> {
    if crate::text::extension(path) == "sup" {
        pgs(&read(path)?)
    } else {
        let idx = read(&path.with_extension("idx"))?;
        vobsub(
            std::str::from_utf8(&idx).ok()?,
            &read(&path.with_extension("sub"))?,
        )
    }
}

#[test]
fn bitmap_inputs_must_be_bounded_ordinary_files() {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), b"PG").unwrap();
    assert_eq!(read(file.path()).unwrap(), b"PG");
    file.as_file().set_len(MAX as u64 + 1).unwrap();
    assert!(read(file.path()).is_none());
    #[cfg(unix)]
    assert!(read(Path::new("/dev/null")).is_none());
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
fn dvd_fields() {
    let mut packet = vec![
        0, 0, 0, 6, 0x90, 0xa0, 0, 0, 0, 6, 1, 3, 0x32, 0x10, 4, 0xff, 0xf0, 5, 0, 0, 1, 0, 0, 1,
        6, 0, 4, 0, 5, 255,
    ];
    packet[1] = packet.len() as u8;
    let mut pes = vec![0, 0, 1, 0xbd, 0, packet.len() as u8 + 4, 128, 0, 0, 0x20];
    pes.extend(packet);
    let f = vobsub(
        "size: 2x2\n\
        palette: 000000, ff0000, 00ff00\n\
        id: en, index: 0\n\
        timestamp: 00:00:02:500, filepos: 000000000",
        &pes,
    )
    .unwrap();
    assert_eq!(f[0].start, 2.5);
    assert_eq!(
        f[0].rgba(),
        [
            255, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255
        ]
    );
}

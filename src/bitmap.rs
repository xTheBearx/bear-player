// External bitmap subtitle tracks. Keep the indexed pixels and their palette
// together so palette changes never recolor earlier display sets.
use std::{collections::HashMap, io::Read, path::Path, sync::Arc};

mod pgs;
pub use pgs::pgs;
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
fn nibble(b: &[u8], pos: &mut usize) -> Option<usize> {
    let v = b.get(*pos / 2)?;
    let n = if *pos % 2 == 0 { v >> 4 } else { v & 15 };
    *pos += 1;
    Some(n as usize)
}
fn spu_palette(colors: &[[u8; 3]; 16], indices: usize, alpha: usize) -> Palette {
    let mut palette = [[0; 4]; 256];
    for i in 0..4 {
        let [r, g, b] = colors[(indices >> (4 * i)) & 15];
        palette[i] = [r, g, b, ((alpha >> (4 * i)) & 15) as u8 * 17];
    }

    palette
}
fn spu(b: &[u8], canvas: (usize, usize), colors: &[[u8; 3]; 16], base: f64) -> Option<Bitmap> {
    let end = word(b, 0)?;
    let b = b.get(..end)?;
    let commands = word(b, 2)?;
    let control = spu_control(b, commands, base)?;
    let (x, right, y, bottom) = control.bounds?;
    if right >= canvas.0 || bottom >= canvas.1 || right < x || bottom < y {
        return None;
    }
    let (w, h) = (right + 1 - x, bottom + 1 - y);
    let palette = spu_palette(colors, control.indices, control.alpha);
    let pixels = spu_pixels(b.get(..commands)?, w, h, control.offsets?)?;
    Some(Bitmap {
        start: control.start,
        end: control.stop,
        canvas,
        x,
        y,
        w,
        h,
        pixels: Arc::new(pixels),
        palette: Arc::new(palette),
    })
}

struct SpuControl {
    start: f64,
    stop: f64,
    indices: usize,
    alpha: usize,
    offsets: Option<[usize; 2]>,
    bounds: Option<(usize, usize, usize, usize)>,
}
fn spu_control(b: &[u8], commands: usize, base: f64) -> Option<SpuControl> {
    let mut control = SpuControl {
        start: base,
        stop: base + 5.,
        indices: 0x3210,
        alpha: 0xfff0,
        offsets: None,
        bounds: None,
    };
    let mut p = commands;
    for _ in 0..64 {
        let t = base + word(b, p)? as f64 * 1024. / 90000.;
        let next = word(b, p + 2)?;
        let prev = p;
        control.commands(b, p + 4, t)?;
        if next <= prev {
            break;
        }
        p = next;
    }
    Some(control)
}
impl SpuControl {
    fn commands(&mut self, b: &[u8], mut p: usize, t: f64) -> Option<()> {
        loop {
            let command = *b.get(p)?;
            p += 1;
            match command {
                0 | 1 => self.start = t,
                2 => self.stop = t,
                3 | 4 => {
                    let value = word(b, p)?;
                    if command == 3 {
                        self.indices = value
                    } else {
                        self.alpha = value
                    }
                    p += 2
                }
                5 => {
                    self.bounds = Some(bounds(b, p)?);
                    p += 6;
                }
                6 => {
                    self.offsets = Some([word(b, p)?, word(b, p + 2)?]);
                    p += 4;
                }
                255 => return Some(()),
                _ => return None,
            }
        }
    }
}
fn bounds(b: &[u8], p: usize) -> Option<(usize, usize, usize, usize)> {
    Some((
        word(b, p)? >> 4,
        word(b, p + 1)? & 4095,
        word(b, p + 3)? >> 4,
        word(b, p + 4)? & 4095,
    ))
}
fn spu_run(plane: &[u8], pos: &mut usize) -> Option<usize> {
    let mut code = nibble(plane, pos)?;
    for limit in [4, 16, 64] {
        if code >= limit {
            break;
        }
        code = code * 16 + nibble(plane, pos)?;
    }

    Some(code)
}
fn spu_row(plane: &[u8], pos: &mut usize, row: &mut [u8]) -> Option<()> {
    let w = row.len();
    let mut x = 0;
    while x < w {
        let code = spu_run(plane, pos)?;
        let count = if code < 4 { w - x } else { code >> 2 };
        row.get_mut(x..x + count)?.fill((code & 3) as u8);
        x += count;
    }
    Some(())
}
fn spu_pixels(plane: &[u8], w: usize, h: usize, offsets: [usize; 2]) -> Option<Vec<u8>> {
    let mut pixels = vec![0; w * h];
    for (field, offset) in offsets.into_iter().enumerate() {
        let mut pos = offset * 2;
        for line in (field..h).step_by(2) {
            let row = &mut pixels[line * w..][..w];
            spu_row(plane, &mut pos, row)?;
            pos = pos.next_multiple_of(2);
        }
    }

    Some(pixels)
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

fn timestamp(s: &str) -> Option<(usize, f64)> {
    let (t, pos) = s.split_once(", filepos:")?;
    let offset = usize::from_str_radix(pos.trim(), 16).ok()?;
    let (stamp, ms) = t.rsplit_once(':')?;
    let start = stamp
        .split(':')
        .try_fold(0., |n, v| Some(n * 60. + v.parse::<u32>().ok()? as f64))?
        + ms.parse::<u32>().ok()? as f64 / 1000.;
    Some((offset, start))
}
fn palette(s: &str, colors: &mut [[u8; 3]; 16]) -> Option<()> {
    for (i, color) in s.split(',').take(16).enumerate() {
        let v = u32::from_str_radix(color.trim(), 16).ok()?;
        colors[i] = [(v >> 16) as u8, (v >> 8) as u8, v as u8];
    }
    Some(())
}
fn track_index(line: &str) -> Option<u8> {
    Some(
        line.split_once("index:")?
            .1
            .trim()
            .parse::<u8>()
            .ok()?
            .min(31),
    )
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
            palette(s, &mut colors)?;
        } else if line.starts_with("id:") {
            if !out.is_empty() {
                break;
            }
            track = track_index(line)?;
        } else if let Some(s) = line.strip_prefix("timestamp: ") {
            let (offset, start) = timestamp(s)?;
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

#[test]
fn spu_rejects_runs_past_the_right_edge_and_truncated_commands() {
    let mut packet = [
        0, 23, 0, 5, 0x90, 0, 0, 0, 5, 1, 5, 0, 0, 0, 0, 0, 0, 6, 0, 4, 0, 4, 255,
    ];
    let colors = [[99; 3]; 16];
    assert!(spu(&packet, (1, 1), &colors, 0.).is_none());
    packet[4] = 0x50;
    let frame = spu(&packet, (1, 1), &colors, 0.).unwrap();
    assert_eq!(frame.rgba(), [99, 99, 99, 255]);
    for end in 5..packet.len() {
        packet[1] = end as u8;
        assert!(spu(&packet[..end], (1, 1), &colors, 0.).is_none());
    }
}

#[test]
fn spu_run_consumes_exactly_the_required_nibbles() {
    for (bytes, expected, n) in [
        ([0x50, 0], 5, 1),
        ([0x11, 0], 17, 2),
        ([0x05, 0x10], 81, 3),
        ([0, 3], 3, 4),
    ] {
        let mut pos = 0;
        assert_eq!(spu_run(&bytes, &mut pos), Some(expected));
        assert_eq!(pos, n);
    }
}

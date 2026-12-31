//! Composite GIF rectangles and dispose colour and opacity together.

use super::{LIMIT, Media, Photo, blocks, lzw, table, take, word};
use crate::{index, photos::Animation, timing::Timeline};

struct Canvas {
    global: Vec<u8>,
    background: [u8; 3],
    rgb: Vec<u8>,
    alpha: Vec<u8>,
    control: Control,
}

#[derive(Default)]
struct Control {
    transparent: Option<u8>,
    disposal: u8,
    delay: usize,
}

struct Tile {
    x: usize,
    y: usize,
    cols: usize,
    rows: usize,
    interlaced: bool,
    palette: Vec<u8>,
    values: Vec<u8>,
}

impl Tile {
    fn read(b: &mut &[u8], m: &Media, global: &[u8]) -> Option<Self> {
        let d = take(b, 9)?;
        let (x, y) = (word(d, 0)?, word(d, 2)?);
        let (cols, rows) = (word(d, 4)?, word(d, 6)?);
        if cols == 0 || rows == 0 || x + cols > m.w || y + rows > m.h {
            return None;
        }
        let local = table(b, d[8])?;
        let bits = take(b, 1)?[0] as usize;
        Some(Self {
            x,
            y,
            cols,
            rows,
            interlaced: d[8] & 64 != 0,
            palette: if local.is_empty() { global } else { local }.to_vec(),
            values: lzw(&blocks(b)?, bits, cols * rows)?,
        })
    }

    fn scanlines(&self) -> impl Iterator<Item = usize> {
        let passes: &[(usize, usize)] = if self.interlaced {
            &[(0, 8), (4, 8), (2, 4), (1, 2)]
        } else {
            &[(0, 1)]
        };
        passes
            .iter()
            .flat_map(|&(start, step)| (start..self.rows).step_by(step))
    }
}

impl Canvas {
    fn new(m: &mut Media, b: &mut &[u8]) -> Option<Self> {
        let header = take(b, 13)?;
        if !matches!(&header[..6], b"GIF87a" | b"GIF89a") {
            return None;
        }
        m.dimensions(word(header, 6)?, word(header, 8)?, 10.)?;
        let global = table(b, header[10])?;
        let bg = header[11] as usize * 3;
        let background = global.get(bg..bg + 3).unwrap_or(&[0, 0, 0]);
        Some(Self {
            global: global.to_vec(),
            background: background.try_into().ok()?,
            rgb: background.repeat(m.w * m.h),
            alpha: vec![255; m.w * m.h],
            control: Control::default(),
        })
    }

    fn extension(&mut self, b: &mut &[u8]) -> Option<()> {
        let kind = take(b, 1)?[0];
        if kind == 0xf9 {
            let len = take(b, 1)?[0] as usize;
            let ext = take(b, len)?;
            let flags = *ext.first()?;
            self.control = Control {
                disposal: (flags >> 2) & 7,
                transparent: if flags & 1 != 0 {
                    Some(*ext.get(3)?)
                } else {
                    None
                },
                delay: word(ext, 1)?,
            };
        }
        // Application and comment blocks need no allocation.
        skip_blocks(b)
    }

    fn draw(&mut self, m: &mut Media, b: &mut &[u8], save: bool) -> Option<()> {
        let count = m.frames.len() + 1;
        if m.w * m.h * 4 > LIMIT / count || count > 100_000 {
            return None;
        }
        let tile = Tile::read(b, m, &self.global)?;
        let control = std::mem::take(&mut self.control);
        let clear = control.transparent.is_some();
        if count == 1 && m.origin == 0 && clear {
            self.alpha.fill(0);
            self.rgb.fill(0);
        }
        let restore = control.disposal == 3;
        let saved = restore.then(|| (self.rgb.clone(), self.alpha.clone()));
        self.paint(m.w, &tile, control.transparent)?;
        if save {
            self.capture(m);
        }
        if let Some(old) = saved {
            (self.rgb, self.alpha) = old;
        } else if control.disposal == 2 {
            self.clear(m.w, &tile, clear);
        }
        Some(())
    }

    fn paint(&mut self, w: usize, tile: &Tile, skip: Option<u8>) -> Option<()> {
        let lines = tile.values.chunks_exact(tile.cols);
        for (row, line) in tile.scanlines().zip(lines) {
            let first = (row + tile.y) * w + tile.x;
            for (col, &value) in line.iter().enumerate() {
                if Some(value) == skip {
                    continue;
                }
                let i = first + col;
                let j = 3 * value as usize;
                let color = tile.palette.get(j..j + 3)?;
                self.alpha[i] = 255;
                self.rgb[3 * i..3 * i + 3].copy_from_slice(color);
            }
        }
        Some(())
    }

    fn capture(&self, m: &mut Media) {
        m.frames.push(self.rgb.clone());
        m.push_photo(Photo {
            depth: 8,
            alpha: if self.alpha.contains(&0) {
                self.alpha.clone()
            } else {
                vec![]
            },
            ..Photo::default()
        });
    }

    fn clear(&mut self, w: usize, tile: &Tile, transparent: bool) {
        let color = if transparent {
            &[0, 0, 0]
        } else {
            &self.background
        };
        for row in tile.y..tile.y + tile.rows {
            let first = row * w + tile.x;
            for i in first..first + tile.cols {
                self.alpha[i] = if transparent { 0 } else { 255 };
                self.rgb[3 * i..3 * i + 3].copy_from_slice(color);
            }
        }
    }
}

impl Canvas {
    /// Walk the sub-block structure without decompressing the image data.
    fn timing(&mut self, mut b: &[u8]) -> Option<Vec<f64>> {
        let mut delays = vec![];
        loop {
            index::active()?;
            match take(&mut b, 1)?[0] {
                0x3b => break,
                0x21 => self.extension(&mut b)?,
                0x2c if delays.len() < 100_000 => {
                    let d = take(&mut b, 9)?;
                    table(&mut b, d[8])?;
                    take(&mut b, 1)?;
                    skip_blocks(&mut b)?;
                    let control = std::mem::take(&mut self.control);
                    let delay = control.delay as f64 / 100.;
                    delays.push(if delay == 0. { 0.1 } else { delay });
                }
                _ => return None,
            }
        }
        self.control = Control::default();
        Some(delays)
    }

    fn next(&mut self, m: &mut Media, b: &mut &[u8], save: bool) -> Option<()> {
        loop {
            index::active()?;
            match take(b, 1)?[0] {
                0x21 => self.extension(b)?,
                0x2c => return self.draw(m, b, save),
                _ => return None,
            }
        }
    }
}

fn skip_blocks(b: &mut &[u8]) -> Option<()> {
    loop {
        let len = take(b, 1)?[0] as usize;
        if len == 0 {
            return Some(());
        }
        take(b, len)?;
    }
}

pub(crate) fn decode(bytes: &[u8], playback: bool) -> Option<Media> {
    let mut m = Media::default();
    let mut b = bytes;
    let mut canvas = Canvas::new(&mut m, &mut b)?;
    let delays = canvas.timing(b)?;
    let size = (m.w as u32, m.h as u32);
    if Animation::needed(size, 8, delays.len(), playback)? {
        return play(b, canvas, m, delays);
    }
    let mut times = vec![];
    let mut elapsed = 0.;
    for &delay in &delays {
        times.push(elapsed);
        canvas.next(&mut m, &mut b, true)?;
        elapsed += delay;
    }
    let tail = if delays.len() == 1 {
        5.
    } else {
        *delays.last()?
    };
    m.timeline = Timeline::ordered(times, tail)?.0;
    Some(m)
}

fn play(b: &[u8], mut c: Canvas, m: Media, delays: Vec<f64>) -> Option<Media> {
    let (w, h) = (m.w, m.h);
    let blocks = b.to_vec();
    let (mut at, mut cursor) = (0, 0);
    Animation::start(delays.into_iter(), move |i| {
        let mut m = Media::default();
        m.dimensions(w, h, 10.)?;
        if i < cursor {
            for pixel in c.rgb.as_chunks_mut::<3>().0 {
                *pixel = c.background;
            }
            c.alpha.fill(255);
            c.control = Control::default();
            (at, cursor) = (0, 0);
        }
        let mut b = &blocks[at..];
        while cursor <= i {
            m.origin = cursor;
            c.next(&mut m, &mut b, cursor == i)?;
            at = blocks.len() - b.len();
            cursor += 1;
        }
        Some(m)
    })
}

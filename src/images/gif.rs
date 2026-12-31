//! Composite GIF rectangles and dispose colour and opacity together.

use super::{LIMIT, Media, Photo, blocks, lzw, table, take, word};

pub(super) struct Canvas<'a> {
    global: &'a [u8],
    background: &'a [u8],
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

struct Tile<'a> {
    x: usize,
    y: usize,
    cols: usize,
    rows: usize,
    interlaced: bool,
    palette: &'a [u8],
    values: Vec<u8>,
}

impl<'a> Tile<'a> {
    fn read(b: &mut &'a [u8], m: &Media, global: &'a [u8]) -> Option<Self> {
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
            palette: if local.is_empty() { global } else { local },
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

impl<'a> Canvas<'a> {
    pub(super) fn new(m: &mut Media, b: &mut &'a [u8]) -> Option<Self> {
        let header = take(b, 13)?;
        if !matches!(&header[..6], b"GIF87a" | b"GIF89a") {
            return None;
        }
        m.dimensions(word(header, 6)?, word(header, 8)?, 10.)?;
        let global = table(b, header[10])?;
        let bg = header[11] as usize * 3;
        let background = global.get(bg..bg + 3).unwrap_or(&[0, 0, 0]);
        Some(Self {
            global,
            background,
            rgb: background.repeat(m.w * m.h),
            alpha: vec![255; m.w * m.h],
            control: Control::default(),
        })
    }

    pub(super) fn extension(&mut self, b: &mut &[u8]) -> Option<()> {
        let kind = take(b, 1)?[0];
        let ext = blocks(b)?;
        if kind == 0xf9 {
            let flags = *ext.first()?;
            self.control = Control {
                disposal: (flags >> 2) & 7,
                transparent: if flags & 1 != 0 {
                    Some(*ext.get(3)?)
                } else {
                    None
                },
                delay: word(&ext, 1)?,
            };
        }
        Some(())
    }

    pub fn frame(&mut self, m: &mut Media, b: &mut &'a [u8]) -> Option<f64> {
        let count = m.frames.len() + 1;
        if count * m.w * m.h * 4 > LIMIT || count > 100_000 {
            return None;
        }
        let tile = Tile::read(b, m, self.global)?;
        let control = std::mem::take(&mut self.control);
        let clear = control.transparent.is_some();
        if count == 1 && clear {
            self.alpha.fill(0);
            self.rgb.fill(0);
        }
        let restore = control.disposal == 3;
        let saved = restore.then(|| (self.rgb.clone(), self.alpha.clone()));
        self.paint(m.w, &tile, control.transparent)?;
        self.capture(m);
        if let Some(old) = saved {
            (self.rgb, self.alpha) = old;
        } else if control.disposal == 2 {
            self.clear(m.w, &tile, clear);
        }
        Some(if control.delay == 0 {
            0.1
        } else {
            control.delay as f64 / 100.
        })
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
            self.background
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

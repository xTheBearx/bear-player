//! Planar storage, colour metadata and conversion for decoded pictures.

pub(crate) mod parallel;
mod rows;
mod scaled;
pub fn rgb420(data: &[u8], w: usize, h: usize) -> Vec<u8> {
    parallel::rgb(data, w, h, parallel::workers(w * h))
}

// Colour description indices use H.273. Unspecified streams keep the
// historical limited-range BT.601 path, including SIMD rounding.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Signal {
    pub full: bool,
    pub primaries: usize,
    pub transfer: usize,
    pub matrix: usize,
}
/// Sample layout of a decoded picture. Planes are stored one after another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Chroma {
    Mono,
    #[default]
    C420,
    C422,
    C440,
    C411,
    C410,
    C444,
    /// Green, blue and red planes at full resolution.
    Rgb,
}
impl Chroma {
    /// Horizontal and vertical chroma divisors, or None without chroma.
    pub(crate) fn factors(self) -> Option<(usize, usize)> {
        match self {
            Self::Mono => None,
            Self::C420 => Some((2, 2)),
            Self::C422 => Some((2, 1)),
            Self::C440 => Some((1, 2)),
            Self::C411 => Some((4, 1)),
            Self::C410 => Some((4, 4)),
            Self::C444 | Self::Rgb => Some((1, 1)),
        }
    }
    pub(crate) fn samples(self, w: usize, h: usize) -> usize {
        w * h
            + self
                .factors()
                .map_or(0, |(x, y)| 2 * w.div_ceil(x) * h.div_ceil(y))
    }
}
/// What a graphics card can do with colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Card {
    /// Convert pictures in software without graphics card assistance.
    #[default]
    Nothing,
    /// Ordinary video, see `Basic`.
    Fixed,
    /// Everything, with a program.
    Any,
}
/// Colours of 4:2:0 pictures with 8 bits that every card can convert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basic {
    /// BT.601 with limited range.
    Standard,
    /// BT.709 with limited range.
    High,
    /// BT.601 with full range.
    Full,
}
/// How a picture is stored that is not converted to RGB. A tag behind the
/// samples tells it apart from RGB and keeps this together with the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Planes {
    depth: usize,
    chroma: Chroma,
    signal: Signal,
    /// Width and height are even.
    even: bool,
}
/// Length of the tag.
pub(crate) const TAG: usize = 8;
/// What a program needs to know to show planes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recipe {
    /// Red, green and blue, each as weights of the three planes and a
    /// constant. Samples and colours reach from 0 to 1.
    pub rows: [[f32; 4]; 3],
    /// 0 for standard range, 1 for PQ and 2 for HLG.
    pub transfer: f32,
    /// Primaries of BT.2020 become those of BT.709.
    pub wide: bool,
    /// Weights of the colours in the luma.
    pub luma: [f32; 3],
}
impl Planes {
    pub(crate) fn new(
        depth: usize,
        chroma: Chroma,
        signal: Signal,
        (w, h): (usize, usize),
    ) -> Self {
        Self {
            depth,
            chroma,
            signal,
            even: w % 2 == 0 && h % 2 == 0,
        }
    }
    /// Whether a card of this kind can show it.
    pub fn fits(self, card: Card) -> bool {
        match card {
            Card::Nothing => false,
            Card::Fixed => self.basic().is_some(),
            Card::Any => (8..=16).contains(&self.depth),
        }
    }
    /// What belongs behind a picture of this length, unless that could be
    /// taken for RGB.
    pub(crate) fn tag(self, length: usize, w: usize, h: usize) -> Option<[u8; TAG]> {
        let s = self.signal;
        let tag = [
            self.depth,
            self.chroma as usize,
            s.full as usize,
            s.primaries,
            s.transfer,
            s.matrix,
            0,
            0,
        ];
        let small = tag.iter().all(|&v| v < 256);
        let fine = length == self.bytes(w, h) && length + TAG != w * h * 3 && small;
        fine.then(|| tag.map(|v| v as u8))
    }
    /// How a picture is stored, or None for RGB.
    pub fn read(picture: &[u8], w: usize, h: usize) -> Option<Self> {
        if picture.len() == w * h * 3 {
            return None;
        }
        let tag = picture.last_chunk::<TAG>()?.map(usize::from);
        use Chroma::*;
        let list = [Mono, C420, C422, C440, C411, C410, C444, Rgb];
        let own = Self {
            depth: tag[0],
            chroma: *list.get(tag[1])?,
            signal: Signal {
                full: tag[2] == 1,
                primaries: tag[3],
                transfer: tag[4],
                matrix: tag[5],
            },
            even: w % 2 == 0 && h % 2 == 0,
        };
        (picture.len() == own.bytes(w, h) + TAG).then_some(own)
    }
    fn bytes(self, w: usize, h: usize) -> usize {
        self.chroma.samples(w, h) * self.sample()
    }
    /// Bytes of a sample. Two are in little-endian order.
    pub fn sample(self) -> usize {
        if self.depth == 8 { 1 } else { 2 }
    }
    /// Place, width and height of each plane. There is only one without
    /// colours.
    pub fn list(self, w: usize, h: usize) -> Vec<(usize, usize, usize)> {
        let mut out = vec![(0, w, h)];
        if let Some((x, y)) = self.chroma.factors() {
            let (cw, ch) = (w.div_ceil(x), h.div_ceil(y));
            let n = self.sample();
            out.extend([w * h, w * h + cw * ch].map(|at| (at * n, cw, ch)))
        }
        out
    }
    /// Pixels a sample of the colours covers, across and down.
    pub fn factors(self) -> (usize, usize) {
        self.chroma.factors().unwrap_or((1, 1))
    }
    /// Convert a picture as if it had been decoded to RGB.
    pub fn rgb(self, picture: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
        let data = picture.get(..self.bytes(w, h))?;
        self.signal.convert(data, (w, h), self.depth, self.chroma)
    }
    /// The colours, if every card can convert them. SDL has no odd sizes.
    pub fn basic(self) -> Option<Basic> {
        let s = self.signal;
        let plain = self.depth == 8 && self.chroma == Chroma::C420 && self.even;
        if !plain || matches!(s.transfer, 16 | 18) {
            return None;
        }
        match (s.matrix, s.full) {
            (4 | 7..=10, _) | (1, true) => None,
            (1, false) => Some(Basic::High),
            (_, false) => Some(Basic::Standard),
            (_, true) => Some(Basic::Full),
        }
    }

    fn recipe_rows(self, m: &Mixing) -> [[f32; 4]; 3] {
        // Samples as the card sees them, and colours up to 1 in place of 255.
        let unit = if self.depth == 8 { 255. } else { 65535. } / 255.;
        let gain = m.gain * unit;
        if self.chroma == Chroma::Rgb {
            // The planes are green, blue and red.
            let low = -m.black * m.gain / 255.;
            [
                [0., 0., gain, low],
                [gain, 0., 0., low],
                [0., gain, 0., low],
            ]
        } else {
            let colours = self.chroma != Chroma::Mono;
            m.weights.map(|[u, v]| {
                let [u, v] = if colours { [u, v] } else { [0.; 2] };
                let low = -(m.black * m.gain + m.half * (u + v)) / 255.;
                [gain, u * unit, v * unit, low]
            })
        }
    }
    /// Build colour conversion parameters for a shader reading the stored
    /// planes as normalised samples.
    pub fn recipe(self) -> Recipe {
        let s = self.signal;
        let m = s.mixing(self.depth);
        let rows = self.recipe_rows(&m);
        Recipe {
            rows,
            transfer: match s.transfer {
                16 => 1.,
                18 => 2.,
                _ => 0.,
            },
            wide: s.wide(),
            luma: m.luma,
        }
    }
}
/// Numbers for the conversion of samples to colours up to 255.
struct Mixing {
    black: f32,
    half: f32,
    gain: f32,
    /// Weights of Cb and Cr in each output channel.
    weights: [[f32; 2]; 3],
    /// Shares of the colours in the luma.
    luma: [f32; 3],
}
mod conversion;
/// Bilinear scaling of interleaved RGB, for streams that change their size.
pub(crate) fn resize(rgb: &[u8], (w, h): (usize, usize), (tw, th): (usize, usize)) -> Vec<u8> {
    let place = |i: usize, from: usize, to: usize| {
        let at = ((2 * i + 1) * from * 128 / to).saturating_sub(128);
        let a = (at >> 8).min(from - 1);
        (a, (a + 1).min(from - 1), at & 255)
    };
    let columns: Vec<_> = (0..tw).map(|x| place(x, w, tw)).collect();
    let mut out = Vec::with_capacity(tw * th * 3);
    for y in 0..th {
        let (a, b, v) = place(y, h, th);
        let (a, b) = (&rgb[a * w * 3..][..w * 3], &rgb[b * w * 3..][..w * 3]);
        for &(l, r, u) in &columns {
            for c in 0..3 {
                let mix =
                    |row: &[u8]| row[3 * l + c] as usize * (256 - u) + row[3 * r + c] as usize * u;
                out.push(((mix(a) * (256 - v) + mix(b) * v + (1 << 15)) >> 16) as u8)
            }
        }
    }
    out
}
#[test]
fn resizing_keeps_flat_areas_and_edges() {
    let rgb: Vec<u8> = (0..4 * 2)
        .flat_map(|i| [i as u8 % 4 * 80, 7, 255])
        .collect();
    assert_eq!(resize(&rgb, (4, 2), (4, 2)), rgb);
    let big = resize(&rgb, (4, 2), (9, 5));
    assert!(big.chunks(3).all(|p| p[1] == 7 && p[2] == 255));
    assert_eq!((big[0], big[8 * 3]), (0, 240));
}

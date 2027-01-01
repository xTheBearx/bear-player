//! Headers of MPEG-4 Part 2 streams, and what they tell about the encoder.
use super::{Kind, motion::Warp, tables::*, value};
use crate::bits::Bits;
mod layer;
mod picture;
mod trajectory;

/// Peculiarities of old encoders, which a decoder has to share.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Bugs {
    /// Predicted DC values do not stop at the maximum.
    pub wide_dc: bool,
    /// The picture repeats beyond its true size instead of whole macroblocks.
    pub edge: bool,
    pub edge_overlap: bool,
    pub quarter_chroma: bool,
    pub quarter_chroma_2: bool,
    pub half_chroma: bool,
    pub old_quarter: bool,
    /// Direct mode has one vector for each block even when all are alike.
    pub direct_blocks: bool,
    /// The mean of global motion has a limit in half samples.
    pub mean: bool,
    /// Interlaced macroblocks without coefficients tell their transform.
    pub field_always: bool,
    /// Pictures do not end with stuffing.
    pub padding: bool,
    /// The time base sometimes lags behind.
    pub clock: bool,
}

/// Versions found in user data.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Encoder {
    pub divx: Option<(u32, u32)>,
    pub xvid: Option<u32>,
    pub lavc: Option<u32>,
    /// B pictures may share packets with the pictures before them.
    pub packed: bool,
}

impl Encoder {
    /// For display, without the one that signs with its full name.
    pub fn name(&self) -> String {
        match (self.xvid, self.divx) {
            (Some(n), _) if n > 0 => format!("Xvid build {n}"),
            (_, Some((v, n))) if n < u32::MAX => {
                let part = |by: u32| v / by % 10;
                format!("DivX {}.{}.{} build {n}", v / 100, part(10), part(1))
            }
            _ => String::new(),
        }
    }
}

mod encoder;
/// Coding tools signalled by the video object layer.
#[derive(Clone, Default)]
pub(super) struct Tools {
    control: bool,
    pub shape: usize,
    /// One for static sprites and two for global motion.
    pub sprite: usize,
    points: usize,
    accuracy: u32,
    /// Quantisation with matrices for intra and other blocks.
    pub matrices: Option<Box<[[i32; 64]; 2]>>,
    // Bits of estimates to skip for all, P and B pictures.
    estimates: [usize; 3],
    pub resync: bool,
    pub partitioned: bool,
    pub reversible: bool,
    pub prediction: bool,
    pub scalable: bool,
    enhancement: bool,
    pub studio: bool,
}
/// What a stream says about all its pictures.
#[derive(Clone)]
pub struct Stream {
    pub tag: [u8; 4],
    /// Whether the size has been told yet.
    pub ready: bool,
    pub size: [usize; 2],
    pub aspect: (usize, usize),
    /// Colour description: primaries, transfer and matrix.
    pub colour: Option<[usize; 3]>,
    pub full: bool,
    /// Profile and level.
    pub profile: usize,
    pub kind: usize,
    pub(super) tools: Tools,
    pub low_delay: bool,
    /// Ticks per second and per picture.
    pub rate: [i64; 2],
    clock_bits: usize,
    pub interlaced: bool,
    quant_bits: usize,
    pub quarter: bool,
    pub encoder: Encoder,
    /// Text of user data.
    pub text: String,
    pub bugs: Bugs,
    pub padding_score: i64,
    // Seconds before this and the last picture other than B.
    base: [i64; 2],
    time: i64,
    distance: i64,
    /// Between the last two references of H.263.
    pub gap: i64,
    field_time: i64,
    pub pictures: usize,
    /// Slices of Windows Media Video 8.
    pub slices: usize,
}
impl Default for Stream {
    fn default() -> Self {
        Self {
            tag: [0; 4],
            ready: false,
            size: [0; 2],
            aspect: (1, 1),
            colour: None,
            full: false,
            profile: 0,
            kind: 0,
            tools: Tools::default(),
            low_delay: false,
            rate: [0, 1],
            clock_bits: 0,
            interlaced: false,
            quant_bits: 5,
            quarter: false,
            encoder: Encoder::default(),
            text: String::new(),
            bugs: Bugs::default(),
            padding_score: 0,
            base: [0; 2],
            time: 0,
            distance: 0,
            gap: 0,
            field_time: 0,
            pictures: 0,
            slices: 1,
        }
    }
}

/// The header of one picture.
#[derive(Clone, Debug)]
pub struct Vop {
    pub kind: Kind,
    pub low: bool,
    /// Quantisers from which on intra DC values are coded like others.
    pub dc_limit: i32,
    pub top_first: bool,
    pub alternate: bool,
    pub quant: i32,
    /// Ranges of forward and backward vectors.
    pub codes: [usize; 2],
    pub warp: Warp,
    /// Distances from the last picture to the next one and to this one.
    pub times: [i64; 2],
    pub field_times: [i64; 2],
    /// Presentation time in ticks.
    pub time: i64,
}
impl Default for Vop {
    fn default() -> Self {
        Self {
            kind: Kind::I,
            low: false,
            dc_limit: 0,
            top_first: false,
            alternate: false,
            quant: 1,
            codes: [1; 2],
            warp: Warp::default(),
            times: [0; 2],
            field_times: [0; 2],
            time: 0,
        }
    }
}
pub enum Header {
    Picture(Box<Vop>),
    /// A picture without content, which repeats another one.
    Empty,
    /// There are only headers.
    None,
}

/// Pixel aspects that have a number.
pub const ASPECTS: [(usize, usize); 6] = [(1, 1), (1, 1), (12, 11), (10, 11), (16, 11), (40, 33)];

impl Stream {
    /// Read headers up to a picture.
    pub fn read(&mut self, b: &mut Bits) -> Option<Header> {
        let mut seen = false;
        loop {
            b.pos = b.pos.next_multiple_of(8);
            let rest = &b.data[(b.pos / 8).min(b.data.len())..];
            let Some(at) = rest.windows(3).position(|w| w == [0, 0, 1]) else {
                return Some(self.trailing_header(rest.len()));
            };
            let code = *rest.get(at + 3)?;
            b.pos += (at + 4) * 8;
            match code {
                // Only the first of several descriptions counts.
                0x20..=0x2f if !seen => {
                    seen = true;
                    let mut new = self.clone();
                    new.layer(b)?;
                    *self = new;
                }

                0xb6 => {
                    self.find_bugs();
                    return self.picture(b);
                }
                _ => self.read_metadata(code, b)?,
            }
        }
    }

    fn trailing_header(&self, remaining: usize) -> Header {
        // One byte stands for a picture that repeats the last one.
        if remaining == 1 && (self.encoder.divx.is_some() || self.encoder.xvid.is_some()) {
            Header::Empty
        } else {
            Header::None
        }
    }
    fn read_metadata(&mut self, code: u8, b: &mut Bits) -> Option<()> {
        match code {
            0xb0 => {
                self.profile = b.get(8)?;
                if self.profile >> 4 == 14 && (1..9).contains(&(self.profile & 15)) {
                    self.tools.studio = true
                }
            }
            0xb2 => self.user(b),
            0xb3 => {
                let [h, m] = [b.get(5)?, b.get(6)?];
                b.skip(1);
                let s = b.get(6)?;
                self.base[0] = (h * 3600 + m * 60 + s) as i64;
            }
            0xb5 => self.object(b)?,

            _ => (),
        }
        Some(())
    }
    // The visual object may describe colours.
    fn object(&mut self, b: &mut Bits) -> Option<()> {
        if self.tools.studio {
            return Some(());
        }
        if b.flag()? {
            b.skip(7)?
        }
        if b.get(4)? == 1 && b.flag()? {
            b.skip(3)?;
            self.full = b.flag()?;
            if b.flag()? {
                self.colour = Some([b.get(8)?, b.get(8)?, b.get(8)?])
            }
        }
        Some(())
    }
    /// Profile and level for display.
    pub fn profile_name(&self) -> String {
        let level = self.profile & 15;
        let (name, level) = match self.profile {
            8 => ("Simple", "0".into()),
            4 => ("Simple", "4a".into()),
            0xf7 => ("Advanced Simple", "3b".into()),
            0 => {
                let name = match self.kind {
                    1 => "Simple",
                    4 => "Main",
                    17 => "Advanced Simple",
                    _ => "",
                };
                return name.into();
            }

            v => {
                let Some(name) = Self::profile_family(v >> 4) else {
                    return String::new();
                };
                (name, level.to_string())
            }
        };
        format!("{name}, level {level}")
    }

    fn profile_family(family: usize) -> Option<&'static str> {
        Some(match family {
            0 => "Simple",
            1 => "Simple Scalable",
            2 => "Core",
            3 => "Main",
            4 => "N-Bit",
            9 => "Advanced Real Time Simple",
            11 => "Advanced Coding Efficiency",
            14 => "Studio",
            15 => "Advanced Simple",
            _ => return None,
        })
    }
    /// Bits of the time of a picture with a marker on each side.
    pub fn clock(&self) -> usize {
        self.clock_bits + 2
    }
    /// Whether DivX 5.0.0 build 413 wrote this, which had its own rules.
    pub fn early_divx(&self) -> bool {
        self.encoder.divx == Some((500, 413))
    }
    /// Forget the times of earlier pictures.
    pub fn reset(&mut self) {
        self.distance = 0
    }
}
/// How many bits number so many macroblocks.
pub fn bits_for(blocks: usize) -> usize {
    (blocks.max(2) - 1).ilog2() as usize + 1
}
impl Vop {
    /// Zero bits in front of a resynchronisation marker.
    pub fn prefix(&self) -> usize {
        match self.kind {
            Kind::I => 16,
            Kind::P | Kind::S => self.codes[0] + 15,
            Kind::B => self.codes[0].max(self.codes[1]).max(2) + 15,
        }
    }
}

#[cfg(test)]
mod tests;

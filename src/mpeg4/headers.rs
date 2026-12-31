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
    control: bool,
    pub low_delay: bool,
    pub shape: usize,
    /// Ticks per second and per picture.
    pub rate: [i64; 2],
    clock_bits: usize,
    pub interlaced: bool,
    /// One for static sprites and two for global motion.
    pub sprite: usize,
    points: usize,
    accuracy: u32,
    quant_bits: usize,
    /// Quantisation with matrices for intra and other blocks.
    pub matrices: Option<Box<[[i32; 64]; 2]>>,
    pub quarter: bool,
    // Bits of estimates to skip for all, P and B pictures.
    estimates: [usize; 3],
    pub resync: bool,
    pub partitioned: bool,
    pub reversible: bool,
    pub prediction: bool,
    pub scalable: bool,
    enhancement: bool,
    pub studio: bool,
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
            control: false,
            low_delay: false,
            shape: 0,
            rate: [0, 1],
            clock_bits: 0,
            interlaced: false,
            sprite: 0,
            points: 0,
            accuracy: 0,
            quant_bits: 5,
            matrices: None,
            quarter: false,
            estimates: [0; 3],
            resync: false,
            partitioned: false,
            reversible: false,
            prediction: false,
            scalable: false,
            enhancement: false,
            studio: false,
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
                // One byte stands for a picture that repeats the last one.
                return Some(match rest.len() {
                    1 if self
                        .encoder
                        .divx
                        .or(self.encoder.xvid.map(|x| (x, 0)))
                        .is_some() =>
                    {
                        Header::Empty
                    }
                    _ => Header::None,
                });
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
                0xb0 => {
                    self.profile = b.get(8)?;
                    if self.profile >> 4 == 14 && (1..9).contains(&(self.profile & 15)) {
                        self.studio = true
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
                0xb6 => {
                    self.find_bugs();
                    return self.picture(b);
                }
                _ => (),
            }
        }
    }
    // The visual object may describe colours.
    fn object(&mut self, b: &mut Bits) -> Option<()> {
        if self.studio {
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
            v => (
                match v >> 4 {
                    0 => "Simple",
                    1 => "Simple Scalable",
                    2 => "Core",
                    3 => "Main",
                    4 => "N-Bit",
                    9 => "Advanced Real Time Simple",
                    11 => "Advanced Coding Efficiency",
                    14 => "Studio",
                    15 => "Advanced Simple",
                    _ => return String::new(),
                },
                level.to_string(),
            ),
        };
        format!("{name}, level {level}")
    }
    /// Encoders sign their streams.
    fn user(&mut self, b: &mut Bits) {
        let rest = &b.data[(b.pos / 8).min(b.data.len())..];
        let end = rest.windows(3).position(|w| w[..2] == [0, 0] && w[2] < 2);
        let text = &rest[..end.unwrap_or(rest.len()).min(255)];
        b.pos += text.len() * 8;
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        let text = String::from_utf8_lossy(&text[..end]).into_owned();
        fn number(s: &mut &str) -> Option<u32> {
            let n = s.bytes().take_while(u8::is_ascii_digit).count();
            let (a, b) = s.split_at(n);
            *s = b;
            a.parse().ok()
        }
        fn list<const N: usize>(mut s: &str, between: [&str; N]) -> Option<[u32; N]> {
            let mut out = [0; N];
            for (o, t) in out.iter_mut().zip(between) {
                s = s.trim_start().strip_prefix(t)?.trim_start();
                *o = number(&mut s)?
            }
            Some(out)
        }
        let e = &mut self.encoder;
        if let Some(mut s) = text.strip_prefix("DivX")
            && let Some(version) = number(&mut s)
            && let Some(mut s) = s.strip_prefix("Build").or(s.strip_prefix("b"))
            && let Some(build) = number(&mut s)
        {
            e.divx = Some((version, build));
            e.packed = s.starts_with('p');
        }
        let versions = |[a, b, c]: [u32; 3]| (a & 255) << 16 | (b & 255) << 8 | c & 255;
        if let Some((_, s)) = text.strip_prefix("FFmpe").and_then(|s| s.split_once('b'))
            && let Some([n]) = list(s, [""])
        {
            e.lavc = Some(n)
        } else if let Some(v) = text.strip_prefix("FFmpeg v")
            && let Some((_, s)) = v.split_once("build:")
            && let Some([n]) = list(s, [""])
        {
            e.lavc = Some(n)
        } else if let Some(v) = text
            .strip_prefix("Lavc")
            .and_then(|s| list(s, ["", ".", "."]))
        {
            e.lavc = Some(versions(v))
        } else if text == "ffmpeg" {
            e.lavc = Some(4600)
        }
        if let Some([n]) = text.strip_prefix("XviD").and_then(|s| list(s, [""])) {
            e.xvid = Some(n)
        }
        if !text.is_empty() {
            self.text = text
        }
    }
    /// Which peculiarities follow from the versions.
    fn find_bugs(&mut self) {
        let e = &mut self.encoder;
        let tag = &self.tag;
        if e.xvid.is_none() && e.divx.is_none() && e.lavc.is_none() {
            if [b"XVID", b"XVIX", b"RMP4", b"ZMP4", b"SIPP"].contains(&tag) {
                e.xvid = Some(0)
            } else if tag == b"DIVX" && self.kind == 0 && !self.control {
                e.divx = Some((400, u32::MAX))
            }
        }
        if e.xvid.is_some() {
            e.divx = None
        }
        let padding = self.bugs.padding;
        let mut n = Bugs {
            padding,
            field_always: tag == b"XVIX",
            clock: tag == b"UMP4",
            ..Bugs::default()
        };
        if let Some((version, build)) = e.divx {
            let early = build < 1814 || build == u32::MAX;
            n.quarter_chroma |= version >= 500 && early;
            n.quarter_chroma_2 |= version > 502 && early;
            n.direct_blocks = true;
            n.edge |= version < 500;
            n.half_chroma = true;
            if (version, build) == (501, 20020416) {
                self.padding_score = 1 << 30
            }
        }
        if let Some(build) = e.xvid {
            if build <= 3 {
                self.padding_score = 1 << 30
            }
            n.quarter_chroma |= build <= 1;
            n.edge |= build <= 12;
            n.wide_dc |= build <= 32;
        }
        if let Some(build) = e.lavc {
            n.old_quarter |= build < 4653;
            n.direct_blocks |= build < 4655;
            n.edge |= build < 4670;
            n.wide_dc |= build <= 4712;
            n.edge_overlap |= build & 255 >= 100
                && (3621477..3752552).contains(&build)
                && !(3752037..=3752191).contains(&build);
        }
        self.bugs = n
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

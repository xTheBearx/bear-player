//! Headers of MPEG-4 Part 2 streams, and what they tell about the encoder.
use super::{Kind, motion::Warp, tables::*, value};
use crate::bits::Bits;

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
    /// The description of a video object layer.
    fn layer(&mut self, b: &mut Bits) -> Option<()> {
        b.skip(1)?;
        self.kind = b.get(8)?;
        if self.studio || matches!(self.kind, 14 | 15) {
            self.studio = true;
            return Some(());
        }
        let version = if b.flag()? {
            let v = b.get(4)?;
            b.skip(3)?;
            v
        } else {
            1
        };
        self.aspect = match b.get(4)? {
            15 => (b.get(8)?, b.get(8)?),
            i => ASPECTS.get(i).copied().unwrap_or((1, 1)),
        };
        self.control = b.flag()?;
        if self.control {
            b.skip(2)?;
            self.low_delay = b.flag()?;
            if b.flag()? {
                b.skip(79)?
            }
        } else if self.pictures == 0 {
            self.low_delay = matches!(self.kind, 1 | 17)
        }
        self.shape = b.get(2)?;
        if self.shape == 3 && version != 1 {
            b.skip(4)?
        }
        b.skip(1)?;
        self.rate[0] = b.get(16)? as i64;
        if self.rate[0] == 0 {
            return None;
        }
        self.clock_bits = (self.rate[0] as u32 - 1).checked_ilog2().unwrap_or(0) as usize + 1;
        b.skip(1)?;
        self.rate[1] = if b.flag()? {
            b.get(self.clock_bits)? as i64
        } else {
            1
        };
        self.field_time = 0;
        if self.shape == 2 {
            return Some(());
        }
        if self.shape == 0 {
            b.skip(1)?;
            let w = b.get(13)?;
            b.skip(1)?;
            let h = b.get(13)?;
            b.skip(1)?;
            if w > 0 && h > 0 && !(self.ready && &self.tag == b"MP4S") {
                self.size = [w, h];
                self.ready = true
            }
        }
        self.interlaced = b.flag()?;
        b.skip(1)?;
        self.sprite = b.get(if version == 1 { 1 } else { 2 })?;
        if matches!(self.sprite, 1 | 2) {
            if self.sprite == 1 {
                b.skip(56)?
            }
            self.points = b.get(6)?;
            if self.points > 3 {
                self.points = 0;
                return None;
            }
            self.accuracy = b.get(2)? as u32;
            b.skip(if self.sprite == 1 { 2 } else { 1 })?;
        }
        self.quant_bits = 5;
        if b.flag()? {
            let n = b.get(4)?;
            b.skip(4)?;
            if (3..=9).contains(&n) {
                self.quant_bits = n
            }
        }
        self.matrices = None;
        if b.flag()? {
            let mut m = Box::new([INTRA_MATRIX, INTER_MATRIX]);
            for m in &mut *m {
                if b.flag()? {
                    let mut last = 0;
                    let mut end = false;
                    for i in ZIGZAG {
                        if !end {
                            let v = b.get(8)? as i32;
                            end = v == 0;
                            if !end {
                                last = v
                            }
                        }
                        m[i as usize] = last
                    }
                }
            }
            self.matrices = Some(m)
        }
        self.quarter = version != 1 && b.flag()?;
        self.estimates = [0; 3];
        if !b.flag()? {
            let start = b.clone();
            if self.complexity(b).is_none() {
                self.estimates = [0; 3];
                *b = start
            }
        }
        self.resync = !b.flag()?;
        self.partitioned = b.flag()?;
        self.reversible = self.partitioned && b.flag()?;
        self.prediction = false;
        if version != 1 {
            self.prediction = b.flag()?;
            if self.prediction {
                b.skip(3)?
            }
            b.skip(1)?
        }
        self.scalable = b.flag()?;
        if self.scalable {
            let start = b.clone();
            b.skip(6)?;
            let factors = [b.get(5)?, b.get(5)?, b.get(5)?, b.get(5)?];
            self.enhancement = b.flag()?;
            // Some encoders leave garbage here.
            if factors.contains(&0) {
                self.scalable = false;
                *b = start
            }
        }
        Some(())
    }
    // How many bits of estimates each picture has.
    fn complexity(&mut self, b: &mut Bits) -> Option<()> {
        let method = b.get(2)?;
        if method >= 2 {
            return Some(());
        }
        let mut part = |b: &mut Bits, list: &[(usize, usize)]| {
            for &(kind, bits) in list {
                self.estimates[kind] += bits * b.get(1)?
            }
            Some(())
        };
        if !b.flag()? {
            part(b, &[(0, 8); 6])?
        }
        if !b.flag()? {
            part(b, &[(0, 8), (1, 8), (1, 8), (0, 8)])?
        }
        b.flag()?.then_some(())?;
        if !b.flag()? {
            part(b, &[(0, 8), (0, 8), (0, 8), (0, 4)])?
        }
        if !b.flag()? {
            part(b, &[(1, 8), (1, 8), (2, 8), (1, 8), (1, 8), (1, 8)])?
        }
        b.flag()?.then_some(())?;
        if method == 1 {
            part(b, &[(0, 8), (1, 8)])?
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
    fn picture(&mut self, b: &mut Bits) -> Option<Header> {
        if self.studio || !self.ready {
            return None;
        }
        let end = b.data.len() * 8;
        let kind = [Kind::I, Kind::P, Kind::B, Kind::S][b.get(2)?];
        if kind == Kind::B && !self.control {
            self.low_delay = false
        }
        let mut seconds = 0;
        while b.flag()? {
            seconds += 1
        }
        b.skip(1)?;
        let moving = kind == Kind::P || kind == Kind::S && self.sprite == 2;
        if b.peek(self.clock_bits + 1) & 1 == 0 {
            // The description of the layer is not for this stream.
            self.clock_bits = (1..16)
                .find(|n| {
                    if moving {
                        b.peek(n + 6) & 0x37 == 0x30
                    } else {
                        b.peek(n + 5) & 0x1f == 0x18
                    }
                })
                .unwrap_or(16)
        }
        let ticks = b.get(self.clock_bits)? as i64;
        let mut times = [0; 2];
        let mut field_times = [0; 2];
        let time;
        if kind != Kind::B {
            self.base = [self.base[0] + seconds, self.base[0]];
            let mut now = self.base[0] * self.rate[0] + ticks;
            if self.bugs.clock && now < self.time {
                self.base[0] += 1;
                now += self.rate[0]
            }
            // Distances have sixteen bits.
            self.distance = (now - self.time) & 0xffff;
            self.time = now;
            time = now
        } else {
            let distance = self.distance;
            time = (self.base[1] + seconds) * self.rate[0] + ticks;
            let own = (distance - (self.time - time)) & 0xffff;
            if own >= distance || own == 0 {
                return Some(Header::Empty);
            }
            times = [distance, own];
            if self.field_time == 0 {
                self.field_time = own
            }
            let round = |v: i64| (v + v.signum() * (self.field_time / 2)) / self.field_time;
            let start = round(self.time - distance);
            field_times = [round(self.time), round(time)].map(|t| ((t - start) * 2) & 0xffff);
            if field_times[0] <= field_times[1] || field_times[1] <= 1 {
                field_times = [4, 2];
                if self.interlaced {
                    return Some(Header::Empty);
                }
            }
        }
        b.skip(1)?;
        if !b.flag()? {
            return Some(Header::Empty);
        }
        if self.prediction {
            let n = (self.clock_bits + 3).min(15);
            b.skip(n)?;
            if b.flag()? {
                b.skip(n)?
            }
            b.skip(1)?
        }
        let low = moving && b.flag()?;
        if self.shape != 0 || self.scalable || self.sprite == 1 {
            return None;
        }
        b.skip(self.estimates[0])?;
        if kind != Kind::I {
            b.skip(self.estimates[1])?
        }
        if kind == Kind::B {
            b.skip(self.estimates[2])?
        }
        if b.pos + 3 > end {
            return None;
        }
        let dc_limit = [99, 13, 15, 17, 19, 21, 23, 0][b.get(3)?];
        let mut top_first = false;
        let mut alternate = false;
        if self.interlaced {
            top_first = b.flag()?;
            alternate = b.flag()?
        }
        let warp = if kind == Kind::S && self.sprite == 2 {
            self.trajectory(b)?
        } else {
            Warp {
                points: 1,
                ..Warp::default()
            }
        };
        let quant = b.get(self.quant_bits)? as i32;
        let mut codes = [1; 2];
        if kind != Kind::I {
            codes[0] = b.get(3)?
        }
        if kind == Kind::B {
            codes[1] = b.get(3)?
        }
        if quant == 0 || codes.contains(&0) {
            return None;
        }
        self.pictures += 1;
        Some(Header::Picture(Box::new(Vop {
            kind,
            low,
            dc_limit,
            top_first,
            alternate,
            quant,
            codes,
            warp,
            times,
            field_times,
            time,
        })))
    }
    /// Bits of the time of a picture with a marker on each side.
    pub fn clock(&self) -> usize {
        self.clock_bits + 2
    }
    /// Whether DivX 5.0.0 build 413 wrote this, which had its own rules.
    pub fn early_divx(&self) -> bool {
        self.encoder.divx == Some((500, 413))
    }
    /// The motion of the corners of the picture becomes steps per sample.
    fn trajectory(&self, b: &mut Bits) -> Option<Warp> {
        let mut d = [[0i64; 2]; 4];
        for d in &mut d[..self.points] {
            for (k, v) in d.iter_mut().enumerate() {
                let n = LENGTH.read(b)?;
                if n > 0 {
                    *v = value(b, n)? as i64
                }
                if k == 1 || !self.early_divx() {
                    b.skip(1)?
                }
            }
        }
        let [w, h] = self.size.map(|v| v as i64);
        let s = 2i64 << self.accuracy;
        let rho = 3 - self.accuracy;
        let r = 16 / s;
        let alpha = (w as u64).next_power_of_two().ilog2().max(1);
        let beta = (h as u64).next_power_of_two().ilog2();
        let (w2, h2) = (1i64 << alpha, 1i64 << beta);
        // Corners of the reference in units of the accuracy.
        let corner = |at: i64, d: i64| {
            if self.early_divx() {
                s * at + d
            } else {
                s / 2 * (2 * at + d)
            }
        };
        let o = [0, 1].map(|k| corner(0, d[0][k]));
        let right = [corner(w, d[0][0] + d[1][0]), corner(0, d[0][1] + d[1][1])];
        let below = [corner(0, d[0][0] + d[2][0]), corner(h, d[0][1] + d[2][1])];
        let round = |a: i64, b: i64| (a + a.signum() * (b >> 1)) / b;
        // Corners moved to where the distance is a power of two.
        let far = |side: i64, side2: i64, to: [i64; 2], axis: usize| {
            [0, 1].map(|k| {
                let place = if k == axis { side } else { 0 };
                let v = (side - side2) * (r * o[k]) + side2 * (r * to[k] - 16 * place);
                16 * if k == axis { side2 } else { 0 } + round(v, side)
            })
        };
        let v0 = far(w, w2, right, 0);
        let v1 = far(h, h2, below, 1);
        let half = |v: i64| v >> 1 | v & 1;
        let (mut offset, mut delta, shift);
        match self.points {
            0 => {
                offset = [[0; 2]; 2];
                delta = [[s, 0], [0, s]];
                shift = [0; 2]
            }
            1 => {
                offset = [o, o.map(half)];
                delta = [[s, 0], [0, s]];
                shift = [0; 2]
            }
            2 => {
                let n = alpha + rho;
                let (p, q) = (v0[0] - r * o[0], v0[1] - r * o[1]);
                delta = [[p, -q], [q, p]];
                let first = |v: i64| (v << n) + (1 << (n - 1));
                let chroma =
                    |v: i64, d: [i64; 2]| d[0] + d[1] + 2 * w2 * r * v - 16 * w2 + (1 << (n + 1));
                offset = [
                    o.map(first),
                    [chroma(o[0], delta[0]), chroma(o[1], delta[1])],
                ];
                shift = [n, n + 2]
            }
            _ => {
                let least = alpha.min(beta);
                let (w3, h3) = (w2 >> least, h2 >> least);
                let n = alpha + beta + rho - least;
                delta = [0, 1].map(|k| [(v0[k] - r * o[k]) * h3, (v1[k] - r * o[k]) * w3]);
                let first = |v: i64| (v << n) + (1 << (n - 1));
                let chroma = |v: i64, d: [i64; 2]| {
                    d[0] + d[1] + 2 * w2 * h3 * r * v - 16 * w2 * h3 + (1 << (n + 1))
                };
                offset = [
                    o.map(first),
                    [chroma(o[0], delta[0]), chroma(o[1], delta[1])],
                ];
                shift = [n, n + 2]
            }
        }
        let still = s << shift[0];
        let points = if delta == [[still, 0], [0, still]] {
            for (o, n) in offset.iter_mut().zip(shift) {
                *o = o.map(|v| v >> n)
            }
            delta = [[s, 0], [0, s]];
            1
        } else {
            if shift[1] > 16 {
                return None;
            }
            for (o, n) in offset.iter_mut().zip(shift) {
                *o = o.map(|v| v << (16 - n))
            }
            delta = delta.map(|d| d.map(|v| v << (16 - shift[0])));
            let large = |v: i64| v.abs() >= i32::MAX as i64;
            for k in 0..2 {
                let far = [w + 16, h + 16];
                let all = |d: [i64; 2]| {
                    let v = offset[0][k];
                    let [a, b] = [d[0] * far[0], d[1] * far[1]];
                    [v + a, v + b, v + a + b, d[0], d[1]].into_iter().any(large)
                };
                let own = delta[k].map(|v| v - (s << 16));
                let [a, b] = [delta[k][0] * far[0], delta[k][1] * far[1]];
                if large(offset[1][k]) || large(a) || large(b) || all(delta[k]) || all(own) {
                    return None;
                }
            }
            self.points
        };
        let small = |v: [[i64; 2]; 2]| v.map(|v| v.map(|v| v as i32));
        Some(Warp {
            points,
            accuracy: self.accuracy,
            offset: small(offset),
            delta: small(delta),
        })
    }
    /// Skip the header between two parts of a picture. Returns the first
    /// macroblock and the quantiser if it changes.
    pub fn part(&self, b: &mut Bits, v: &mut Vop, blocks: usize) -> Option<(usize, usize)> {
        let end = b.data.len() * 8;
        if b.pos + 20 > end {
            return None;
        }
        let mut n = 0;
        while !b.flag()? {
            n += 1
        }
        if n != v.prefix() {
            return None;
        }
        let at = b.get(bits_for(blocks))?;
        if at == 0 || at >= blocks {
            return None;
        }
        let quant = b.get(self.quant_bits)?;
        if b.flag()? {
            while b.flag()? {}
            b.skip(self.clock_bits + 7)?;
            if v.kind == Kind::S && self.sprite == 2 {
                v.warp = self.trajectory(b)?
            }
            b.skip(match v.kind {
                Kind::I => 0,
                Kind::B => 6,
                _ => 3,
            })?
        }
        if self.prediction {
            let n = (self.clock_bits + 3).min(15);
            b.skip(n)?;
            if b.flag()? {
                b.skip(n)?
            }
            b.skip(1)?
        }
        Some((at, quant))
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

// ETSI TS 102 366, sections 4-7. All allocation arithmetic uses the
// integer logarithmic domain. Tables 6.14-16 are indexed in bitstream order.
mod block;
mod hybrid;
mod spectral;
mod transient;
mod vectors;
use crate::{
    Media, aac,
    bits::Bits,
    mix,
    surround::{Mixed, Pcm},
};
use transient::Transient;
mod allocation;
struct Channel {
    hybrid: Option<Vec<[f64; 6]>>,
    lo: usize,
    end: usize,
    exp: [i32; 256],
    bap: [usize; 256],
    coeff: [f64; 256],
    gain: i32,
    fine: i32,
    delta: [i32; 50],
    dither: bool,
    short: bool,
}
impl Default for Channel {
    fn default() -> Self {
        Self {
            hybrid: None,
            lo: 0,
            end: 0,
            exp: [0; 256],
            bap: [0; 256],
            coeff: [0.; 256],
            gain: 0,
            fine: 0,
            delta: [0; 50],
            dither: false,
            short: false,
        }
    }
}
#[derive(Default)]
struct Allocation {
    slow: i32,
    fast: i32,
    sgain: i32,
    knee: i32,
    floor: i32,
    snr: i32,
    fleak: i32,
    sleak: i32,
    rate: usize,
}
#[derive(Default)]
struct Group {
    cache: [Vec<f64>; 3],
}
mod enhanced;
#[derive(Default)]
struct Enhanced {
    spectral: spectral::Extension,
    active: bool,
    stream_type: usize,
    block: usize,
    change: [bool; 6],
    coupled: [bool; 6],
    exponents: [[usize; 7]; 6],
    coordinates: [bool; 5],
    enhanced_coupling: bool,
    ecpl_joined: [bool; 22],
    leak: bool,
    short: bool,
    dither: bool,
    allocation: bool,
    gains: bool,
    delta: bool,
    skip: bool,
    snr: usize,
}
struct Frame {
    range: [f64; 2],
    weights: [mix::Gains; 6],
    seed: u32,
    e: Enhanced,
    ch: Vec<Channel>,
    a: Allocation,
    n: usize,
    mode: usize,
    lfe: bool,
    join: [bool; 5],
    phase: bool,
    bands: Vec<usize>,
    coords: [[f64; 22]; 5],
    remat: [bool; 4],
}
impl Frame {
    fn new(mode: usize, lfe: bool, rate: usize) -> Self {
        let n = [2, 1, 2, 3, 3, 4, 4, 5][mode];
        let mut ch: Vec<_> = (0..n + 2).map(|_| Channel::default()).collect();
        ch[n + 1].end = 7;
        Self {
            ch,
            n,
            mode,
            lfe,
            a: Allocation {
                rate,
                ..Default::default()
            },
            range: [1.; 2],
            weights: Default::default(),
            seed: 0x6d2b79f5,
            join: [false; 5],
            e: Default::default(),
            phase: false,
            bands: vec![],
            coords: [[0.; 22]; 5],
            remat: [false; 4],
        }
    }
}
mod coupling;
// ETSI TS 102 366 E.2.7. The latest signalled onset is sample 4092.
// Replay its signalling frame plus one block for transform overlap.
pub(super) fn preroll(unit: usize) -> usize {
    4096usize.div_ceil(unit) + 1
}

pub(super) struct Decoder {
    transients: [Transient; 5],
    extensions: Vec<Decoder>,
    suppress: u16,
    locations: u16,
    /// Sum of all downmix gains in this frame.
    level: [f32; 2],
    delay: [[f64; 256]; 6],
    window: Vec<f64>,
}
impl Default for Decoder {
    fn default() -> Self {
        Self {
            transients: Default::default(),
            extensions: vec![],
            suppress: 0,
            locations: 0,
            level: [0.; 2],
            delay: [[0.; 256]; 6],
            window: aac::window(256, true),
        }
    }
}
pub(super) fn dependent(data: &[u8]) -> bool {
    data.starts_with(&[11, 119])
        && data.len() >= 6
        && data[2] >> 6 == 1
        && (11..=16).contains(&(data[5] >> 3))
}
/// The same data with the higher byte of each word first. Samples for a
/// digital output have it second.
pub(super) fn ordered(data: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if data.starts_with(&[0x77, 0x0b]) {
        return data
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|w| [w[1], w[0]])
            .collect();
    }
    data.into()
}
pub(super) fn header(data: &[u8]) -> Option<(usize, usize)> {
    if dependent(data) || (data.get(5)? >> 3 > 10 && data[2] & 0x38 != 0) {
        return None;
    }
    component(data)
}
fn component(data: &[u8]) -> Option<(usize, usize)> {
    if !data.starts_with(&[11, 119]) {
        return None;
    }
    let id = *data.get(5)? >> 3;
    if (11..=16).contains(&id) {
        let size = 2 * ((u16::from_be_bytes([data[2], data[3]]) as usize & 2047) + 1);
        if size < 7 || data[2] >> 6 == 3 {
            return None;
        }
        let rate = *[48000, 44100, 32000].get((data[4] >> 6) as usize)?;
        return Some((rate, size));
    }
    if id > 10 {
        return None;
    }
    let code = data[4] as usize;
    let rate = *[48000, 44100, 32000].get(code >> 6)?;
    let kb = *[
        32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640,
    ]
    .get((code & 63) >> 1)?;
    Some((
        rate,
        2 * (kb * 96000 / rate + if rate == 44100 { code & 1 } else { 0 }),
    ))
}
// Group only immediately following extension frames. The same duration
// and sample rate apply to every substream of this presentation interval.
pub(super) fn extension_size(data: &[u8], id: usize, rate: usize, samples: usize) -> Option<usize> {
    if !dependent(data) || id >= 8 || ((data[2] >> 3) & 7) as usize != id {
        return None;
    }
    let (r, n) = component(data)?;
    (r == rate && samples == unit(data)?).then_some(n)
}
impl Decoder {
    pub(super) fn frame(&mut self, data: &[u8], out: &mut Pcm) -> Option<()> {
        let (rate, n) = header(data)?;
        let samples = unit(data)?;
        let mut mix = vec![];
        self.dependents(data.get(n..)?, rate, samples, &mut mix)?;
        let mut all = vec![];
        self.single(&data[..n], &mut all)?;
        if all.len() != samples {
            return None;
        }
        self.output(out, all, &mix, samples);
        Some(())
    }
    fn dependents(
        &mut self,
        mut rest: &[u8],
        rate: usize,
        samples: usize,
        mix: &mut Vec<Mixed>,
    ) -> Option<()> {
        let mut parts = Vec::new();
        while !rest.is_empty() {
            let size = extension_size(rest, parts.len(), rate, samples)?;
            parts.push(rest.get(..size)?);
            rest = &rest[size..];
        }
        self.extensions.resize_with(parts.len(), Self::default);
        self.suppress = 0;
        self.level = [0.; 2];
        for (part, dec) in parts.iter().zip(&mut self.extensions) {
            dec.suppress = 0;
            dec.level = self.level;
            let at = mix.len();
            dec.single(part, mix)?;
            if mix.len() != at + samples || self.suppress & dec.locations != 0 {
                return None;
            }
            self.suppress |= dec.locations;
            self.level = dec.level;
        }
        Some(())
    }
    fn output(&self, out: &mut Pcm, mut all: Vec<Mixed>, mix: &[Mixed], samples: usize) {
        for ext in mix.chunks_exact(samples) {
            for (dst, src) in all.iter_mut().zip(ext) {
                for (dst, src) in dst.iter_mut().zip(src) {
                    *dst += src
                }
            }
        }
        let scale = mix::headroom(std::iter::once(self.level));
        if scale < 1. {
            for v in &mut all {
                v[0] *= scale;
                v[1] *= scale
            }
        }
        // Left, centre and right are the locations at the top, those at the
        // side stand in three places.
        let places = self.locations | self.suppress;
        if places & 0x1840 == 0 {
            all.iter_mut().for_each(mix::beside)
        }
        out.add(places & !0xa000 != 0 && places != 0x4000, all);
    }
    fn metadata(b: &mut Bits, mode: usize) -> Option<()> {
        for _ in 0..if mode == 0 { 2 } else { 1 } {
            b.skip(5)?;
            for n in [8, 8, 7] {
                if b.flag()? {
                    b.skip(n)?
                }
            }
        }
        b.skip(2)?;
        for _ in 0..2 {
            if b.flag()? {
                b.skip(14)?
            }
        }
        if b.flag()? {
            let len = 1 + b.get(6)?;
            b.skip(len * 8)?
        }
        Some(())
    }
    fn single(&mut self, data: &[u8], out: &mut Vec<Mixed>) -> Option<()> {
        let mut b = Bits::new(data);
        if *data.get(5)? >> 3 > 10 {
            return self.enhanced(&mut b, out);
        }
        b.skip(40)?;
        b.skip(5)?;
        b.skip(3)?;
        let mode = b.get(3)?;
        if mode & 1 != 0 && mode != 1 {
            b.skip(2)?
        }
        if mode & 4 != 0 {
            b.skip(2)?
        }
        if mode == 2 {
            b.skip(2)?
        }
        let lfe = b.flag()?;
        let mut f = Frame::new(mode, lfe, (data[4] >> 6) as usize);
        f.route(None, self)?;
        f.seed ^= u16::from_be_bytes([data[2], data[3]]) as u32;
        Self::metadata(&mut b, mode)?;
        for _ in 0..6 {
            f.block(&mut b, self, out)?
        }
        Some(())
    }
}
pub(super) fn decode(m: &mut Media, data: &[u8]) -> Option<()> {
    crate::packets::decode(m, data)
}

// Use the transmitted frame checksum as part of the dither seed. The
// sequence is independent of seek history and unrelated between channels.
fn noise(seed: &mut u32, exp: i32) -> f64 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed as i32 as f64) * 2f64.powi(-31 - exp) * std::f64::consts::FRAC_1_SQRT_2
}
pub(super) fn unit(data: &[u8]) -> Option<usize> {
    component(data)?;
    Some(if data[5] >> 3 <= 10 {
        1536
    } else {
        [256, 512, 768, 1536][(data[4] as usize >> 4) & 3]
    })
}

#[cfg(test)]
mod tests;

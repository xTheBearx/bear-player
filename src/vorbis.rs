// Xiph Vorbis I. Bits are packed least-significant first. Each codeword
// follows its path from the root, in the order assigned by the setup header.
use crate::{Media, aac, binary::LIMIT, binary::le, mix, surround::Pcm};
use std::f64::consts::FRAC_PI_2;
struct Input<'a>(&'a [u8], usize);
fn ilog(n: usize) -> usize {
    (usize::BITS - n.leading_zeros()) as usize
}
impl Input<'_> {
    fn get(&mut self, n: usize) -> Option<usize> {
        if n > 32 || self.1 + n > self.0.len() * 8 {
            return None;
        }
        let mut v = 0;
        let mut used = 0;
        while used < n {
            let shift = self.1 % 8;
            let take = (8 - shift).min(n - used);
            v |= ((self.0[self.1 / 8] as usize >> shift) & ((1 << take) - 1)) << used;
            used += take;
            self.1 += take;
        }
        Some(v)
    }
    fn bit(&mut self) -> Option<bool> {
        Some(self.get(1)? != 0)
    }
    fn float(&mut self) -> Option<f64> {
        let v = self.get(32)?;
        Some(
            (v & 0x1fffff) as f64
                * 2f64.powi(((v >> 21) & 1023) as i32 - 788)
                * if v >> 31 != 0 { -1. } else { 1. },
        )
    }
}
struct Book {
    nodes: Vec<[i32; 2]>,
    dim: usize,
    values: Vec<f64>,
}
mod book;
mod floor;
use floor::Floor;
struct Residue {
    kind: usize,
    begin: usize,
    end: usize,
    size: usize,
    class: usize,
    passes: Vec<[Option<usize>; 8]>,
}
mod residue;
use residue::Spectrum;
struct Mapping {
    pair: Vec<(usize, usize)>,
    mux: Vec<usize>,
    sub: Vec<(usize, usize)>,
}
pub(super) struct Decoder {
    sizes: [usize; 2],
    speakers: Vec<mix::Gains>,
    books: Vec<Book>,
    floors: Vec<Floor>,
    residues: Vec<Residue>,
    maps: Vec<Mapping>,
    modes: Vec<(bool, usize)>,
    previous: Vec<Vec<f64>>,
}
impl Decoder {
    /// Headers as MKV and other containers store them: laced together.
    pub(super) fn private(data: &[u8]) -> Option<(Self, u32)> {
        let mut s = data.strip_prefix(&[2])?;
        let mut lace = || {
            let mut sum = 0usize;
            loop {
                let (v, rest) = s.split_first()?;
                s = rest;
                sum += *v as usize;
                if *v != 255 {
                    return Some(sum);
                }
            }
        };
        let a = lace()?;
        let b = lace()?;
        if !s.get(a..a + b)?.starts_with(b"\x03vorbis") {
            return None;
        }
        let mut m = Media::default();
        let d = Self::new(&s[..a], &s[a + b..], &mut m)?;
        Some((d, m.rate))
    }
    /// Block size of an audio packet from its first byte. Each packet yields
    /// a quarter of its own and the previous size, the first one nothing.
    pub(super) fn block(&self, first: u8) -> Option<usize> {
        if first & 1 != 0 {
            return None;
        }
        let mode = (first as usize >> 1) & ((1 << ilog(self.modes.len() - 1)) - 1);
        Some(self.sizes[self.modes.get(mode)?.0 as usize])
    }
    pub(super) fn reset(&mut self) {
        self.previous.clear()
    }
    pub(super) fn new(head: &[u8], setup: &[u8], m: &mut Media) -> Option<Self> {
        let (sizes, speakers, channels) = Self::identification(head, m)?;
        let mut b = Input(setup.strip_prefix(b"\x05vorbis")?, 0);
        let books = Self::books(&mut b)?;
        let mut floors = vec![];
        for _ in 0..=b.get(6)? {
            floors.push(Floor::read(&mut b)?)
        }
        let mut residues = vec![];
        for _ in 0..=b.get(6)? {
            residues.push(Residue::read(&mut b)?)
        }
        let mut maps = vec![];
        for _ in 0..=b.get(6)? {
            maps.push(Mapping::read(&mut b, channels)?);
        }
        let modes = Self::modes(&mut b)?;
        Some(Self {
            sizes,
            speakers,
            books,
            floors,
            residues,
            maps,
            modes,
            previous: vec![],
        })
    }

    fn identification(head: &[u8], m: &mut Media) -> Option<([usize; 2], Vec<mix::Gains>, usize)> {
        if !head.starts_with(b"\x01vorbis") || le(head, 7)? != 0 || head.get(29)? & 1 == 0 {
            return None;
        }
        let channels = head[11] as usize;
        let speakers = mix::weights(mix::vorbis_order(channels));
        if channels == 0 || speakers.is_empty() {
            return None;
        }
        let sizes = [1 << (head[28] & 15), 1 << (head[28] >> 4)];
        if sizes[0] < 64 || sizes[1] > 8192 || sizes[0] > sizes[1] {
            return None;
        }
        m.rate = le(head, 12)? as u32;
        if !(1..=384000).contains(&m.rate) {
            return None;
        }
        Some((sizes, speakers, channels))
    }

    fn books(b: &mut Input) -> Option<Vec<Book>> {
        let mut books = vec![];
        let mut budget = 64 << 20;
        for _ in 0..=b.get(8)? {
            books.push(Book::read(b, &mut budget)?)
        }
        for _ in 0..=b.get(6)? {
            if b.get(16)? != 0 {
                return None;
            }
        }
        Some(books)
    }
    fn modes(b: &mut Input) -> Option<Vec<(bool, usize)>> {
        let mut modes = vec![];
        for _ in 0..=b.get(6)? {
            let long = b.bit()?;
            if b.get(32)? != 0 {
                return None;
            }
            modes.push((long, b.get(8)?))
        }
        if !b.bit()? {
            return None;
        }
        Some(modes)
    }

    pub(super) fn packet(&mut self, data: &[u8], out: &mut Pcm) -> Option<()> {
        let mut b = Input(data, 0);
        if b.bit()? {
            return None;
        }
        let &(long, mapping) = self.modes.get(b.get(ilog(self.modes.len() - 1))?)?;
        let map = self.maps.get(mapping)?;
        let n = self.sizes[long as usize];
        let left = if long && !b.bit()? { self.sizes[0] } else { n };
        let right = if long && !b.bit()? { self.sizes[0] } else { n };
        let window = Window { n, left, right };
        let spectra = self.spectra(&mut b, map, n)?;
        let block = window.transform(spectra);
        self.overlap(out, block, n)
    }

    fn spectra(&self, b: &mut Input, map: &Mapping, n: usize) -> Option<Spectra> {
        let mut curves = vec![];
        let mut used = vec![];
        for &s in &map.mux {
            // A packet may end early. What is missing then counts as silence.
            let floor = self
                .floors
                .get(map.sub.get(s)?.0)?
                .curve(b, &self.books, n / 2)
                .flatten();
            used.push(floor.is_some());
            curves.push(floor)
        }
        for &(a, z) in &map.pair {
            if used[a] || used[z] {
                used[a] = true;
                used[z] = true
            }
        }
        let mut coeff = self.coefficients(b, map, n, &used)?;
        map.decouple(&mut coeff, n);
        Some(Spectra { curves, coeff })
    }
    fn coefficients(
        &self,
        b: &mut Input,
        map: &Mapping,
        n: usize,
        used: &[bool],
    ) -> Option<Vec<Vec<f64>>> {
        let mut coeff = vec![vec![0.; n / 2]; self.speakers.len()];
        for (s, &(_, r)) in map.sub.iter().enumerate() {
            let ids = (0..self.speakers.len())
                .filter(|&i| map.mux[i] == s)
                .collect::<Vec<_>>();
            let into = Spectrum {
                out: &mut coeff,
                ids: &ids,
                used,
            };
            if self.residues.get(r)?.add(b, &self.books, into).is_none() {
                break;
            }
        }
        Some(coeff)
    }

    fn overlap(&mut self, out: &mut Pcm, block: Vec<Vec<f64>>, n: usize) -> Option<()> {
        if self.previous.is_empty() {
            self.previous = block;
            return Some(());
        }
        let old = self.previous[0].len();
        let len = (old + n) / 4;
        if out.len() + len > LIMIT / 8 {
            return None;
        }
        let mut all = Vec::with_capacity(len);
        for i in 0..len {
            let mut frame = mix::Gains::default();
            for (c, w) in self.speakers.iter().enumerate() {
                let a = self.previous[c].get(i + old / 2).copied().unwrap_or(0.);
                let z = (i + n / 2).checked_sub(len).map_or(0., |k| block[c][k]);
                let v = (a + z) as f32;
                if !v.is_finite() {
                    return None;
                }
                for (sum, w) in frame.iter_mut().zip(w) {
                    *sum += v * w
                }
            }
            all.push(frame)
        }
        out.add(mix::wide(&self.speakers), all);
        self.previous = block;
        Some(())
    }
}

impl Mapping {
    fn read(b: &mut Input, channels: usize) -> Option<Self> {
        if b.get(16)? != 0 {
            return None;
        }
        let count = if b.bit()? { b.get(4)? + 1 } else { 1 };
        let pair = Self::pairs(b, channels)?;
        if b.get(2)? != 0 {
            return None;
        }
        let mut mux = vec![];
        for _ in 0..channels {
            mux.push(if count > 1 { b.get(4)? } else { 0 })
        }
        let mut sub = vec![];
        for _ in 0..count {
            b.get(8)?;
            sub.push((b.get(8)?, b.get(8)?))
        }
        Some(Self { pair, mux, sub })
    }
    fn pairs(b: &mut Input, channels: usize) -> Option<Vec<(usize, usize)>> {
        let mut pair = vec![];
        if b.bit()? {
            for _ in 0..=b.get(8)? {
                let a = b.get(ilog(channels - 1))?;
                let z = b.get(ilog(channels - 1))?;
                if a == z || a.max(z) >= channels {
                    return None;
                }
                pair.push((a, z))
            }
        }
        Some(pair)
    }

    fn decouple(&self, coeff: &mut [Vec<f64>], n: usize) {
        for &(a, z) in self.pair.iter().rev() {
            for j in 0..n / 2 {
                let (mag, ang) = (coeff[a][j], coeff[z][j]);
                let other = if mag > 0. {
                    mag - ang.abs()
                } else {
                    mag + ang.abs()
                };
                (coeff[a][j], coeff[z][j]) = if ang > 0. { (mag, other) } else { (other, mag) };
            }
        }
    }
}

struct Spectra {
    curves: Vec<Option<Vec<f64>>>,
    coeff: Vec<Vec<f64>>,
}

struct Window {
    n: usize,
    left: usize,
    right: usize,
}

impl Window {
    fn transform(&self, spectra: Spectra) -> Vec<Vec<f64>> {
        let Spectra { mut coeff, curves } = spectra;
        let n = self.n;
        let mut block = vec![];
        for (ch, curve) in coeff.iter_mut().zip(curves) {
            if let Some(curve) = curve {
                for (x, v) in ch.iter_mut().zip(curve) {
                    *x *= v * (n / 2) as f64
                }
            } else {
                ch.fill(0.)
            }
            let mut y = aac::inverse(ch);
            self.apply(&mut y);
            block.push(y)
        }
        block
    }

    fn apply(&self, y: &mut [f64]) {
        let Self { n, left, right } = *self;
        for (i, v) in y.iter_mut().enumerate() {
            let (k, w) = if i < n / 2 {
                (i, left)
            } else {
                (n - 1 - i, right)
            };
            let start = (n - w) / 4;
            if k < start {
                *v = 0.
            } else if k < start + w / 2 {
                *v *= (FRAC_PI_2
                    * (FRAC_PI_2 * (2 * k - 2 * start + 1) as f64 / w as f64)
                        .sin()
                        .powi(2))
                .sin()
            }
        }
    }
}
use std::io::Cursor;
mod track;
pub(crate) use track::Track;
/// Ends of silent stretches which fill a gap of any plausible length.
pub(super) fn silence(missing: usize, start: usize) -> Option<Vec<usize>> {
    const STEP: usize = 1 << 15;
    (missing < 1 << 33).then(|| {
        (1..=missing.div_ceil(STEP))
            .map(|k| start + (k * STEP).min(missing))
            .collect()
    })
}
mod ogg;
pub(crate) use ogg::{Ogg, scan_ogg, sum};
pub(super) fn decode(m: &mut Media, data: &[u8]) -> Option<()> {
    let mut r = Cursor::new(data);
    let mut t = Track::ogg(m, &mut r)?;
    if t.samples > LIMIT / 8 {
        return None;
    }
    t.load(&mut r, m, 0, t.samples)
}

#[cfg(test)]
mod tests;

// Sample storage for eight-bit and deeper pictures. The decoder is generic
// over the sample type, so eight-bit video keeps twice the vector width.
use crate::pool::{Rows, Writer};
use std::{
    ops::{Add, Mul, Shr, Sub},
    sync::Arc,
};

/// Intermediate type of filters, wide enough for one six-tap pass.
pub trait Mid:
    Copy
    + Default
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Shr<u32, Output = Self>
    + Ord
{
    fn of(v: i32) -> Self;
    fn int(self) -> i32;
}
impl Mid for i16 {
    #[inline(always)]
    fn of(v: i32) -> Self {
        v as i16
    }
    #[inline(always)]
    fn int(self) -> i32 {
        self as i32
    }
}
impl Mid for i32 {
    #[inline(always)]
    fn of(v: i32) -> Self {
        v
    }
    #[inline(always)]
    fn int(self) -> i32 {
        self
    }
}
pub trait Sample: Copy + Default + Send + Sync + 'static {
    type Mid: Mid;
    fn mid(self) -> Self::Mid;
    fn int(self) -> i32;
    /// Clamp to the sample range.
    fn clip(v: i32, max: i32) -> Self;
    fn clip_mid(v: Self::Mid, max: i32) -> Self;
    fn average(self, other: Self) -> Self;
    fn planes(s: &Planes) -> &[Arc<Rows<Self>>; 3];
}
impl Sample for u8 {
    type Mid = i16;
    #[inline(always)]
    fn mid(self) -> i16 {
        self as i16
    }
    #[inline(always)]
    fn int(self) -> i32 {
        self as i32
    }
    #[inline(always)]
    fn clip(v: i32, _: i32) -> u8 {
        v.clamp(0, 255) as u8
    }
    #[inline(always)]
    fn clip_mid(v: i16, _: i32) -> u8 {
        v.clamp(0, 255) as u8
    }
    #[inline(always)]
    fn average(self, other: u8) -> u8 {
        ((self as u16 + other as u16 + 1) >> 1) as u8
    }
    fn planes(s: &Planes) -> &[Arc<Rows<u8>>; 3] {
        let Planes::Narrow(p) = s else {
            unreachable!()
        };
        p
    }
}
impl Sample for u16 {
    type Mid = i32;
    #[inline(always)]
    fn mid(self) -> i32 {
        self as i32
    }
    #[inline(always)]
    fn int(self) -> i32 {
        self as i32
    }
    #[inline(always)]
    fn clip(v: i32, max: i32) -> u16 {
        v.clamp(0, max) as u16
    }
    #[inline(always)]
    fn clip_mid(v: i32, max: i32) -> u16 {
        v.clamp(0, max) as u16
    }
    #[inline(always)]
    fn average(self, other: u16) -> u16 {
        ((self as u32 + other as u32 + 1) >> 1) as u16
    }
    fn planes(s: &Planes) -> &[Arc<Rows<u16>>; 3] {
        let Planes::Wide(p) = s else { unreachable!() };
        p
    }
}
/// Three planes with a stride equal to the coded width, while they are
/// written.
pub enum Samples {
    Narrow([Writer<u8>; 3]),
    Wide([Writer<u16>; 3]),
}
/// The finished part of the planes.
pub enum Planes {
    Narrow([Arc<Rows<u8>>; 3]),
    Wide([Arc<Rows<u16>>; 3]),
}
pub enum View<'a> {
    Narrow([&'a [u8]; 3]),
    Wide([&'a [u16]; 3]),
}
impl Samples {
    pub fn share(&self) -> Planes {
        match self {
            Self::Narrow(p) => Planes::Narrow(p.each_ref().map(|p| p.rows().clone())),
            Self::Wide(p) => Planes::Wide(p.each_ref().map(|p| p.rows().clone())),
        }
    }
    pub fn view(&self) -> View<'_> {
        match self {
            Self::Narrow(p) => View::Narrow(p.each_ref().map(|p| p.all())),
            Self::Wide(p) => View::Wide(p.each_ref().map(|p| p.all())),
        }
    }
    /// Fill every plane, used when nothing better is known.
    pub fn fill(&mut self, levels: [usize; 3]) {
        match self {
            Self::Narrow(p) => {
                for (p, v) in p.iter_mut().zip(levels) {
                    p.from(0).fill(v as u8)
                }
            }
            Self::Wide(p) => {
                for (p, v) in p.iter_mut().zip(levels) {
                    p.from(0).fill(v as u16)
                }
            }
        }
    }
}
impl Planes {
    pub fn view(&self) -> View<'_> {
        match self {
            Self::Narrow(p) => View::Narrow(p.each_ref().map(|p| p.ready())),
            Self::Wide(p) => View::Wide(p.each_ref().map(|p| p.ready())),
        }
    }
}

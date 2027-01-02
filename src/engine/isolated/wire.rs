//! Bounded message framing, decoder requests and stream properties.
use crate::engine::state::Description;
use bear_player::{Card, Details, Facts};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};

/// Keep native detail, directory pages and audio tracks mutually exclusive.
#[derive(Serialize, Deserialize)]
pub(super) enum Choice {
    Track(usize),
    Page(usize),
    Region([usize; 4]),
}

pub(super) type ResultIo<T> = io::Result<T>;
pub(super) const MAX_HEADER: usize = 12 << 20;
pub(super) const MAX_INFO: usize = 1 << 16;
pub(super) const MAX_PIXELS: usize = 8192 * 8192;
/// Three planes with two bytes each, and what tells them apart from RGB.
pub(super) const MAX_PICTURE: usize = largest(MAX_PIXELS);
pub(super) const fn largest(pixels: usize) -> usize {
    pixels * 6 + 64
}
pub(super) const MAX_PICTURES: usize = 4_000_000;
pub(super) fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid decoder response")
}
pub(super) fn write_bytes(out: &mut dyn Write, b: &[u8], max: usize) -> ResultIo<()> {
    if b.len() > max {
        return Err(bad());
    }
    out.write_all(&(b.len() as u32).to_le_bytes())?;
    out.write_all(b)
}
pub(super) fn bytes(src: &mut dyn Read, max: usize) -> ResultIo<Vec<u8>> {
    bytes_reusing(src, max, Vec::new())
}

pub(super) fn bytes_reusing(
    src: &mut dyn Read,
    max: usize,
    mut spare: Vec<u8>,
) -> ResultIo<Vec<u8>> {
    let mut n = [0; 4];
    src.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    if n > max {
        return Err(bad());
    }
    // Never expose a stale tail, including on truncated messages. Do not
    // carry a large allocation into a smaller picture after format changes.
    if n == spare.len() {
        src.read_exact(&mut spare)?;
        return Ok(spare);
    }
    drop(spare);
    let mut b = Vec::new();
    b.try_reserve_exact(n).map_err(|_| bad())?;
    // Pictures are large, so the memory is not cleared before.
    if src.take(n as u64).read_to_end(&mut b)? < n {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(b)
}
pub(super) fn write_json(out: &mut dyn Write, x: &impl Serialize, max: usize) -> ResultIo<()> {
    write_bytes(out, &serde_json::to_vec(x)?, max)
}
pub(super) fn read_json<T: DeserializeOwned>(src: &mut dyn Read, max: usize) -> ResultIo<T> {
    serde_json::from_slice(&bytes(src, max)?).map_err(|_| bad())
}
#[derive(Serialize, Deserialize)]
pub(super) enum Start {
    Cover,
    Media {
        // A display name and extension only. The worker always reads fd 3 or
        // the single inherited Windows handle, never a path from this message.
        name: String,
        slide: f64,
        choice: Choice,
        // Whether to read the rest of a film that starts by a part.
        rest: bool,
    },
}
#[derive(Serialize, Deserialize)]
pub(super) struct Opened {
    pub(super) details: Details,
    // More becomes known after the start.
    pub(super) soon: bool,
    pub(super) description: Result<Description, String>,
    pub(super) end: f64,
    pub(super) replay: f32,
    pub(super) art: Option<(usize, usize)>,
}
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Pull {
    pub(super) seek: Option<(f64, i64)>,
    /// Asks for an `Answer` in place of a part.
    pub(super) ask: bool,
    /// The colours that the parent's graphics card converts.
    pub(super) card: Card,
    /// Request per-block data only for the visible inspector.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) inspect: bool,
}
#[derive(Serialize, Deserialize)]
pub(super) enum Answer {
    Wait,
    /// Nothing if the rest of the file could not be read.
    Done(Option<Box<Facts>>),
}

pub(super) const FPS: std::ops::RangeInclusive<f64> = 0.000001..=1_000_000.;
pub(super) const LENGTH: std::ops::RangeInclusive<f64> = 0.0..=u32::MAX as f64;
pub(super) const MAX_CAPTIONS: usize = 1024;
pub(super) fn too_many(tracks: usize, captions: usize, chapters: usize, missing: usize) -> bool {
    tracks > 65536 || captions > MAX_CAPTIONS || chapters > 100_000 || missing > 1_000_000
}
pub(super) fn valid_size(w: usize, h: usize) -> bool {
    (1..=8192).contains(&w) && (1..=8192).contains(&h)
}

fn valid_layout(m: &Description) -> bool {
    (!m.video || valid_size(m.w, m.h))
        && m.w <= 8192
        && m.h <= 8192
        && (1..=1_536_000).contains(&m.rate)
        && FPS.contains(&m.fps)
        && LENGTH.contains(&m.duration)
        && (0.0..=10000.).contains(&m.pixel)
        && m.turns <= 3
}
pub(super) fn validate(m: &Description) -> ResultIo<()> {
    if m.live
        || !m.audio && !m.video
        || !valid_layout(m)
        || too_many(
            m.tracks,
            m.captions.len(),
            m.chapters.len(),
            m.missing.len(),
        )
    {
        return Err(bad());
    }
    Ok(())
}

//! Validate pixel storage and exchange fixed-width block inspection data.
use super::wire::{ResultIo, bad, bytes, largest, write_bytes};
use crate::engine::validation::planes;
use bear_player::{Card, FrameInfo, Planes};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    sync::Arc,
};

pub(super) type ImageHeader = (usize, Option<usize>, Option<Inspector>);

#[derive(Serialize, Deserialize)]
pub(super) struct Inspector {
    kind: String,
    bytes: usize,
    depth: usize,
    cols: usize,
    crop: [usize; 2],
    count: usize,
}
impl Inspector {
    pub(super) fn describe(i: &bear_player::FrameInfo) -> Self {
        Self {
            kind: i.kind.to_owned(),
            bytes: i.bytes,
            depth: i.depth,
            cols: i.cols,
            crop: i.crop,
            count: i.blocks.len(),
        }
    }
    pub(super) fn read(self, src: &mut dyn Read) -> ResultIo<Arc<bear_player::FrameInfo>> {
        if !(1..=1024).contains(&self.cols)
            || self.count > self.cols * 1024
            || self.depth > 16
            || self.crop.iter().any(|n| *n > 16384)
        {
            return Err(bad());
        }
        let kind = match self.kind.as_str() {
            "IDR" => "IDR",
            "B" => "B",
            "P" => "P",
            "I" => "I",
            _ => return Err(bad()),
        };

        let blocks = read_blocks(src, self.count)?;
        Ok(Arc::new(bear_player::FrameInfo {
            kind,
            bytes: self.bytes,
            depth: self.depth,
            cols: self.cols,
            crop: self.crop,
            blocks,
        }))
    }
}

pub(super) fn read_blocks(
    src: &mut dyn Read,
    count: usize,
) -> ResultIo<Vec<bear_player::BlockInfo>> {
    let mut blocks = Vec::with_capacity(count);
    let raw = bytes(src, count * 20)?;
    if raw.len() != count * 20 {
        return Err(bad());
    }
    for row in raw.as_chunks::<20>().0 {
        let qp = i16::from_le_bytes([row[0], row[1]]);
        let motion = std::array::from_fn(|i| {
            if row[3] & (1 << i) == 0 {
                return None;
            }
            Some(std::array::from_fn(|j| {
                let begin = 4 + 8 * i + 4 * j;
                i32::from_le_bytes(row[begin..begin + 4].try_into().unwrap())
                    .clamp(-1_000_000, 1_000_000)
            }))
        });
        blocks.push(bear_player::BlockInfo {
            qp,
            large: row[2] != 0,
            motion,
        });
    }

    Ok(blocks)
}

pub(super) fn write_blocks(out: &mut dyn Write, info: &FrameInfo) -> ResultIo<()> {
    let mut buf = Vec::with_capacity(20 * info.blocks.len());
    for block in &info.blocks {
        buf.extend(block.qp.to_le_bytes());
        buf.push(block.large as u8);
        let [a, b] = block.motion;
        buf.push(a.is_some() as u8 | (b.is_some() as u8) << 1);
        for motion in block.motion {
            for v in motion.unwrap_or_default() {
                buf.extend(v.to_le_bytes())
            }
        }
    }
    write_bytes(out, &buf, 20 << 20)
}

/// Read a picture. It is RGB or has colours that this card converts, and its
/// length is that of the video.
pub(super) fn read_picture(
    src: &mut dyn Read,
    size: (usize, usize),
    card: Card,
    spare: Vec<u8>,
) -> ResultIo<(Vec<u8>, Option<Planes>)> {
    let pixels = super::wire::bytes_reusing(src, largest(size.0 * size.1), spare)?;
    let planes = planes(&pixels, size).map_err(|_| bad())?;
    if planes.is_some_and(|p| !p.fits(card)) {
        return Err(bad());
    }
    Ok((pixels, planes))
}

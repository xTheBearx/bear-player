//! Bounded picture, timeline and PCM messages shared by both processes.
use super::photo::{self, Layout};
#[cfg(test)]
use super::pixels::read_blocks;
use super::pixels::{ImageHeader, Inspector};
use super::wire::{
    FPS, MAX_CAPTIONS, MAX_HEADER, MAX_INFO, MAX_PICTURES, ResultIo, bad, bytes, read_json,
    write_bytes, write_json,
};
use crate::engine::state::{Chunk, Known, Output};
use bear_player::{
    Card,
    surround::{Pcm, front},
    text::Cue,
};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    time::Duration,
};

/// Comes before a timeline and, if there are new ones, the captions.
#[derive(Serialize, Deserialize)]
pub(super) struct News {
    pub(super) fps: f64,
    pub(super) end: f64,
    pub(super) moved: isize,
    pub(super) captions: bool,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Part {
    recovered: u64,
    last: bool,
    micros: u64,
    news: Option<News>,
    image: Option<ImageHeader>,
}

/// Leaves out a timeline that the parent has already.
#[derive(Default)]
pub(super) struct Told(Option<(usize, u64, u64, u64)>);
impl Told {
    pub(super) fn check(&mut self, chunk: &mut Chunk) {
        let Some(k) = &chunk.known else { return };
        let (starts, end) = k.timeline.display_times();
        let first = starts.first().map_or(0, |t| t.to_bits());
        let now = Some((starts.len(), first, end.to_bits(), k.fps.to_bits()));
        if self.0 == now && k.moved == 0 && k.captions.is_none() {
            chunk.known = None
        }
        self.0 = now
    }
}

pub(super) fn write_times(out: &mut dyn Write, starts: &[f64]) -> ResultIo<()> {
    let times: Vec<u8> = starts.iter().flat_map(|t| t.to_le_bytes()).collect();
    write_bytes(out, &times, 8 * MAX_PICTURES)
}
pub(super) fn read_timeline(src: &mut dyn Read, end: f64) -> ResultIo<bear_player::Timeline> {
    let times = bytes(src, 8 * MAX_PICTURES)?;
    if times.len() % 8 != 0 {
        return Err(bad());
    }
    let starts = times
        .as_chunks::<8>()
        .0
        .iter()
        .copied()
        .map(f64::from_le_bytes);
    bear_player::Timeline::from_display_times(starts.collect(), end).ok_or_else(bad)
}
pub(super) fn read_news(news: News, src: &mut dyn Read) -> ResultIo<Known> {
    if !FPS.contains(&news.fps) || news.moved.unsigned_abs() > MAX_PICTURES {
        return Err(bad());
    }
    let timeline = read_timeline(src, news.end)?;
    let captions = if news.captions {
        let captions: Vec<Vec<Cue>> = read_json(src, MAX_HEADER)?;
        if captions.len() > MAX_CAPTIONS {
            return Err(bad());
        }
        Some(captions)
    } else {
        None
    };
    Ok(Known {
        timeline,
        fps: news.fps,
        moved: news.moved,
        captions,
    })
}

fn header(chunk: &mut Chunk) -> Part {
    let image = chunk.image.as_ref().map(|im| {
        (
            im.index,
            im.field,
            im.info.as_deref().map(Inspector::describe),
        )
    });
    if let Some(known) = &mut chunk.known {
        // They come with everything else once the file has been read.
        let size = |c: &Vec<_>| serde_json::to_vec(c).map_or(usize::MAX, |b| b.len());
        known.captions.take_if(|c| size(c) > MAX_HEADER);
    }
    Part {
        news: chunk.known.as_ref().map(|k| News {
            fps: k.fps,
            end: k.timeline.display_times().1,
            moved: k.moved,
            captions: k.captions.is_some(),
        }),
        recovered: chunk.recovered,
        last: chunk.last,
        micros: chunk.elapsed.as_micros() as u64,
        image,
    }
}
pub(super) fn send_part(
    out: &mut dyn Write,
    mut chunk: Chunk,
    pixels: Option<&[u8]>,
) -> ResultIo<()> {
    let part = header(&mut chunk);
    write_json(out, &Ok::<_, String>(part), MAX_INFO)?;
    if let Some(known) = chunk.known {
        write_times(out, known.timeline.display_times().0)?;
        if let Some(captions) = known.captions {
            write_json(out, &captions, MAX_HEADER)?
        }
    }
    if let Some(im) = chunk.image {
        photo::send_image(out, im, pixels)?;
    }

    send_pcm(out, &chunk.pcm)
}
fn send_pcm(out: &mut dyn Write, pcm: &Pcm) -> ResultIo<()> {
    let raw = |v: &[f32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>();
    write_bytes(out, &raw(pcm.as_flattened()), 4096 * 8)?;
    // All channels follow if there are more than two.
    let full = (0..if pcm.wide() { pcm.len() } else { 0 })
        .map(|i| pcm.full(i).unwrap_or(front(pcm[i])))
        .collect::<Vec<_>>();
    write_bytes(out, &raw(full.as_flattened()), 4096 * 32)?;
    out.flush()
}
/// Every part uses the layout declared when opening the file.
pub(super) fn part(
    r: &mut dyn Read,
    pic: Option<Layout>,
    card: Card,
    wish: &std::sync::Mutex<crate::engine::Wish>,
) -> ResultIo<Output> {
    let header: Result<Part, String> = read_json(r, MAX_INFO)?;
    let h = match header {
        Ok(h) => h,
        Err(e) => return Ok(Err(e.into())),
    };
    let known = h.news.map(|news| read_news(news, r)).transpose()?;
    let image = if let Some(header) = h.image {
        let layout = pic.ok_or_else(bad)?;
        // Release the lock before reading from a possibly blocked worker.
        let spare = std::mem::take(&mut wish.lock().unwrap().spare);
        Some(layout.image(r, card, header, spare)?)
    } else {
        None
    };
    let pcm = read_pcm(r, image.is_none() && !h.last)?;
    Ok(Ok(Chunk {
        known,
        image,
        pcm,
        recovered: h.recovered,
        elapsed: Duration::from_micros(h.micros),
        last: h.last,
    }))
}
fn read_pcm(src: &mut dyn Read, required: bool) -> ResultIo<Pcm> {
    let raw = bytes(src, 4096 * 8)?;
    if raw.len() % 8 != 0 || (required && raw.is_empty()) {
        return Err(bad());
    }
    let full = bytes(src, 4096 * 32)?;
    if !full.is_empty() && full.len() != raw.len() * 4 {
        return Err(bad());
    }
    let numbers = |raw: &[u8]| -> ResultIo<Vec<f32>> {
        raw.as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
            .map(|v| v.is_finite().then_some(v).ok_or_else(bad))
            .collect()
    };
    let (raw, full) = (numbers(&raw)?, numbers(&full)?);
    let (pairs, all) = (raw.as_chunks().0, full.as_chunks().0);
    let mut pcm = Pcm::from(vec![]);
    if all.is_empty() {
        pcm.extend_from_slice(pairs)
    }
    for (&pair, &all) in pairs.iter().zip(all) {
        pcm.push_full(pair, all)
    }
    Ok(pcm)
}

#[test]
fn inspector_keeps_the_signed_motion_and_rejects_short_rows() {
    let mut packet = Vec::from(20u32.to_le_bytes());
    packet.extend([0xff, 0xff, 1, 1]);
    packet.extend(42i32.to_le_bytes());
    packet.extend((-77i32).to_le_bytes());
    packet.extend([0; 8]);
    let block = read_blocks(&mut packet.as_slice(), 1).unwrap().remove(0);
    assert_eq!(block.qp, -1);
    assert!(block.large);
    assert_eq!(block.motion, [Some([42, -77]), None]);
    packet.pop();
    assert!(read_blocks(&mut packet.as_slice(), 1).is_err());
}

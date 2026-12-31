//! Bounded picture, timeline and PCM messages shared by both processes.
use super::*;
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
    fn describe(i: &bear_player::FrameInfo) -> Self {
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

fn read_blocks(src: &mut dyn Read, count: usize) -> ResultIo<Vec<bear_player::BlockInfo>> {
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
pub(super) fn send_part(out: &mut dyn Write, mut chunk: Chunk) -> ResultIo<()> {
    let part = header(&mut chunk);
    write_json(out, &Ok::<_, String>(part), MAX_INFO)?;
    if let Some(known) = chunk.known {
        write_times(out, known.timeline.display_times().0)?;
        if let Some(captions) = known.captions {
            write_json(out, &captions, MAX_HEADER)?
        }
    }
    if let Some(im) = chunk.image {
        photo::send_image(out, im)?;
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
/// Read a picture. It is RGB or has colours that this card converts, and its
/// length is that of the video.
pub(super) fn read_picture(
    src: &mut dyn Read,
    size: (usize, usize),
    card: Card,
) -> ResultIo<(Vec<u8>, Option<Planes>)> {
    let pixels = bytes(src, largest(size.0 * size.1))?;
    let planes = planes(&pixels, size).map_err(|_| bad())?;
    if planes.is_some_and(|p| !p.fits(card)) {
        return Err(bad());
    }
    Ok((pixels, planes))
}
/// Every part uses the layout declared when opening the file.
pub(super) fn part(r: &mut dyn Read, pic: Option<Layout>, card: Card) -> ResultIo<Output> {
    let header: Result<Part, String> = read_json(r, MAX_INFO)?;
    let h = match header {
        Ok(h) => h,
        Err(e) => return Ok(Err(e.into())),
    };
    let known = h.news.map(|news| read_news(news, r)).transpose()?;
    let image = match h.image {
        Some(header) => Some(pic.ok_or_else(bad)?.image(r, card, header)?),
        None => None,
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

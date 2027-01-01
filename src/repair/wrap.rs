// Collect what is left of files that mark their packets: transport and
// program streams, Matroska, AVI and Flash files, and bare streams. Every
// stretch is read as a file of its own behind a header that fits. The parts
// that can be shown go to a new Matroska file.
use super::{Done, Job, NOTHING, STOP, scan::Shape};
use crate::{demux::Codec, index};
use std::{ops::Range, path::Path};
mod assemble;
mod bare;
mod formats;
mod headers;
mod input;
mod invent;
mod matching;
mod output;
mod pictures;
mod preview;
mod segments;
mod selection;
mod streams;
mod target;
use headers::{Front, healthy};
use input::Stretch;
use matching::name;
pub(super) use preview::sample as preview_sample;
use target::Target;
fn keep_primary(all: &mut Vec<(Range<u64>, Stretch)>) -> Result<[usize; 2], String> {
    // Pieces of other files look different and are shorter.
    let mut sums: Vec<((String, [usize; 2]), f64)> = vec![];
    for (_, s) in all.iter() {
        for c in &s.clips {
            let own = (name(s).to_string(), c.size);
            match sums.iter_mut().find(|v| v.0 == own) {
                Some(v) => v.1 += c.length * c.length,
                None => sums.push((own, c.length * c.length)),
            }
        }
    }
    let most = sums.into_iter().max_by(|a, b| a.1.total_cmp(&b.1));
    let (own, _) = most.ok_or(NOTHING)?;
    all.retain_mut(|(_, s)| {
        let same = name(s) == own.0;
        s.clips.retain(|c| same && c.size == own.1);
        !s.clips.is_empty()
    });
    Ok(own.1)
}
impl Job<'_> {
    /// Find a header with which the packets can be used.
    fn header(
        &mut self,
        shape: Shape,
        list: &[Range<u64>],
        good: Option<&Path>,
    ) -> Option<(Front, String)> {
        let kinds: &[&str] = match shape {
            Shape::Matroska => &["mkv", "webm", "mka"],
            Shape::Avi => &["avi", "divx"],
            Shape::Flash => &["flv"],
            _ => return Some(Default::default()),
        };
        let mut search = selection::Search::new(shape, list);
        if let Some(path) = good {
            let front = healthy(path, shape)?;
            return search.valid(self, front);
        }
        search.select(self, kinds)
    }
    fn ranked_ranges(&self, shape: Shape) -> Vec<Range<u64>> {
        let islands = self.map.islands.iter().filter(|i| i.shape == shape);
        // Stretches without foreign data tell most.
        let mut list: Vec<(bool, u64, Range<u64>)> = islands
            .map(|i| {
                let long = i.range.end - i.range.start;
                (
                    i.covered > 1 << 18 && i.covered * 20 > long * 19,
                    long,
                    i.range.clone(),
                )
            })
            .collect();
        list.sort_by_key(|v| std::cmp::Reverse((v.0, v.1)));
        list.into_iter().map(|v| v.2).collect()
    }
    fn collect_stretches(
        &self,
        mut list: Vec<Range<u64>>,
        front: &Front,
        shape: Shape,
    ) -> Result<Vec<(Range<u64>, Stretch)>, String> {
        list.truncate(4096);
        list.sort_by_key(|r| r.start);
        let mut all: Vec<(Range<u64>, Stretch)> = vec![];
        let count = list.len();
        for (i, r) in list.into_iter().enumerate() {
            index::active().ok_or(STOP)?;
            (self.report)(format!(
                "Collecting pictures and sound… {}%",
                i * 100 / count
            ));
            if let Some(s) = self.stretch(&r, front, shape)
                && !s.clips.is_empty()
            {
                all.push((r, s))
            }
        }
        Ok(all)
    }
    fn wrapped_path(&mut self, targets: &[Target]) -> super::Destination {
        let web = |t: &Target| {
            let c = &t.codec;
            matches!(
                c,
                Codec::Vp8 | Codec::Vp9 | Codec::Av1 | Codec::Opus | Codec::Vorbis
            )
        };
        let web = targets.iter().all(web);
        self.target(
            if web {
                &["mkv", "webm"]
            } else {
                &["mkv", "mka"]
            },
            "mkv",
        )
    }
    /// Collect the parts of files of this kind.
    pub fn wrapped(&mut self, shape: Shape, good: Option<&Path>) -> Done {
        let list = self.ranked_ranges(shape);
        let found = self.header(shape, &list, good);
        index::active().ok_or(STOP)?;
        let (front, origin) = found.ok_or(match good {
            Some(_) => "The healthy file was made with other settings than the damaged one",
            None => NOTHING,
        })?;
        let mut all = self.collect_stretches(list, &front, shape)?;
        let size = keep_primary(&mut all)?;
        let best = all
            .iter()
            .enumerate()
            .max_by_key(|(_, (r, _))| r.end - r.start);
        let best = best.ok_or(NOTHING)?.0;
        let s = &mut all[best].1;
        let targets = self.targets(s, &front, shape)?;
        if targets.is_empty() {
            return Err("Files with these codecs cannot be repaired yet".into());
        }
        let out = self.wrapped_path(&targets)?;
        let mut total = assemble::save(self, &out, &targets, &mut all)?;
        let codec = |sound: bool| {
            let mut list = targets.iter().filter(|t| t.codec.audio() == sound);
            list.next().map(|t| t.codec.name().to_string())
        };
        total.video = codec(false).map(|c| (c, size));
        total.sound = codec(true);
        Ok((out, self.describe(&total, &origin)))
    }
    /// Copy the parts of sound that marks its packets.
    pub fn bare(&mut self, shape: Shape) -> Done {
        let (end, codec) = match shape {
            Shape::Aac => ("aac", Codec::Aac),
            Shape::Mpa => ("mp3", Codec::Mpa),
            Shape::Dolby => ("ac3", Codec::Dolby),
            _ => return Err("Files of this kind cannot be repaired yet".into()),
        };
        let kinds: &[&str] = match shape {
            Shape::Mpa => &["mp3", "mp2", "mpa"],
            Shape::Dolby => &["ac3", "eac3", "ec3"],
            _ => &["aac", "adts"],
        };
        let out = self.target(kinds, end)?;
        let file = self.audio_file(&out)?;
        let (total, packets) = self.copy_audio(shape, codec, &file, &out)?;
        if total.seconds == 0. {
            return Err(NOTHING.into());
        }
        self.finish_audio(file, &out, &total, packets)?;
        Ok((out, self.describe(&total, "")))
    }
}

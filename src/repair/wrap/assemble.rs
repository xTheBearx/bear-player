// Interleave recovered stretches once and feed packets to both files.
use super::{
    headers::shows,
    input::Stretch,
    matching::{data, pairs, partners, second},
    output::Copies,
    target::Target,
};
use crate::{
    demux::Packet,
    index,
    repair::{Job, NOTHING, STOP, Total, matroska},
};
use std::{ops::Range, path::Path};

type Ordered = (f64, usize, Packet);
type Saved = Result<(), String>;

type Interleaved = (Vec<Ordered>, Vec<u64>);
fn ordered(s: &mut Stretch, k: usize, map: &[Option<usize>]) -> Interleaved {
    let mut list = vec![];
    let mut cuts = vec![];
    for (j, i) in map.iter().enumerate() {
        let Some(i) = i else { continue };
        let mut packets = std::mem::take(&mut s.clips[k].lists[*i]);
        if shows(&s.layout.tracks[*i]) {
            cuts = pairs(s, *i, &mut packets)
        }
        // Sort by decode time while retaining the presentation timestamps.
        let mut times: Vec<f64> = packets.iter().map(|p| p.time).collect();
        times.sort_by(f64::total_cmp);
        list.extend(times.into_iter().zip(packets).map(|(t, p)| (t, j, p)))
    }
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    (list, cuts)
}

struct Mux<'a> {
    files: &'a Copies,
    writers: Vec<matroska::Output<'a>>,
    targets: &'a [Target],
    total: Total,
}

impl Mux<'_> {
    fn stretch(&mut self, s: &mut Stretch) -> Saved {
        let map = partners(s, self.targets);
        for k in 0..s.clips.len() {
            let (list, cuts) = ordered(s, k, &map);
            for (_, j, p) in list {
                index::active().ok_or(STOP)?;
                let i = map[j].ok_or(NOTHING)?;
                let picture = shows(&s.layout.tracks[i]);
                let bytes = data(s, i, &p, &self.targets[j].form);
                let mut bytes = bytes.ok_or("Cannot read recovered packet")?;
                if picture
                    && cuts.contains(&p.pos)
                    && let Some(at) = second(&bytes)
                {
                    bytes.truncate(at)
                }
                self.emit(j, p, &bytes, picture)?;
            }
            self.total.seconds += s.clips[k].length;
            self.total.parts += 1;
        }
        Ok(())
    }

    fn finish(self) -> Result<Total, String> {
        for writer in self.writers {
            writer.finish().map_err(|e| e.to_string())?;
        }
        Ok(self.total)
    }

    fn emit(&mut self, j: usize, p: Packet, b: &[u8], picture: bool) -> Saved {
        let flags = (p.key as u8) << 7 | (p.hidden as u8) << 3;
        self.total.used += b.len() as u64;
        let time = self.total.seconds + p.time;
        self.files.note(&self.targets[j].codec);
        for writer in &mut self.writers {
            let block = matroska::Block {
                track: j,
                time,
                length: p.length as f64,
                flags,
                picture,
            };
            let write = writer.add(block, b);
            write.map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

pub(super) fn save(
    job: &mut Job,
    out: &Path,
    targets: &[Target],
    all: &mut [(Range<u64>, Stretch)],
) -> Result<Total, String> {
    let files = Copies::new(job)?;
    let web = out
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("webm"));
    let mut mux = Mux {
        files: &files,
        writers: files.writers(web, targets)?,
        targets,
        total: Total::default(),
    };
    let count = all.len();
    for (n, (_, s)) in all.iter_mut().enumerate() {
        (job.report)(format!("Writing the new file… {}%", n * 100 / count));
        mux.stretch(s)?;
    }
    let total = mux.finish()?;
    files.publish(job, out)?;
    Ok(total)
}

// Check the staged bytes of repairs without a container before publishing.
use crate::{
    demux::{Codec, Input, frames},
    index,
    repair::{Job, RepairStats, STOP, Total, depth, scan::Shape},
};
use std::{io, ops::Range, path::Path};

use std::fmt::Display;
use tempfile::NamedTempFile as Staged;

fn failure(state: &mut depth::State, out: &Path, e: impl Display) -> String {
    state.terminal = true;
    format!("Cannot save {} · {e}", out.display())
}

pub(super) fn write_audio(
    state: &mut depth::State,
    file: &Staged,
    data: &[u8],
    out: &Path,
) -> Result<(), String> {
    let written = io::Write::write_all(&mut file.as_file(), data);
    written.map_err(|e| failure(state, out, e))
}

fn audio_total(codec: &Codec) -> Total {
    Total {
        sound: Some(codec.name().into()),
        ..Default::default()
    }
}
fn ranges(map: &crate::repair::Map, shape: Shape) -> Vec<Range<u64>> {
    let islands = map.islands.iter().filter(|i| i.shape == shape);
    islands.map(|i| i.range.clone()).collect()
}
type Frame = Option<(usize, f64)>;
fn frame(codec: &Codec, input: &mut Input, pos: u64, end: u64) -> Frame {
    let head = input.peek(pos, 1 << 13);
    let (rate, n, unit) = frames::sync(codec, &mut None, head)?;
    if n == 0 || rate == 0 || n as u64 > end - pos {
        return None;
    }
    Some((n, unit as f64 / rate as f64))
}

type StagedResult = Result<Staged, String>;
impl Job<'_> {
    pub(super) fn audio_file(&mut self, out: &Path) -> StagedResult {
        self.fresh().map_err(|e| failure(&mut self.depth, out, e))
    }

    pub(super) fn copy_audio(
        &mut self,
        shape: Shape,
        codec: Codec,
        file: &Staged,
        out: &Path,
    ) -> Result<(Total, usize), String> {
        let mut packets = 0;
        let mut total = audio_total(&codec);
        for r in ranges(&self.map, shape) {
            let mut pos = r.start;
            total.parts += 1;
            while pos < r.end {
                index::active().ok_or(STOP)?;
                match frame(&codec, &mut self.input, pos, r.end) {
                    Some((n, duration)) => {
                        let data = self.input.get(pos, n).ok_or(STOP)?;
                        write_audio(&mut self.depth, file, data, out)?;
                        packets += 1;
                        total.seconds += duration;
                        total.used += n as u64;
                        pos += n as u64
                    }
                    _ => pos += 1,
                }
            }
        }
        Ok((total, packets))
    }

    pub(super) fn finish_audio(
        &mut self,
        file: Staged,
        out: &Path,
        total: &Total,
        packets: usize,
    ) -> Result<(), String> {
        self.depth.terminal = true;
        let fail = |e| format!("Cannot save {} · {e}", out.display());
        let length = file.as_file().metadata().map_err(fail)?.len();
        if length != total.used {
            return Err("Incomplete repaired audio".into());
        }
        index::active().ok_or(STOP)?;
        file.persist_noclobber(out).map_err(|e| fail(e.error))?;
        self.depth.stats = Some(RepairStats {
            audio_packets: packets,
            duration_seconds: total.seconds,
            verified_copies: 1,
            ..Default::default()
        });
        Ok(())
    }
}

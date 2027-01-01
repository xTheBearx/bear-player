// Write the same MP4 media bytes once to each copy. Only the index varies.
use crate::{
    binary::be,
    containers::atom,
    demux::{Codec, Input, Packet, Track},
    index,
    repair::{Job, NOTHING, Part, STOP, boxes, clips, guess},
};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};
use tempfile::NamedTempFile as Staged;

pub(super) type Saved<T> = Result<T, String>;
pub(super) type Second = Option<(Staged, usize)>;

pub(super) struct Movie {
    pub(super) main: Staged,
    pub(super) second: Second,
    pub(super) record: Option<Vec<u8>>,
}

pub(super) fn error(out: &Path, cause: impl std::fmt::Display) -> String {
    if index::active().is_none() {
        return STOP.into();
    }
    format!("Cannot save {} ({cause})", out.display())
}

type Places = Vec<Vec<(u64, u32)>>;
type Sinks<'a> = [&'a mut dyn Write];
type Order = Vec<(f64, usize, usize)>;

fn order(parts: &[Part]) -> Saved<Order> {
    let mut order = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        index::active().ok_or(STOP)?;
        let times = p.track.packets.iter().map(|p| p.time);
        let mut times: Vec<_> = times.collect();
        times.sort_by(f64::total_cmp);
        let packets = times.into_iter().enumerate();
        order.extend(packets.map(|(k, t)| (t, i, k)))
    }
    // Half a second of each track at a time keeps reading sequential.
    order.sort_by_key(|&(t, i, k)| ((t * 2.) as u64, i, k));
    Ok(order)
}

fn start(parts: &[Part]) -> Vec<u8> {
    let mut head = boxes::boxed(b"ftyp", &[b"isom\0\0\x02\0isomiso2mp41"]);
    let size: u64 = parts.iter().map(|p| p.track.bytes()).sum();
    head.extend([0, 0, 0, 1, b'm', b'd', b'a', b't']);
    head.extend((16 + size).to_be_bytes());
    head
}

fn data(input: &mut Input, track: &Track, packet: &Packet) -> Saved<Vec<u8>> {
    if packet.pos == clips::SILENCE {
        return Ok(vec![0; packet.size as usize]);
    }
    let data = track.data(input, packet);
    data.filter(|b| b.len() == packet.size as usize)
        .ok_or_else(|| "The damaged file cannot be read".into())
}

fn send(writers: &mut [&mut dyn Write], data: &[u8]) -> Saved<()> {
    for (i, file) in writers.iter_mut().enumerate() {
        index::active().ok_or(STOP)?;
        file.write_all(data).map_err(|e| writing(i, e))?;
    }
    Ok(())
}

fn writing(i: usize, error: std::io::Error) -> String {
    if i == 0 {
        error.to_string()
    } else {
        format!("Could not write second copy ({error})")
    }
}

fn payload(job: &mut Job, parts: &[Part], files: &mut Sinks) -> Saved<Places> {
    let head = start(parts);
    send(files, &head)?;
    let mut pos = head.len() as u64;
    let mut places = vec![vec![]; parts.len()];
    let order = order(parts)?;
    let count = order.len().max(1);
    for (done, (_, i, k)) in order.into_iter().enumerate() {
        if done % 1024 == 0 {
            let percent = done * 100 / count;
            (job.report)(format!("Writing the new file… {percent}%"));
        }
        index::active().ok_or(STOP)?;
        let track = &parts[i].track;
        let packet = &track.packets[k];
        let bytes = data(&mut job.input, track, packet)?;
        send(files, &bytes)?;
        places[i].push((pos, packet.size));
        pos += packet.size as u64;
    }
    Ok(places)
}

fn trailer(moov: &[u8], parts: &[Part], places: &Places) -> Saved<Vec<u8>> {
    let bad = "The healthy file has an unusual index";
    let head = atom(moov, b"mvhd").ok_or(bad)?;
    let offset = if head.first() == Some(&1) { 20 } else { 12 };
    let scale = be(head, offset).ok_or(bad)? as u64;
    let length = parts.iter().map(Part::seconds).fold(0., f64::max);
    let ticks = (length * scale as f64) as u64;
    let header = boxes::header(head, 4, ticks).ok_or(bad)?;
    let mut body = boxes::boxed(b"mvhd", &[&header]);
    for (p, table) in parts.iter().zip(places) {
        index::active().ok_or(STOP)?;
        body.extend(boxes::describe(p, table, scale).ok_or(bad)?)
    }
    Ok(boxes::boxed(b"moov", &[&body]))
}

fn alternate(part: &mut Part, record: Vec<u8>) -> Saved<()> {
    part.track.private = record;
    part.model = guess::model(part).ok_or(NOTHING)?;
    Ok(())
}

fn finish(file: &mut dyn Write, trailer: &[u8], i: usize) -> Saved<()> {
    index::active().ok_or(STOP)?;
    file.write_all(trailer).map_err(|e| writing(i, e))?;
    file.flush().map_err(|e| writing(i, e))
}

pub(super) fn movie(
    job: &mut Job,
    moov: &[u8],
    parts: &mut [Part],
    files: &mut Movie,
) -> Saved<()> {
    fn buffer(file: &Staged) -> BufWriter<&File> {
        BufWriter::with_capacity(1 << 20, file.as_file())
    }
    let mut first = buffer(&files.main);
    let mut other = files.second.as_ref().map(|s| buffer(&s.0));
    let mut writers: Vec<&mut dyn Write> = vec![&mut first];
    if let Some(w) = &mut other {
        writers.push(w);
    }
    let places = payload(job, parts, &mut writers)?;
    finish(&mut first, &trailer(moov, parts, &places)?, 0)?;
    if let (Some(w), Some(record)) = (&mut other, files.record.take()) {
        let hevc = parts.iter_mut().find(|p| p.track.codec == Codec::Hevc);
        let part = hevc.ok_or(NOTHING)?;
        alternate(part, record)?;
        finish(w, &trailer(moov, parts, &places)?, 1)?;
    }
    Ok(())
}

#[test]
fn second_destination_short_write_is_an_error() {
    let mut first = Vec::<u8>::new();
    let mut room = [0; 2];
    let mut second = &mut room[..];
    let result = send(&mut [&mut first, &mut second], &[1, 2, 3]);
    assert!(result.unwrap_err().contains("second copy"));
    assert_eq!(first, [1, 2, 3]);
    assert_eq!(room, [1, 2]);
}

#[cfg(test)]
mod errors {
    use super::*;
    use std::io::{Error, ErrorKind, Result};

    struct FailedDisk(ErrorKind);

    impl Write for FailedDisk {
        fn write(&mut self, bytes: &[u8]) -> Result<usize> {
            if self.0 == ErrorKind::PermissionDenied {
                return Err(Error::from(self.0));
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> Result<()> {
            Err(Error::from(self.0))
        }
    }

    #[test]
    fn write_and_flush_errors_retain_the_cause_and_destination() {
        for kind in [ErrorKind::PermissionDenied, ErrorKind::StorageFull] {
            let cause = Error::from(kind).to_string();
            for i in 0..2 {
                let result = finish(&mut FailedDisk(kind), b"trailer", i);
                let message = error(Path::new("copy.mp4"), result.unwrap_err());
                assert!(message.contains("copy.mp4"));
                assert!(message.contains(&cause));
                assert_eq!(message.contains("second copy"), i == 1);
            }
        }
    }
}

// Verify the staged repair with the player's readers before publication.
use super::*;
use crate::demux::{Holes, Layout, mkv};
use tempfile::NamedTempFile;

type Checked<T> = Result<T, String>;
type Status = Checked<()>;

/// Reopened container counts refer to one copy. Only HEVC key pictures
/// are sampled for decoding and this count includes both outputs.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct RepairStats {
    /// Number of video packets in the reopened container.
    pub video_packets: usize,
    /// Number of audio packets in the reopened container.
    pub audio_packets: usize,
    /// Measured duration of the reopened copy in seconds.
    pub duration_seconds: f64,
    /// Latest audio packet end minus latest video packet end, when known.
    pub audio_end_delta_seconds: Option<f64>,
    /// HEVC key pictures decoded for verification across the outputs.
    pub checked_pictures: usize,
    /// Number of saved copies that passed the verification checks.
    pub verified_copies: usize,
    /// Picture width and height in pixels when available.
    pub video_size: Option<[usize; 2]>,
    /// Primary video sample precision in bits when known.
    pub bit_depth: Option<usize>,
    /// Alternate copy's sample precision in bits when known.
    pub alternate_depth: Option<usize>,
}

impl RepairStats {
    /// Distinguish sample decoding from checking the whole packet table.
    pub fn summary(&self) -> String {
        let video = self.video_packets;
        let audio = self.audio_packets;
        let duration = self.duration_seconds;
        let copies = self.verified_copies;
        let mut text = format!("Checked files · {copies} · {duration:.3} s");
        text += &format!(" · {video} video and {audio} audio packets");
        if self.checked_pictures > 0 {
            let n = self.checked_pictures;
            text += &format!(" · {n} HEVC key pictures checked");
        } else if self.bit_depth.is_some() {
            text += " · Container checked, pictures untested";
        }
        if let Some(delta) = self.audio_end_delta_seconds {
            let ms = delta * 1000.;
            text += &format!(" · Audio end {ms:+.0} ms relative to video");
        }
        text
    }
}

/// Intended packet counts. PCM may be rechunked by the MP4 reader.
#[derive(Default, Clone, Copy)]
pub(in crate::repair) struct Expected {
    video: usize,
    audio: usize,
    pcm_audio_bytes: Option<u64>,
    hevc: bool,
}

impl Expected {
    pub(super) fn movie(parts: &[Part]) -> Self {
        let mut expected = Self::default();
        for part in parts {
            let t = &part.track;
            if t.codec.audio() || t.codec.video() || t.size[0] > 0 {
                expected.add(&t.codec, t.packets.len());
            }
        }
        if parts.iter().any(|p| p.track.pcm.is_some()) {
            let audio = parts.iter().filter(|p| p.track.codec.audio());
            let bytes = audio.map(|p| p.track.bytes()).sum();
            expected.pcm_audio_bytes = Some(bytes);
        }
        expected
    }

    fn check_audio_bytes(self, layout: &Layout) -> Status {
        if let Some(bytes) = self.pcm_audio_bytes {
            let audio = layout.tracks.iter().filter(|t| t.codec.audio());
            if bytes != audio.map(Track::bytes).sum::<u64>() {
                return Err("Incomplete audio in repaired movie".into());
            }
        }
        Ok(())
    }

    pub(in crate::repair) fn record(&mut self, codec: &Codec) {
        self.add(codec, 1)
    }

    fn add(&mut self, codec: &Codec, count: usize) {
        if codec.audio() {
            self.audio += count;
        } else {
            self.video += count;
            self.hevc |= *codec == Codec::Hevc;
        }
    }

    fn validate(&self, stats: &RepairStats, depth: Option<usize>) -> Status {
        if self.video != stats.video_packets {
            return Err("Incomplete video packet table".into());
        }
        let mut audio = self.audio == stats.audio_packets;
        if self.pcm_audio_bytes.is_some() && self.audio > 0 {
            audio = stats.audio_packets > 0;
        }
        if !audio {
            return Err("Incomplete audio packet table".into());
        }
        if depth.is_some() && depth != stats.bit_depth {
            return Err("Unexpected bit depth in the HEVC output".into());
        }
        Ok(())
    }

    pub(super) fn check(
        self,
        main: &NamedTempFile,
        depth: Option<usize>,
        second: Option<&(NamedTempFile, usize)>,
    ) -> Checked<RepairStats> {
        let mut stats = inspect(main, self)?;
        self.validate(&stats, depth)?;
        if let Some((file, bits)) = second {
            let other = inspect(file, self)?;
            self.validate(&other, Some(*bits))?;
            stats.combine(other)?;
        }
        Ok(stats)
    }
}

impl RepairStats {
    fn combine(&mut self, other: Self) -> Checked<()> {
        if self.video_size != other.video_size
            || self.bit_depth == other.bit_depth
            || self.video_packets != other.video_packets
            || self.audio_packets != other.audio_packets
            || self.duration_seconds != other.duration_seconds
        {
            return Err("The two repaired tracks disagree".into());
        }
        self.checked_pictures += other.checked_pictures;
        self.alternate_depth = other.bit_depth;
        self.verified_copies += 1;
        Ok(())
    }
}

fn inspect(file: &NamedTempFile, expect: Expected) -> Checked<RepairStats> {
    index::active().ok_or(STOP)?;
    let reader = file.reopen().map_err(|e| e.to_string())?;
    let mut input = Input::new(Box::new(reader)).ok_or("Cannot reopen repair")?;
    let layout = if input.peek(0, 4) == [0x1a, 0x45, 0xdf, 0xa3] {
        mkv::parse(&mut input)
    } else {
        mp4::parse(&mut input, Holes::default())
    };
    index::active().ok_or(STOP)?;
    let layout = layout.ok_or("Cannot read the repaired index")?;
    if layout.damaged || layout.expected > input.len {
        return Err("The repaired index is incomplete".into());
    }
    expect.check_audio_bytes(&layout)?;
    let mut stats = tables(&layout, input.len)?;
    if expect.hevc {
        let track = layout.tracks.iter().find(|t| t.codec == Codec::Hevc);
        let track = track.ok_or("Missing HEVC track")?;
        let sets = raw::sets(&Codec::Hevc, &track.private);
        stats.bit_depth = hevc::depth(&sets);
        if matches!(stats.bit_depth, Some(8 | 10)) {
            stats.checked_pictures = sample_keys(&mut input, track)?;
        }
    }
    Ok(stats)
}

// Packet offsets must stay in the staged file. Presentation timestamps
// can be out of order for B pictures, so use the latest end of each track.
fn end(track: &Track, len: u64) -> Checked<Option<f64>> {
    let mut last: Option<f64> = None;
    for group in track.packets.chunks(1024) {
        index::active().ok_or(STOP)?;
        for p in group {
            if p.pos > len || p.size as u64 > len - p.pos {
                return Err("Packet outside the repaired file".into());
            }
            let end = p.time + p.length as f64;
            if end.is_finite() {
                last = Some(last.map_or(end, |t| t.max(end)));
            }
        }
    }
    Ok(last)
}

fn tables(layout: &Layout, len: u64) -> Checked<RepairStats> {
    let mut stats = RepairStats::default();
    let mut ends = [None::<f64>; 2];
    for t in &layout.tracks {
        let audio = t.codec.audio();
        if audio {
            stats.audio_packets += t.packets.len();
        } else if t.codec.video() || t.size[0] > 0 {
            stats.video_packets += t.packets.len();
            stats.video_size.get_or_insert(t.size);
        } else {
            continue;
        }
        if let Some(time) = end(t, len)? {
            let at = &mut ends[usize::from(audio)];
            *at = Some(at.map_or(time, |t| t.max(time)));
        }
    }
    let [video, audio] = ends;
    stats.audio_end_delta_seconds = audio.zip(video).map(|(a, v)| a - v);
    stats.duration_seconds = layout.duration;
    if !layout.duration.is_finite() || layout.duration <= 0. {
        stats.duration_seconds = ends.into_iter().flatten().fold(0., f64::max);
    }
    stats.verified_copies = 1;
    Ok(stats)
}

fn sample_keys(input: &mut Input, t: &Track) -> Checked<usize> {
    let keys = || t.packets.iter().filter(|p| p.key && !p.hidden);
    let count = keys().count();
    if count == 0 {
        return Err("Missing HEVC key pictures in the repaired file".into());
    }
    let mut checked = 0;
    for (i, p) in keys().enumerate() {
        if i != 0 && i != count / 2 && i != count - 1 {
            continue;
        }
        index::active().ok_or(STOP)?;
        let data = t.data(input, p).ok_or("Cannot read HEVC key picture")?;
        let viewer = clips::Viewer::new(t);
        let mut viewer = viewer.ok_or("HEVC decoder unavailable")?;
        if !viewer.intact(&data) {
            return Err("HEVC key picture failed the playback check".into());
        }
        checked += 1;
    }
    Ok(checked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn track(codec: Codec, times: &[f64]) -> Track {
        let mut t = Track::new(codec, "");
        for (i, time) in times.iter().enumerate() {
            let mut packet = Packet::new(i as u64 * 4, 4, *time);
            packet.length = 0.25;
            t.packets.push(packet);
        }
        t
    }

    #[test]
    fn packet_tables_check_bounds_and_allow_reordered_video() {
        let mut layout = Layout::new("MP4");
        let video = track(Codec::Hevc, &[0., 0.5, 0.25]);
        let audio = track(Codec::Aac, &[0., 0.25]);
        layout.tracks = vec![video, audio];
        let stats = tables(&layout, 12).unwrap();
        let mut expected = Expected {
            pcm_audio_bytes: Some(8),
            ..Default::default()
        };
        assert!(expected.check_audio_bytes(&layout).is_ok());
        expected.pcm_audio_bytes = Some(9);
        assert!(expected.check_audio_bytes(&layout).is_err());
        assert_eq!(stats.duration_seconds, 0.75);
        assert_eq!(stats.audio_end_delta_seconds, Some(-0.25));
        assert_eq!(stats.video_packets, 3);
        assert_eq!(stats.audio_packets, 2);
        assert!(tables(&layout, 11).is_err());
    }

    #[test]
    fn missing_packet_or_changed_depth_fails_verification() {
        let mut expected = Expected::default();
        expected.record(&Codec::Hevc);
        expected.record(&Codec::Aac);
        let mut stats = RepairStats {
            bit_depth: Some(10),
            video_packets: 1,
            ..Default::default()
        };
        assert!(expected.validate(&stats, Some(10)).is_err());
        stats.audio_packets = 1;
        assert!(expected.validate(&stats, Some(8)).is_err());
        assert!(expected.validate(&stats, Some(10)).is_ok());
        let summary = stats.summary();
        assert!(summary.contains("pictures untested"));
    }

    #[test]
    fn incomplete_container_is_rejected() {
        let file = NamedTempFile::new().unwrap();
        file.as_file().write_all(b"\x1a\x45\xdf\xa3").unwrap();
        let expected = Expected::default();
        assert!(expected.check(&file, None, None).is_err());
    }
}

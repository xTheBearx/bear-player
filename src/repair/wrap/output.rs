// Keep the selected track's HEVC decision with both Matroska writers.
use super::{
    headers::{Front, shows},
    input::Stretch,
    target::{Target, target},
};
use crate::{
    containers::{self, element},
    demux::{Codec, raw},
    repair::{Job, NOTHING, depth, hevc, matroska, scan::Shape},
};
use std::path::Path;

use depth::verify::Expected;
use std::cell::Cell;
use tempfile::NamedTempFile;

const PRIVATE: usize = 0x63a2;

impl Front {
    fn decision(&self, i: usize, shape: Shape) -> Option<&depth::State> {
        let id = match shape {
            Shape::Flash => 9, // Flash video tags share a single stream.
            Shape::Matroska | Shape::Avi => self.raw.get(i)?.0,
            _ => return None,
        };
        self.inferred.iter().find(|r| r.0 == id).map(|r| &r.1)
    }
}

impl Job<'_> {
    pub(super) fn targets(
        &mut self,
        s: &mut Stretch,
        front: &Front,
        shape: Shape,
    ) -> Result<Vec<Target>, String> {
        let size = s.clips.first().ok_or(NOTHING)?.size;
        let mut targets = vec![];
        let mut order: Vec<usize> = (0..s.layout.tracks.len()).collect();
        order.sort_by_key(|&i| !shows(&s.layout.tracks[i]));
        let mut seen = false;
        for i in order {
            let t = &s.layout.tracks[i];
            let picture = shows(t);
            let skip = if picture { seen } else { !t.codec.audio() };
            if t.packets.is_empty() || skip {
                continue;
            }
            seen |= picture;
            let Some(output) = target(s, i, (front, shape), size) else {
                continue;
            };
            if output.codec == Codec::Hevc {
                self.confirm_depth(&output, front.decision(i, shape))?;
            }
            targets.push(output)
        }
        Ok(targets)
    }

    fn confirm_depth(
        &mut self,
        output: &Target,
        decision: Option<&depth::State>,
    ) -> Result<(), String> {
        if let Some(d) = decision {
            self.depth = d.clone();
        }
        if let Some(record) = element(&output.entry, PRIVATE) {
            let sets = raw::sets(&Codec::Hevc, record);
            if let Some(bits) = hevc::depth(&sets) {
                self.depth.confirm_bits(bits)?;
            }
        }
        Ok(())
    }
}

pub(super) struct Copies {
    main: NamedTempFile,
    expected: Cell<Expected>,
    other: Option<(NamedTempFile, usize, Vec<u8>)>,
}

type Saved = Result<(), String>;

fn writer<'a>(
    file: &'a NamedTempFile,
    web: bool,
    entries: &[Vec<u8>],
) -> Result<matroska::Output<'a>, String> {
    let output = matroska::Output::new(file.as_file(), web, entries);
    output.map_err(|e| e.to_string())
}

impl Copies {
    pub(super) fn new(job: &mut Job) -> Result<Self, String> {
        job.begin_output();
        let main = job.staged(job.out)?;
        let other = match job.depth.other.take() {
            Some((bits, record)) => Some((job.staged(job.out)?, bits, record)),
            None => None,
        };
        Ok(Self {
            main,
            other,
            expected: Cell::new(Expected::default()),
        })
    }

    pub(super) fn note(&self, codec: &Codec) {
        let mut expected = self.expected.get();
        expected.record(codec);
        self.expected.set(expected);
    }

    pub(super) fn writers(
        &self,
        web: bool,
        targets: &[Target],
    ) -> Result<Vec<matroska::Output<'_>>, String> {
        let raw = targets.iter().map(|t| t.entry.clone());
        let mut entries: Vec<_> = raw.collect();
        let mut writers = vec![writer(&self.main, web, &entries)?];
        if let Some((file, _, record)) = &self.other {
            let index = targets.iter().position(|t| t.codec == Codec::Hevc);
            let entry = &mut entries[index.ok_or(NOTHING)?];
            *entry = alternate(entry, record).ok_or(NOTHING)?;
            writers.push(writer(file, web, &entries)?);
        }
        Ok(writers)
    }

    pub(super) fn publish(self, job: &mut Job, out: &Path) -> Saved {
        let other = self.other.map(|(file, bits, _)| (file, bits));
        job.publish(self.main, other, out, self.expected.get())
    }
}

// The packet layout, frame rate and display dimensions are unchanged.
fn alternate(entry: &[u8], record: &[u8]) -> Option<Vec<u8>> {
    element(entry, PRIVATE)?;
    let fields = containers::elements(entry);
    let field = |(id, data)| {
        let bytes = if id == PRIVATE { record } else { data };
        matroska::element(id as u32, &[bytes])
    };
    Some(fields.flat_map(field).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        demux::Track,
        repair::{
            boxes,
            wrap::formats::{Form, record},
        },
    };

    #[test]
    fn depth_belongs_only_to_the_selected_header_and_track() {
        let mut chosen = depth::State::default();
        chosen.other = Some((10, vec![1]));
        let front = Front {
            raw: vec![(7, vec![]), (9, vec![])],
            inferred: vec![(9, chosen), (7, depth::State::default())],
            ..Front::default()
        };
        for shape in [Shape::Matroska, Shape::Avi] {
            assert!(front.decision(0, shape).unwrap().other.is_none());
            assert!(front.decision(1, shape).unwrap().other.is_some());
            assert!(front.decision(2, shape).is_none());
        }
        assert!(front.decision(0, Shape::Flash).unwrap().other.is_some());
        assert!(front.decision(0, Shape::HevcStream).is_none());
        assert!(Front::default().decision(0, Shape::Flash).is_none());
    }

    fn config(text: &str) -> Vec<u8> {
        let data = crate::codec_tests::fixture(text);
        let sets = raw::sets(&Codec::Hevc, &data);
        record(&Codec::Hevc, &sets).unwrap()
    }

    fn track(codec: Codec, private: Vec<u8>) -> Target {
        let mut t = Track::new(codec.clone(), "");
        t.private = private;
        t.fps = 25.;
        t.size = [320, 180];
        t.rate = 48000;
        t.channels = 2;
        Target {
            entry: matroska::entry(&t, &[], None).unwrap(),
            form: Form::Raw,
            codec,
        }
    }

    fn header(file: &NamedTempFile) -> Front {
        let mut input = crate::repair::open(file.path()).unwrap();
        crate::repair::wrap::headers::matroska_front(&mut input, 0).unwrap()
    }

    fn picture_block() -> matroska::Block {
        matroska::Block {
            track: 1,
            time: 0.,
            length: 0.04,
            flags: 128,
            picture: true,
        }
    }
    #[test]
    fn both_copies_keep_their_audio_and_video_dimensions() {
        let low = include_str!("../../../tests/fixtures/ultrafast-8.hevc.b64");
        let ten = include_str!("../../../tests/fixtures/ultrafast-10.hevc.b64");
        let targets = [
            track(Codec::Aac, boxes::aac(3, 2)),
            track(Codec::Hevc, config(low)),
        ];
        let files = Copies {
            main: NamedTempFile::new().unwrap(),
            expected: Cell::default(),
            other: Some((NamedTempFile::new().unwrap(), 10, config(ten))),
        };
        let writers = files.writers(false, &targets).unwrap();
        assert_eq!(writers.len(), 2);
        for mut writer in writers {
            writer.add(picture_block(), &[0; 8]).unwrap();
            writer.finish().unwrap();
        }
        let main = header(&files.main);
        let other = header(&files.other.as_ref().unwrap().0);
        assert_eq!(main.raw[0], other.raw[0]);
        let first = &main.raw[1].1;
        let second = &other.raw[1].1;
        assert_eq!(element(first, 0xe0), element(second, 0xe0));
        assert_eq!(element(first, 0x23e383), element(second, 0x23e383));
        assert_eq!(element(first, PRIVATE).unwrap(), config(low));
        assert_eq!(element(second, PRIVATE).unwrap(), config(ten));
    }
}

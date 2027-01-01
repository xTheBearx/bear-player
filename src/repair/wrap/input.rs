//! Read a recovered range behind its proposed header.
use super::{
    headers::{Front, parse},
    segments::{Clip, cut},
};
use crate::{
    demux::{Input, Layout},
    repair::{Job, scan::Shape},
};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
};
/// Bytes in memory followed by a stretch of a file.
pub(super) struct Joint {
    front: Vec<u8>,
    file: File,
    range: Range<u64>,
    pos: u64,
}
impl Joint {
    pub(super) fn open(path: &Path, front: &[u8], range: Range<u64>) -> Option<Input> {
        let file = File::open(path).ok()?;
        Input::new(Box::new(Self {
            front: front.to_vec(),
            file,
            range,
            pos: 0,
        }))
    }
}
impl Read for Joint {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let first = self.front.len() as u64;
        let n = if self.pos < first {
            (&self.front[self.pos as usize..]).read(out)?
        } else {
            let at = self.range.start + self.pos - first;
            let left = self.range.end.saturating_sub(at).min(out.len() as u64);
            self.file.seek(SeekFrom::Start(at))?;
            self.file.read(&mut out[..left as usize])?
        };
        self.pos += n as u64;
        Ok(n)
    }
}
impl Seek for Joint {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let len = self.front.len() as u64 + self.range.end - self.range.start;
        self.pos = match to {
            SeekFrom::Start(v) => v,
            SeekFrom::End(v) => len.saturating_add_signed(v),
            SeekFrom::Current(v) => self.pos.saturating_add_signed(v),
        };
        Ok(self.pos)
    }
}
/// A stretch that was read, and the pictures and sound to take from it.
pub(super) struct Stretch {
    pub(super) input: Input,
    pub(super) layout: Layout,
    pub(super) clips: Vec<Clip>,
}
impl Job<'_> {
    pub(super) fn stretch(
        &self,
        range: &Range<u64>,
        front: &Front,
        shape: Shape,
    ) -> Option<Stretch> {
        let mut input = Joint::open(self.path, &front.bytes, range.clone())?;
        let layout = parse(&mut input, shape)?;
        let clips = cut(&mut input, &layout, shape, range.end >= self.map.len)?;
        Some(Stretch {
            input,
            layout,
            clips,
        })
    }
}

#[test]
fn joint_seeks_across_the_header_but_stops_at_the_selected_packets() {
    use std::io::Write;
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(b"abPAYLOADcd").unwrap();
    let mut input = Joint {
        front: b"HEAD".to_vec(),
        file,
        range: 2..9,
        pos: 0,
    };
    let mut bytes = Vec::new();
    input.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"HEADPAYLOAD");
    assert_eq!(input.seek(SeekFrom::End(-8)).unwrap(), 3);
    let mut seam = [0; 3];
    input.read_exact(&mut seam).unwrap();
    assert_eq!(&seam, b"DPA");
}

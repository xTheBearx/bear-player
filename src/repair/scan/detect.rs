//! Recognize candidate containers, media packets and metadata during a recovery scan.
use super::*;
impl Scanner {
    fn chain(
        &mut self,
        from: u64,
        shape: Shape,
        size: impl Fn(&[u8]) -> Option<u64>,
    ) -> Option<u64> {
        let (end, n) = self.follow(from, size);
        if n < 3 {
            return None;
        }
        self.hit(from, end, shape, n);
        Some(end)
    }
    /// Look at one place. Returns where to go on if something was found.
    pub(super) fn test(&mut self, b: &[u8], pos: u64) -> Option<u64> {
        match b[0] {
            b'G' => self.transport(b, pos),
            0 if b[1] == 0 && b[2] == 1 => self.program_or_stream(b, pos),
            0 => self.unit(b, pos),

            8 | 9 | 18 => self.flash(b, pos),
            0x1f => {
                let head = cluster(b)? as u64;
                let (end, n) = self.follow(pos + head, element);
                self.hit(pos, end.max(pos + head), Shape::Matroska, n + 2);
                Some(end.max(pos + head))
            }
            0xa3 => {
                element(b)?;
                self.chain(pos, Shape::Matroska, element)
            }
            b'0' | b'1' => {
                chunk(b)?;
                self.chain(pos, Shape::Avi, chunk)
            }
            b'O' => {
                page(b)?;
                self.chain(pos, Shape::Ogg, |b| page(b).map(|n| n as u64))
            }

            _ => self.media(b, pos),
        }
    }
    fn program_or_stream(&mut self, b: &[u8], pos: u64) -> Option<u64> {
        if pack(b).is_some() && b[3] != 0xb9 {
            let size = |b: &[u8]| pack(b).map(|n| n as u64);
            if let Some(end) = self.chain(pos, Shape::Program, size) {
                return Some(end);
            }
        }
        self.prefixed(b, pos)
    }
    fn transport(&mut self, b: &[u8], pos: u64) -> Option<u64> {
        let step = [188, 192, 204].into_iter().find(|&step| {
            (1..5).all(|k| b.get(k * step) == Some(&b'G')) && b[1] & 128 == 0 && b[3] & 0x30 != 0
        })?;
        let size = |b: &[u8]| (b.first() == Some(&b'G') && b[1] & 128 == 0).then_some(step as u64);
        // The packets of recorders have a time in front.
        let early = if step == 192 { pos.min(4) } else { 0 };
        let (end, n) = self.follow(pos, size);
        self.hit(pos - early, end - early, Shape::Transport(step), n);
        Some(end)
    }
    fn flash(&mut self, b: &[u8], pos: u64) -> Option<u64> {
        let n = tag(b)?;

        let back = number(self.walk.get(pos + n - 4, 4)?);
        if back != n - 4 {
            return None;
        }
        let (end, n) = self.follow(pos, tag);
        self.hit(pos, end, Shape::Flash, n + 2);
        Some(end)
    }
    fn media(&mut self, b: &[u8], pos: u64) -> Option<u64> {
        match b[0] {
            b'i' if pos >= 4 && b.starts_with(b"icpf") => {
                let n = number(self.walk.get(pos - 4, 4)?);
                if !(64..1 << 26).contains(&n) {
                    return None;
                }
                self.hit(pos - 4, pos - 4 + n, Shape::ProRes, 1);
                Some(pos - 4 + n)
            }
            0xff if b[1] == 0xd8 && b[2] == 0xff => {
                let limit = self.walk.len.min(pos + (1 << 25));
                let end = super::super::parts::picture(&mut self.walk, pos, limit)?;
                if end - pos < 200 {
                    return None;
                }
                self.hit(pos, end, Shape::Jpeg, 1);
                Some(end)
            }

            0xff | 0x0b => self.audio(b, pos),
            _ => self.metadata(b, pos),
        }
    }
    fn audio(&mut self, b: &[u8], pos: u64) -> Option<u64> {
        let list = if b[0] == 0x0b {
            &[Shape::Dolby][..]
        } else {
            &[Shape::Aac, Shape::Mpa]
        };
        for &shape in list {
            let Some(n) = frame(shape, b) else { continue };
            // Look ahead inside the block before reading elsewhere.
            if b.get(n..n + 8).is_some_and(|b| frame(shape, b).is_none()) {
                continue;
            }
            let size = |b: &[u8]| frame(shape, b).map(|n| n as u64);
            let (end, n) = self.follow(pos, size);
            if n >= 5 {
                self.hit(pos, end, shape, n);
                return Some(end);
            }
        }
        None
    }
    fn movie_index(&mut self, at: u64) -> Option<()> {
        let head = self.walk.peek(at, 16);
        if be(head, 0)? > 16 && matches!(head.get(12..16)?, b"mvhd" | b"cmov" | b"trak") {
            self.map.indexes.push(at)
        }
        Some(())
    }
    fn metadata(&mut self, b: &[u8], pos: u64) -> Option<u64> {
        if let Some(shape) = header_shape(b) {
            self.map.heads.push((shape, pos));
            return None;
        }
        match b[0] {
            b'm' if pos >= 4 && b.starts_with(b"moov") => {
                self.movie_index(pos - 4)?;
                None
            }
            b'c' | b'm' if colour_box(b) => {
                super::super::hdr::record(&mut self.map, &mut self.walk, pos)?;
                None
            }
            b'a' if b.starts_with(b"avcC\x01") => self.record(Codec::Avc, pos),
            b'h' if b.starts_with(b"hvcC\x01") => self.record(Codec::Hevc, pos),
            b'x' if encoder_signature(b) => {
                let text = b.iter().take_while(|v| (32..127).contains(*v));
                let text: String = text.map(|&v| v as char).collect();
                if self.map.notes.len() < 64 && !self.map.notes.contains(&text) {
                    self.map.notes.push(text)
                }
                None
            }
            _ => None,
        }
    }
}

fn encoder_signature(b: &[u8]) -> bool {
    b.starts_with(b"x264 - core ") || b.starts_with(b"x265 (build ")
}
fn header_shape(b: &[u8]) -> Option<Shape> {
    match b {
        [0x1a, 0x45, 0xdf, 0xa3, ..] | [0x16, 0x54, 0xae, 0x6b, ..] => Some(Shape::Matroska),
        [
            b'L',
            b'I',
            b'S',
            b'T',
            _,
            _,
            _,
            _,
            b'h',
            b'd',
            b'r',
            b'l',
            ..,
        ] => Some(Shape::Avi),
        [b'F', b'L', b'V', 1, ..] => Some(Shape::Flash),
        _ => None,
    }
}

#[test]
fn avi_track_headers_require_a_complete_list_type() {
    assert_eq!(header_shape(b"LIST1234hdrl"), Some(Shape::Avi));
    assert_eq!(header_shape(b"LIST1234hdr"), None);
    assert_eq!(header_shape(b"LIST1234movi"), None);
}

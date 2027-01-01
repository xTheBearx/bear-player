//! Encoder signatures and decoder compatibility flags.
use super::*;
fn number(s: &mut &str) -> Option<u32> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    let (a, b) = s.split_at(n);
    *s = b;
    a.parse().ok()
}
fn list<const N: usize>(mut s: &str, between: [&str; N]) -> Option<[u32; N]> {
    let mut out = [0; N];
    for (o, t) in out.iter_mut().zip(between) {
        s = s.trim_start().strip_prefix(t)?.trim_start();
        *o = number(&mut s)?
    }
    Some(out)
}

impl Stream {
    /// Encoders sign their streams.
    pub(super) fn user(&mut self, b: &mut Bits) {
        let rest = &b.data[(b.pos / 8).min(b.data.len())..];
        let end = rest.windows(3).position(|w| w[..2] == [0, 0] && w[2] < 2);
        let text = &rest[..end.unwrap_or(rest.len()).min(255)];
        b.pos += text.len() * 8;
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        let text = String::from_utf8_lossy(&text[..end]).into_owned();

        self.encoder.read_signatures(&text);
        if !text.is_empty() {
            self.text = text
        }
    }

    fn infer_encoder(&mut self) {
        let e = &mut self.encoder;
        let tag = &self.tag;
        if e.xvid.is_none() && e.divx.is_none() && e.lavc.is_none() {
            if [b"XVID", b"XVIX", b"RMP4", b"ZMP4", b"SIPP"].contains(&tag) {
                e.xvid = Some(0)
            } else if tag == b"DIVX" && self.kind == 0 && !self.tools.control {
                e.divx = Some((400, u32::MAX))
            }
        }
        if e.xvid.is_some() {
            e.divx = None
        }
    }
    /// Which peculiarities follow from the versions.
    pub(super) fn find_bugs(&mut self) {
        self.infer_encoder();
        let tag = &self.tag;
        let e = self.encoder;
        let padding = self.bugs.padding;
        let mut n = Bugs {
            padding,
            field_always: tag == b"XVIX",
            clock: tag == b"UMP4",
            ..Bugs::default()
        };
        if let Some((version, build)) = e.divx {
            n.divx(version, build);
            if (version, build) == (501, 20020416) {
                self.padding_score = 1 << 30
            }
        }
        if let Some(build) = e.xvid {
            if build <= 3 {
                self.padding_score = 1 << 30
            }
            n.quarter_chroma |= build <= 1;
            n.edge |= build <= 12;
            n.wide_dc |= build <= 32;
        }
        if let Some(build) = e.lavc {
            n.lavc(build);
        }
        self.bugs = n
    }
}
impl Bugs {
    fn divx(&mut self, version: u32, build: u32) {
        let early = build < 1814 || build == u32::MAX;
        self.quarter_chroma |= version >= 500 && early;
        self.quarter_chroma_2 |= version > 502 && early;
        self.direct_blocks = true;
        self.edge |= version < 500;
        self.half_chroma = true;
    }
    fn lavc(&mut self, build: u32) {
        self.old_quarter |= build < 4653;
        self.direct_blocks |= build < 4655;
        self.edge |= build < 4670;
        self.wide_dc |= build <= 4712;
        self.edge_overlap |= build & 255 >= 100
            && (3621477..3752552).contains(&build)
            && !(3752037..=3752191).contains(&build);
    }
}
impl Encoder {
    fn read_signatures(&mut self, text: &str) {
        let e = self;
        if let Some(mut s) = text.strip_prefix("DivX")
            && let Some(version) = number(&mut s)
            && let Some(mut s) = s.strip_prefix("Build").or(s.strip_prefix("b"))
            && let Some(build) = number(&mut s)
        {
            e.divx = Some((version, build));
            e.packed = s.starts_with('p');
        }

        e.read_lavc(text);
        if let Some([n]) = text.strip_prefix("XviD").and_then(|s| list(s, [""])) {
            e.xvid = Some(n)
        }
    }

    fn read_lavc(&mut self, text: &str) {
        let e = self;
        let versions = |[a, b, c]: [u32; 3]| (a & 255) << 16 | (b & 255) << 8 | c & 255;
        if let Some((_, s)) = text.strip_prefix("FFmpe").and_then(|s| s.split_once('b'))
            && let Some([n]) = list(s, [""])
        {
            e.lavc = Some(n)
        } else if let Some(v) = text.strip_prefix("FFmpeg v")
            && let Some((_, s)) = v.split_once("build:")
            && let Some([n]) = list(s, [""])
        {
            e.lavc = Some(n)
        } else if let Some(v) = text
            .strip_prefix("Lavc")
            .and_then(|s| list(s, ["", ".", "."]))
        {
            e.lavc = Some(versions(v))
        } else if text == "ffmpeg" {
            e.lavc = Some(4600)
        }
    }
}

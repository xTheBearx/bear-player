// A small Matroska writer. It takes packets of any codec with their times,
// which other files would need tables for.
use crate::{
    containers::elements,
    demux::{Codec, Track},
    mpeg4::Flavour,
};
use std::{
    fs::File,
    io::{self, BufWriter, Seek, SeekFrom, Write},
};
pub fn uint(v: u64) -> Vec<u8> {
    let skip = (v.leading_zeros() as usize / 8).min(7);
    v.to_be_bytes()[skip..].to_vec()
}
/// An element with everything in it.
pub fn element(id: u32, parts: &[&[u8]]) -> Vec<u8> {
    let n: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = uint(id as u64);
    let width = (1..8)
        .find(|w| (n as u64) < (1 << (7 * w)) - 1)
        .unwrap_or(8);
    let size = n as u64 | 1 << (7 * width);
    out.extend(&size.to_be_bytes()[8 - width..]);
    for p in parts {
        out.extend(*p)
    }
    out
}
fn number(id: u32, v: usize) -> Vec<u8> {
    element(id, &[&uint(v as u64)])
}
fn float(id: u32, v: f64) -> Vec<u8> {
    element(id, &[&v.to_be_bytes()])
}
/// An element whose length is not known yet.
fn open(id: u32) -> Vec<u8> {
    [&uint(id as u64)[..], &[1], &[255; 7]].concat()
}
/// What stands in front of the tracks. The length of the whole is open.
pub fn start(web: bool, info: &[u8]) -> Vec<u8> {
    let kind: &[u8] = if web { b"webm" } else { b"matroska" };
    let head = [
        number(0x4286, 1),
        number(0x42f7, 1),
        number(0x42f2, 4),
        number(0x42f3, 8),
        element(0x4282, &[kind]),
        number(0x4287, 4),
        number(0x4285, 2),
    ];
    [
        element(0x1a45dfa3, &[&head.concat()]),
        open(0x18538067),
        element(0x1549a966, &[info]),
    ]
    .concat()
}
/// Times count thousandths of a second.
fn info(seconds: f64) -> Vec<u8> {
    [
        number(0x2ad7b1, 1_000_000),
        float(0x4489, seconds * 1000.),
        element(0x4d80, &[b"Bear Player"]),
        element(0x5741, &[b"Bear Player"]),
    ]
    .concat()
}
/// Describe pictures in the way of AVI files.
pub fn bitmap(four: [u8; 4], size: [usize; 2], bits: usize, private: &[u8]) -> Vec<u8> {
    let word = |v: usize| (v as u32).to_le_bytes();
    let mut out = word(40 + private.len()).to_vec();
    out.extend(size.iter().flat_map(|&v| word(v)));
    out.extend([1, 0, bits as u8, 0]);
    out.extend(four);
    out.extend(word(size[0] * size[1] * 3));
    out.extend([0; 16]);
    out.extend(private);
    out
}
/// The description of a track, without its number. `first` is the start of a
/// packet and `raw` the description from an AVI file, if there is one.
pub fn entry(t: &Track, first: &[u8], raw: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut d = Description {
        private: t.private.clone(),
        extra: vec![],
    };
    let id = d.identify(t, first, raw)?;
    let Description { private, mut extra } = d;
    let sound = id.starts_with('A');
    let shape = track_shape(t, sound);
    if !private.is_empty() {
        extra.extend(element(0x63a2, &[&private]))
    }
    if !sound && t.fps > 0. {
        extra.extend(number(0x23e383, (1e9 / t.fps) as usize))
    }
    Some(
        [
            number(0x83, 1 + sound as usize),
            element(0x86, &[id.as_bytes()]),
            shape,
            extra,
        ]
        .concat(),
    )
}

fn track_shape(t: &Track, sound: bool) -> Vec<u8> {
    if sound {
        let mut a = float(0xb5, t.rate as f64);
        a.extend(number(0x9f, t.channels.max(1)));
        if t.bits > 0 {
            a.extend(number(0x6264, t.bits))
        }
        element(0xe1, &[&a])
    } else {
        let [w, h] = t.size;
        element(0xe0, &[&number(0xb0, w), &number(0xba, h)])
    }
}

fn framed_audio(codec: &Codec, first: &[u8]) -> Option<&'static str> {
    if *codec == Codec::Dolby {
        return Some(if first.get(5)? >> 3 > 10 {
            "A_EAC3"
        } else {
            "A_AC3"
        });
    }
    Some(match first.get(1)? >> 1 & 3 {
        1 => "A_MPEG/L3",
        2 => "A_MPEG/L2",
        _ => "A_MPEG/L1",
    })
}
pub(crate) struct Block {
    pub track: usize,
    pub time: f64,
    pub length: f64,
    pub flags: u8,
    pub picture: bool,
}

struct Description {
    private: Vec<u8>,
    extra: Vec<u8>,
}
impl Description {
    fn identify(&mut self, t: &Track, first: &[u8], raw: Option<&[u8]>) -> Option<&'static str> {
        Some(match &t.codec {
            Codec::Avc => "V_MPEG4/ISO/AVC",
            Codec::Hevc => "V_MPEGH/ISO/HEVC",
            Codec::Vp8 => "V_VP8",
            Codec::Vp9 => "V_VP9",
            // Key pictures repeat the settings.
            Codec::Av1 => {
                self.private.clear();
                "V_AV1"
            }
            Codec::Mpeg => {
                self.private.clear();
                // Only MPEG-2 has extensions behind its headers.
                let two = first.windows(4).any(|w| w == [0, 0, 1, 0xb5]);
                if two { "V_MPEG2" } else { "V_MPEG1" }
            }
            Codec::Mpeg4(Flavour::Mpeg4(_)) if raw.is_none() => "V_MPEG4/ISO/ASP",
            Codec::Jpeg => {
                self.private.clear();
                "V_MJPEG"
            }
            _ => return self.fallback(t, first, raw),
        })
    }
    fn fallback(&mut self, t: &Track, first: &[u8], raw: Option<&[u8]>) -> Option<&'static str> {
        let c = &t.codec;
        if !c.video() && !raw.is_some_and(|r| r.len() >= 40 && !c.audio() && t.size[0] > 0) {
            return self.audio(t, first, raw);
        }
        self.private = match raw {
            Some(r) => r.to_vec(),
            None if *c == Codec::Vc1 => bitmap(*b"WVC1", t.size, 24, &t.private),
            None => return None,
        };
        Some("V_MS/VFW/FOURCC")
    }
    fn audio(&mut self, t: &Track, first: &[u8], raw: Option<&[u8]>) -> Option<&'static str> {
        Some(match &t.codec {
            Codec::Aac => "A_AAC",
            Codec::Mpa | Codec::Dolby => {
                self.private.clear();
                framed_audio(&t.codec, first)?
            }
            Codec::Opus => self.opus(t),
            Codec::Vorbis => "A_VORBIS",
            Codec::Flac => {
                self.private = [b"fLaC\x80\0\0\x22", self.private.get(..34)?].concat();
                "A_FLAC"
            }
            Codec::Alac => "A_ALAC",
            Codec::Pcm if matches!(&t.tag[..], "0x0001" | "3") => {
                self.private.clear();
                "A_PCM/INT/LIT"
            }
            Codec::Pcm if t.tag == "DVD PCM" => {
                self.private.clear();
                "A_PCM/INT/BIG"
            }
            _ => {
                self.private = raw?.to_vec();
                "A_MS/ACM"
            }
        })
    }
    fn opus(&mut self, t: &Track) -> &'static str {
        let delay = self
            .private
            .get(10..12)
            .map_or(0, |b| b[0] as usize | (b[1] as usize) << 8);
        self.extra.extend(number(0x56aa, delay * 1_000_000 / 48));
        self.extra.extend(number(0x56bb, 80_000_000));
        if self.private.is_empty() {
            let n = t.channels.clamp(1, 2) as u8;
            self.private = [b"OpusHead\x01", &[n][..], b"\0\0\x80\xbb\0\0\0\0\0"].concat()
        }
        "A_OPUS"
    }
}
/// The list of tracks with their numbers.
pub fn tracks(entries: &[(usize, Vec<u8>)]) -> Vec<u8> {
    let list = entries.iter().map(|(i, e)| {
        // A copied one has another number already.
        let rest = elements(e).filter(|x| !matches!(x.0, 0xd7 | 0x73c5));
        let rest: Vec<u8> = rest.flat_map(|(id, b)| element(id as u32, &[b])).collect();
        element(0xae, &[&number(0xd7, *i), &number(0x73c5, *i), &rest])
    });
    element(0x1654ae6b, &[&list.collect::<Vec<_>>().concat()])
}
pub struct Output<'a> {
    file: BufWriter<&'a File>,
    pos: u64,
    /// Where the segment and its description begin.
    body: u64,
    about: u64,
    /// The open cluster and its time.
    cluster: Vec<u8>,
    clock: i64,
    cues: Vec<u8>,
    end: i64,
}
impl<'a> Output<'a> {
    pub fn new(file: &'a File, web: bool, entries: &[Vec<u8>]) -> io::Result<Self> {
        let info = info(0.);
        let head = start(web, &info);
        let mut o = Self {
            file: BufWriter::with_capacity(1 << 20, file),
            pos: 0,
            // Behind the length, which takes eight bytes.
            body: (head.len() - element(0x1549a966, &[&info]).len()) as u64,
            about: (head.len() - info.len()) as u64,
            cluster: vec![],
            clock: 0,
            cues: vec![],
            end: 0,
        };
        o.put(&head)?;
        let list: Vec<_> = (1..).zip(entries.iter().cloned()).collect();
        o.put(&tracks(&list))?;
        Ok(o)
    }
    fn put(&mut self, b: &[u8]) -> io::Result<()> {
        self.pos += b.len() as u64;
        self.file.write_all(b)
    }
    /// Add a packet in decoding order. `track` counts from zero, `flags` are
    /// those of the block: 128 for a key picture, 8 for a hidden one.
    pub fn add(&mut self, block: Block, data: &[u8]) -> io::Result<()> {
        let Block {
            track,
            time,
            length,
            flags,
            picture,
        } = block;
        let ms = (time * 1000.).round().max(0.) as i64;
        let far = ms - self.clock;
        let split = picture && flags & 128 != 0 && (far > 500 || self.cluster.is_empty());
        if self.cluster.is_empty()
            || split
            || !(-30_000..=5000).contains(&far)
            || self.cluster.len() > 5 << 20
        {
            self.flush()?;
            self.clock = ms;
            self.cluster = number(0xe7, ms as usize);
            if split {
                self.cue(track, ms);
            }
        }
        let [a, b] = ((ms - self.clock) as i16).to_be_bytes();
        let head = [128 | (track + 1) as u8, a, b, flags];
        self.cluster.extend(element(0xa3, &[&head, data]));
        self.end = self.end.max(ms + (length * 1000.) as i64);
        Ok(())
    }
    fn cue(&mut self, track: usize, ms: i64) {
        let place = [
            number(0xf7, track + 1),
            number(0xf1, (self.pos - self.body) as usize),
        ];
        let point = [number(0xb3, ms as usize), element(0xb7, &[&place.concat()])];
        self.cues.extend(element(0xbb, &[&point.concat()]))
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.cluster.is_empty() {
            return Ok(());
        }
        let b = element(0x1f43b675, &[&self.cluster]);
        self.cluster.clear();
        self.put(&b)
    }
    pub fn finish(mut self) -> io::Result<()> {
        self.flush()?;
        if !self.cues.is_empty() {
            let cues = element(0x1c53bb6b, &[&self.cues]);
            self.put(&cues)?
        }
        self.file.flush()?;
        let file = self.file.get_mut();
        file.seek(SeekFrom::Start(self.body - 7))?;
        file.write_all(&(self.pos - self.body).to_be_bytes()[1..])?;
        file.seek(SeekFrom::Start(self.about))?;
        file.write_all(&info(self.end as f64 / 1000.))
    }
}
#[test]
fn files_play_again() {
    let file = tempfile::tempfile().unwrap();
    let mut t = Track::new(Codec::Jpeg, "");
    t.size = [64, 48];
    let list = [entry(&t, &[], None).unwrap()];
    let mut o = Output::new(&file, false, &list).unwrap();
    for i in 0..100u8 {
        let data = vec![i; 1 + i as usize * 3];
        o.add(
            Block {
                track: 0,
                time: i as f64 * 0.04,
                length: 0.04,
                flags: 128,
                picture: true,
            },
            &data,
        )
        .unwrap()
    }
    o.finish().unwrap();
    let mut input = crate::demux::Input::new(Box::new(file)).unwrap();
    let l = crate::demux::mkv::parse(&mut input).unwrap();
    assert!(!l.damaged && (l.duration - 4.).abs() < 0.002);
    let t = &l.tracks[0];
    assert_eq!((t.packets.len(), t.size), (100, [64, 48]));
    assert_eq!((t.packets[99].size, t.packets[50].time), (298, 2.));
    assert_eq!(uint(0), [0]);
    assert_eq!(element(0xec, &[&[0; 127]])[..3], [0xec, 0x40, 127]);
}

#[test]
fn recover_codec_ids_from_the_first_packet_and_reject_short_audio() {
    for (codec, first, expected) in [
        (Codec::Mpeg, &[0, 0, 1, 0xb5][..], "V_MPEG2"),
        (Codec::Mpeg, &[0, 0, 1, 0xb3][..], "V_MPEG1"),
        (Codec::Mpa, &[0xff, 0xfa][..], "A_MPEG/L3"),
        (Codec::Dolby, &[0, 0, 0, 0, 0, 88][..], "A_EAC3"),
    ] {
        let t = Track::new(codec, "");
        let encoded = entry(&t, first, None).unwrap();
        assert!(
            encoded
                .windows(expected.len())
                .any(|s| s == expected.as_bytes())
        );
    }
    for codec in [Codec::Mpa, Codec::Dolby, Codec::Flac] {
        assert!(entry(&Track::new(codec, ""), &[], None).is_none());
    }
}

#[test]
fn missing_opus_configuration_falls_back_to_a_stereo_header() {
    let mut t = Track::new(Codec::Opus, "");
    t.channels = 6;
    let encoded = entry(&t, &[], None).unwrap();
    assert!(encoded.windows(10).any(|s| s == b"OpusHead\x01\x02"));
    for field in [number(0x56aa, 0), number(0x56bb, 80_000_000)] {
        assert!(encoded.windows(field.len()).any(|s| s == field));
    }
}

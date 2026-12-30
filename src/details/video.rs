//! Identify stream profiles and levels from video headers.

use super::*;

/// Name, profile and level of a video stream.
pub(super) fn video(t: &Track, first: &[u8]) -> (String, String) {
    let mut name = t.codec.name().to_string();
    let mut profile = String::new();
    let sets = || {
        let mut sets = raw::sets(&t.codec, &t.private);
        for (_, more) in &t.changes {
            sets.extend(raw::sets(&t.codec, more))
        }
        if sets.is_empty() {
            sets = raw::sets(&t.codec, first)
        }
        sets
    };
    match t.codec {
        Codec::Avc => {
            if let Some(s) = sets().iter().find(|s| s.len() > 3 && s[0] & 31 == 7) {
                let level = match (s[1], s[2] & 16, s[3]) {
                    (66 | 77 | 88, 16, 11) | (_, _, 9) => "1b".into(),
                    (.., n) => trim(n as f64 / 10.),
                };
                let kind = match s[1] {
                    66 if s[2] & 64 != 0 => "Constrained Baseline",
                    66 => "Baseline",
                    77 => "Main",
                    88 => "Extended",
                    100 => "High",
                    110 if s[2] & 16 != 0 => "High 10 Intra",
                    110 => "High 10",
                    122 if s[2] & 16 != 0 => "High 4:2:2 Intra",
                    122 => "High 4:2:2",
                    244 => "High 4:4:4 Predictive",
                    44 => "CAVLC 4:4:4 Intra",
                    118 => "Multiview High",
                    128 => "Stereo High",
                    _ => "Unknown",
                };
                profile = format!("{kind}, level {level}")
            }
        }
        Codec::Hevc => {
            if let Some(s) = sets().iter().find(|s| s.len() > 16 && s[0] >> 1 & 63 == 33) {
                // Without the escapes in front of small bytes.
                let mut b: Vec<u8> = vec![];
                for (i, &v) in s.iter().enumerate() {
                    if v != 3 || i < 2 || s[i - 2..i] != [0, 0] {
                        b.push(v)
                    }
                }
                let kind = match b[3] & 31 {
                    1 => "Main",
                    2 => "Main 10",
                    3 => "Main Still Picture",
                    4 => "Range Extensions",
                    5 => "High Throughput",
                    6 => "Multiview",
                    7 => "Scalable",
                    9 | 11 => "Screen Content",
                    _ => "Unknown",
                };
                let tier = if b[3] & 32 != 0 { ", High tier" } else { "" };
                let level = trim(*b.get(14).unwrap_or(&0) as f64 / 30.);
                profile = format!("{kind}, level {level}{tier}")
            }
        }
        Codec::Vvc => {
            // The profile follows when a flag before it says so.
            let list = sets();
            let set = list
                .iter()
                .find(|s| s.len() > 6 && s[1] >> 3 == 15 && s[3] & 1 == 1);
            if let Some(s) = set {
                let kind = match s[4] >> 1 {
                    1 => "Main 10",
                    2 => "Main 12",
                    17 => "Multilayer Main 10",
                    33 => "Main 10 4:4:4",
                    34 => "Main 12 4:4:4",
                    49 => "Multilayer Main 10 4:4:4",
                    65 => "Main 10 Still Picture",
                    97 => "Main 10 4:4:4 Still Picture",
                    _ => "Unknown",
                };
                let tier = if s[4] & 1 != 0 { ", High tier" } else { "" };
                let level = format!("{}.{}", s[5] >> 4, (s[5] & 15) / 3);
                profile = format!("{kind}, level {level}{tier}")
            }
        }
        Codec::Vp9 => {
            if let Some(v) = first.first() {
                profile = format!("Profile {}", v >> 5 & 1 | v >> 3 & 2)
            }
        }
        Codec::Av1 => {
            let list = [&t.private[..], first];
            let header = list.iter().find_map(|b| {
                let i = b.iter().take(8).position(|v| v >> 3 & 15 == 1)?;
                b.get(i + 1 + usize::from(b[i] & 2 != 0))
            });
            if let Some(v) = header {
                let kind = ["Main", "High", "Professional"].get((v >> 5) as usize);
                profile = kind.unwrap_or(&"").to_string()
            }
        }
        Codec::Mpeg => {
            let list = [&t.private[..], first];
            let find = |code: [u8; 4], more: u8| {
                list.iter().find_map(|b| {
                    let i = b.windows(5).position(|w| {
                        w[..4] == code && w[4] >> 4 == more || w[..4] == code && more == 16
                    })?;
                    b.get(i + 4..i + 6)
                })
            };
            if let Some(b) = find([0, 0, 1, 0xb5], 1) {
                name = "MPEG-2 video".into();
                let v = b[0] << 4 | b[1] >> 4;
                let level = match v & 15 {
                    4 | 2 => "High",
                    6 => "High 1440",
                    8 | 5 => "Main",
                    10 => "Low",
                    _ => "unknown",
                };
                let kind = match v >> 4 {
                    8..=15 => "4:2:2",
                    1 => "High",
                    2 => "Spatially Scalable",
                    3 => "SNR Scalable",
                    4 => "Main",
                    5 => "Simple",
                    _ => "Unknown",
                };
                profile = format!("{kind} profile at {level} level")
            } else if find([0, 0, 1, 0xb3], 16).is_some() {
                name = "MPEG-1 video".into()
            }
        }
        Codec::Vc1 => {
            let at = t.private.windows(4).position(|w| w == [0, 0, 1, 15]);
            if let Some(v) = at.and_then(|i| t.private.get(i + 4)) {
                profile = format!("Advanced, level {}", v >> 3 & 7)
            } else if let Some(v) = t.private.first() {
                name = "Windows Media Video 9 (VC-1)".into();
                profile = if v >> 6 == 0 { "Simple" } else { "Main" }.into()
            }
        }
        Codec::Mpeg4(_) => {
            if let Some(s) = part_2(t, &[first.to_vec()]) {
                profile = s.profile_name()
            }
        }
        Codec::Prores => {
            let kind = match &t.private[..] {
                b"apco" => " 422 Proxy",
                b"apcs" => " 422 LT",
                b"apcn" => " 422",
                b"apch" => " 422 HQ",
                b"ap4h" => " 4444",
                b"ap4x" => " 4444 XQ",
                _ => "",
            };
            name += kind;
            if let Some(f) = prores::header(first) {
                profile = match f.interlaced {
                    0 => "Progressive",
                    1 => "Interlaced, upper field first",
                    _ => "Interlaced, lower field first",
                }
                .into();
                if f.alpha > 0 {
                    profile += ", with alpha"
                }
            }
        }
        Codec::Dnx => {
            if let Some(h) = vc3::header(first) {
                name = vc3::name(h.id).into();
                profile = format!("VC-3, compression ID {}", h.id)
            }
        }
        Codec::Dv => {
            if let Some(s) = dv::system(first, None) {
                name = s.name().into();
                profile = if s.fifty { "625/50" } else { "525/60" }.into();
                if dv::wide(first) {
                    profile += ", 16:9"
                }
            }
        }
        Codec::Raw(four) if four != [0; 4] => {
            name = format!("Uncompressed {}", String::from_utf8_lossy(&four).trim())
        }
        Codec::Raw(_) => name = "Uncompressed RGB".into(),
        _ => (),
    }
    (name, profile)
}

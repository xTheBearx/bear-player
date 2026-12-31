//! Identify stream profiles and levels from video headers.

use super::*;

/// Name, profile and level of a video stream.
pub(super) fn video(t: &Track, first: &[u8]) -> (String, String) {
    let mut name = t.codec.name().to_string();
    let profile = match t.codec {
        Codec::Avc => avc(&sets(t, first)),
        Codec::Hevc => hevc(&sets(t, first)),
        Codec::Vvc => vvc(&sets(t, first)),
        Codec::Vp9 => first
            .first()
            .map(|v| format!("Profile {}", v >> 5 & 1 | v >> 3 & 2))
            .unwrap_or_default(),
        Codec::Av1 => av1(t, first),
        Codec::Mpeg => mpeg(t, first, &mut name),
        Codec::Vc1 => vc1(t, &mut name),
        Codec::Mpeg4(_) => part_2(t, &[first.to_vec()])
            .map(|s| s.profile_name())
            .unwrap_or_default(),
        _ => camera(t, first, &mut name),
    };
    (name, profile)
}

fn sets(t: &Track, first: &[u8]) -> Vec<Vec<u8>> {
    let mut sets = raw::sets(&t.codec, &t.private);
    for (_, more) in &t.changes {
        sets.extend(raw::sets(&t.codec, more))
    }
    if sets.is_empty() {
        sets = raw::sets(&t.codec, first)
    }
    sets
}

fn avc_profile(s: &[u8]) -> &'static str {
    match s[1] {
        66 if s[2] & 64 != 0 => "Constrained Baseline",
        66 => "Baseline",
        77 => "Main",
        88 => "Extended",
        100 => "High",
        110 if s[2] & 16 != 0 => "High 10 Intra",
        110 => "High 10",
        122 if s[2] & 16 != 0 => "High 4:2:2 Intra",
        122 => "High 4:2:2",
        _ => avc_extension(s[1]),
    }
}
fn avc_extension(id: u8) -> &'static str {
    match id {
        244 => "High 4:4:4 Predictive",
        44 => "CAVLC 4:4:4 Intra",
        118 => "Multiview High",
        128 => "Stereo High",
        _ => "Unknown",
    }
}
fn avc(sets: &[Vec<u8>]) -> String {
    if let Some(s) = sets.iter().find(|s| s.len() > 3 && s[0] & 31 == 7) {
        let level = match (s[1], s[2] & 16, s[3]) {
            (66 | 77 | 88, 16, 11) | (_, _, 9) => "1b".into(),
            (.., n) => trim(n as f64 / 10.),
        };
        let kind = avc_profile(s);
        format!("{kind}, level {level}")
    } else {
        String::new()
    }
}

fn hevc_profile(s: &[u8]) -> &'static str {
    match s[3] & 31 {
        1 => "Main",
        2 => "Main 10",
        3 => "Main Still Picture",
        4 => "Range Extensions",
        5 => "High Throughput",
        6 => "Multiview",
        7 => "Scalable",
        9 | 11 => "Screen Content",
        _ => "Unknown",
    }
}
fn hevc(sets: &[Vec<u8>]) -> String {
    if let Some(s) = sets.iter().find(|s| s.len() > 16 && s[0] >> 1 & 63 == 33) {
        // Without the escapes in front of small bytes.
        let mut b: Vec<u8> = vec![];
        for (i, &v) in s.iter().enumerate() {
            if v != 3 || i < 2 || s[i - 2..i] != [0, 0] {
                b.push(v)
            }
        }
        let kind = hevc_profile(&b);
        let tier = if b[3] & 32 != 0 { ", High tier" } else { "" };
        let level = trim(*b.get(14).unwrap_or(&0) as f64 / 30.);
        format!("{kind}, level {level}{tier}")
    } else {
        String::new()
    }
}

fn vvc_profile(s: &[u8]) -> &'static str {
    match s[4] >> 1 {
        1 => "Main 10",
        2 => "Main 12",
        17 => "Multilayer Main 10",
        33 => "Main 10 4:4:4",
        34 => "Main 12 4:4:4",
        49 => "Multilayer Main 10 4:4:4",
        65 => "Main 10 Still Picture",
        97 => "Main 10 4:4:4 Still Picture",
        _ => "Unknown",
    }
}
fn vvc(sets: &[Vec<u8>]) -> String {
    // The profile follows when a flag before it says so.
    let set = sets
        .iter()
        .find(|s| s.len() > 6 && s[1] >> 3 == 15 && s[3] & 1 == 1);
    if let Some(s) = set {
        let kind = vvc_profile(s);
        let tier = if s[4] & 1 != 0 { ", High tier" } else { "" };
        let level = format!("{}.{}", s[5] >> 4, (s[5] & 15) / 3);
        format!("{kind}, level {level}{tier}")
    } else {
        String::new()
    }
}

fn av1(t: &Track, first: &[u8]) -> String {
    let list = [&t.private[..], first];
    let header = list.iter().find_map(|b| {
        let i = b.iter().take(8).position(|v| v >> 3 & 15 == 1)?;
        b.get(i + 1 + usize::from(b[i] & 2 != 0))
    });
    if let Some(v) = header {
        let kind = ["Main", "High", "Professional"].get((v >> 5) as usize);
        kind.unwrap_or(&"").to_string()
    } else {
        String::new()
    }
}

fn mpeg_level(v: u8) -> &'static str {
    match v & 15 {
        4 | 2 => "High",
        6 => "High 1440",
        8 | 5 => "Main",
        10 => "Low",
        _ => "unknown",
    }
}
fn mpeg(t: &Track, first: &[u8], name: &mut String) -> String {
    let list = [&t.private[..], first];
    let find = |code: [u8; 4], more: u8| {
        list.iter().find_map(|b| {
            let i = b
                .windows(5)
                .position(|w| w[..4] == code && (more == 16 || w[4] >> 4 == more))?;
            b.get(i + 4..i + 6)
        })
    };
    if let Some(b) = find([0, 0, 1, 0xb5], 1) {
        *name = "MPEG-2 video".into();
        let v = b[0] << 4 | b[1] >> 4;
        let level = mpeg_level(v);
        let kind = match v >> 4 {
            8..=15 => "4:2:2",
            1 => "High",
            2 => "Spatially Scalable",
            3 => "SNR Scalable",
            4 => "Main",
            5 => "Simple",
            _ => "Unknown",
        };
        return format!("{kind} profile at {level} level");
    } else if find([0, 0, 1, 0xb3], 16).is_some() {
        *name = "MPEG-1 video".into()
    }
    String::new()
}

fn vc1(t: &Track, name: &mut String) -> String {
    let at = t.private.windows(4).position(|w| w == [0, 0, 1, 15]);
    if let Some(v) = at.and_then(|i| t.private.get(i + 4)) {
        format!("Advanced, level {}", v >> 3 & 7)
    } else if let Some(v) = t.private.first() {
        *name = "Windows Media Video 9 (VC-1)".into();
        if v >> 6 == 0 { "Simple" } else { "Main" }.into()
    } else {
        String::new()
    }
}

fn prores_kind(private: &[u8]) -> &'static str {
    match private {
        b"apco" => " 422 Proxy",
        b"apcs" => " 422 LT",
        b"apcn" => " 422",
        b"apch" => " 422 HQ",
        b"ap4h" => " 4444",
        b"ap4x" => " 4444 XQ",
        _ => "",
    }
}
fn prores_profile(t: &Track, first: &[u8], name: &mut String) -> String {
    let kind = prores_kind(&t.private);
    *name += kind;
    if let Some(f) = prores::header(first) {
        let mut profile: String = match f.interlaced {
            0 => "Progressive",
            1 => "Interlaced, upper field first",
            _ => "Interlaced, lower field first",
        }
        .into();
        if f.alpha > 0 {
            profile += ", with alpha"
        }
        profile
    } else {
        String::new()
    }
}

fn camera(t: &Track, first: &[u8], name: &mut String) -> String {
    let mut profile = String::new();
    match t.codec {
        Codec::Prores => return prores_profile(t, first, name),
        Codec::Dnx => {
            if let Some(h) = vc3::header(first) {
                *name = vc3::name(h.id).into();
                profile = format!("VC-3, compression ID {}", h.id)
            }
        }
        Codec::Dv => {
            if let Some(s) = dv::system(first, None) {
                *name = s.name().into();
                profile = if s.fifty { "625/50" } else { "525/60" }.into();
                if dv::wide(first) {
                    profile += ", 16:9"
                }
            }
        }
        Codec::Raw(four) if four != [0; 4] => {
            *name = format!("Uncompressed {}", String::from_utf8_lossy(&four).trim())
        }
        Codec::Raw(_) => *name = "Uncompressed RGB".into(),
        _ => (),
    }
    profile
}

#[test]
fn video_profile_uses_configuration_before_first_picture() {
    let mut t = Track::new(Codec::Avc, "");
    let packet = [0, 0, 1, 0x67, 66, 64, 31];
    assert_eq!(video(&t, &packet).1, "Constrained Baseline, level 3.1");
    t.private = vec![0, 0, 1, 0x67, 77, 16, 11];
    assert_eq!(video(&t, &packet).1, "Main, level 1b");
    assert_eq!(video(&Track::new(Codec::Avc, ""), &[0, 0, 1, 0x67]).1, "");
}

#[test]
fn profiles_keep_constraint_bits_and_tier() {
    assert_eq!(
        avc(&[vec![7, 66, 80, 11]]),
        "Constrained Baseline, level 1b"
    );
    assert_eq!(avc(&[vec![7, 110, 16, 30]]), "High 10 Intra, level 3");
    assert_eq!(
        avc(&[vec![7, 244, 0, 40]]),
        "High 4:4:4 Predictive, level 4"
    );
    let mut s = vec![0; 17];
    s[0] = 66;
    s[3] = 34;
    s[14] = 120;
    assert_eq!(hevc(&[s]), "Main 10, level 4, High tier");
    assert_eq!(
        vvc(&[vec![0, 120, 0, 1, 3, 0x46, 0]]),
        "Main 10, level 4.2, High tier"
    );
}

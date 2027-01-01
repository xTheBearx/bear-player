//! Embedded RGB profiles and camera exposure data for still photographs.
use super::Media;
use heifer::Metadata;
use moxcms::{ColorProfile, Layout, TransformOptions};
use std::sync::Arc;

const MAX: usize = 4 * 1024 * 1024;

pub(super) fn apply(m: &mut Media, bytes: &[u8]) {
    if m.frames.len() != 1 || m.photo.is_none() || m.is_streaming() {
        return;
    }
    let meta = if let Some(data) = bytes.strip_prefix(&[255, 216]) {
        jpeg(data)
    } else {
        heifer::read_metadata(bytes).unwrap_or_else(|_| Metadata::new())
    };
    describe(m, &meta);
    if let Some(icc) = meta.icc_profile {
        if convert(m, &icc).is_some() {
            m.photos.info.push("ICC converted to sRGB".into());
            return;
        }
        m.photos.info.push("Unsupported ICC profile".into());
    }
    if let Some(label) = hdr(m, bytes) {
        m.photos.info.push(label.into());
    }
}

fn describe(m: &mut Media, meta: &Metadata) {
    let Some(exif) = meta.exif_fields() else {
        return;
    };
    let fields = [
        ("Camera", exif.make()),
        ("Model", exif.model()),
        ("Captured", exif.date_time()),
    ];
    for (key, value) in fields {
        let Some(value) = value else {
            continue;
        };
        let clean = value.chars().filter(|c| !c.is_control());
        let text: String = clean.take(48).collect();
        if !text.is_empty() {
            m.photos.info.push(format!("{key}  {text}"));
        }
    }
    if let Some(s) = meta.exif.as_deref().and_then(exposure) {
        m.photos.info.push(s);
    }
}

fn transfer(bytes: &[u8]) -> Option<usize> {
    use heifer_isobmff::boxes::{ColorInfo, Property};
    let file = heifer::HeifFile::parse(bytes).ok()?;
    let mut props = file.item_properties(file.primary_id).ok()?;
    props.find_map(|p| match p {
        Property::Color(ColorInfo::Nclx {
            primaries: 9,
            transfer,
            ..
        }) => Some(usize::from(*transfer)),
        _ => None,
    })
}

/// The desktop and PNG export can use the original high-depth samples.
/// Only the ordinary RGB8 view uses the same SDR mapping as HDR video.
fn hdr(m: &mut Media, bytes: &[u8]) -> Option<&'static str> {
    let photo = m.photo.as_ref()?;
    if photo.depth <= 8 || bytes.get(4..8)? != b"ftyp" {
        return None;
    }
    let transfer = transfer(bytes)?;
    let label = match transfer {
        16 => "BT.2020 PQ",
        18 => "BT.2020 HLG",
        _ => return None,
    };
    let rgb = m.frames.first_mut()?;
    if photo.rgba16.len() != m.w * m.h * 4 {
        return None;
    }
    tone_map(&photo.rgba16, rgb, transfer)?;
    Some(label)
}

fn tone_map(deep: &[u16], rgb: &mut [u8], transfer: usize) -> Option<()> {
    use crate::color::{Chroma, Signal};
    const GROUP: usize = 32768;
    let signal = Signal {
        full: true,
        primaries: 9,
        transfer,
        matrix: 9,
    };
    let mut planes = Vec::with_capacity(GROUP * 6);
    let output = rgb.chunks_mut(3 * GROUP);
    for (rgba, out) in deep.chunks(4 * GROUP).zip(output) {
        crate::index::active()?;
        planes.clear();
        // The planar RGB reader expects green, blue, then red.
        for c in [1, 2, 0] {
            for p in rgba.as_chunks::<4>().0 {
                planes.extend(p[c].to_le_bytes());
            }
        }
        let n = rgba.len() / 4;
        let display = signal.convert(&planes, (n, 1), 16, Chroma::Rgb)?;
        out.copy_from_slice(&display);
    }
    Some(())
}

fn jpeg(mut data: &[u8]) -> Metadata {
    let mut meta = Metadata::new();
    let mut parts = Vec::new();
    let mut total = 0;
    while let [255, tag, a, b, rest @ ..] = data {
        if matches!(*tag, 217 | 218) {
            break;
        }
        let len = u16::from_be_bytes([*a, *b]) as usize;
        if len < 2 || len - 2 > rest.len() {
            break;
        }
        let (body, tail) = rest.split_at(len - 2);
        data = tail;
        if *tag == 225
            && let Some(exif) = body.strip_prefix(b"Exif\0\0")
        {
            meta.exif = Some(exif.to_vec());
        }
        if let Some(part) = profile_part(*tag, body) {
            total += part.2.len();
            if total > MAX || parts.len() == 255 {
                return meta;
            }
            parts.push(part);
        }
    }
    meta.icc_profile = profile(parts);
    meta
}

type Part<'a> = (u8, u8, &'a [u8]);

fn profile_part(tag: u8, body: &[u8]) -> Option<Part<'_>> {
    if tag != 226 {
        return None;
    }
    let [n, count, block @ ..] = body.strip_prefix(b"ICC_PROFILE\0")? else {
        return None;
    };
    Some((*n, *count, block))
}

fn profile(mut parts: Vec<Part<'_>>) -> Option<Vec<u8>> {
    parts.sort_unstable_by_key(|v| v.0);
    let count = parts.len();
    let complete = parts
        .iter()
        .enumerate()
        .all(|(i, &(n, c, _))| n as usize == i + 1 && c as usize == count);
    if parts.is_empty() || !complete {
        return None;
    }
    Some(parts.iter().flat_map(|v| v.2.iter().copied()).collect())
}

fn convert(m: &mut Media, icc: &[u8]) -> Option<()> {
    (icc.len() <= MAX).then_some(())?;
    let profile = ColorProfile::new_from_slice(icc).ok()?;
    let srgb = ColorProfile::new_srgb();
    let opt = TransformOptions::default();
    let rgb = m.frames.first_mut()?;
    let deep = &mut m.photo.as_mut()?.rgba16;
    if deep.is_empty() {
        let f = profile
            .create_transform_8bit(Layout::Rgb, &srgb, Layout::Rgb, opt)
            .ok()?;
        let mut row = vec![0; 3 * m.w];
        for line in rgb.chunks_exact_mut(row.len()) {
            f.transform(line, &mut row).ok()?;
            line.copy_from_slice(&row);
        }
    } else {
        let f = profile
            .create_transform_16bit(Layout::Rgba, &srgb, Layout::Rgba, opt)
            .ok()?;
        let mut row = vec![0; 4 * m.w];
        for line in Arc::make_mut(deep).chunks_exact_mut(row.len()) {
            f.transform(line, &mut row).ok()?;
            line.copy_from_slice(&row);
        }
        reduce(rgb, deep);
    }
    Some(())
}

fn reduce(rgb: &mut [u8], deep: &[u16]) {
    let pixels = rgb.as_chunks_mut::<3>().0.iter_mut();
    for (pixel, words) in pixels.zip(deep.as_chunks::<4>().0) {
        for (dst, &sample) in pixel.iter_mut().zip(words) {
            *dst = ((sample as u32 + 128) / 257) as u8;
        }
    }
}

struct Tiff<'a>(&'a [u8], bool);

impl Tiff<'_> {
    fn short(&self, pos: usize) -> Option<u16> {
        let b = *self.0.get(pos..)?.first_chunk()?;
        Some(if self.1 {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    }

    fn long(&self, pos: usize) -> Option<usize> {
        let b = *self.0.get(pos..)?.first_chunk()?;
        let v = if self.1 {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        };
        Some(v as usize)
    }

    fn field(&self, pos: usize, tag: u16, kind: u16) -> Option<usize> {
        let count = self.short(pos)? as usize;
        let start = pos.checked_add(2)?;
        self.0.get(start..)?.get(..count * 12)?;
        (0..count)
            .map(|i| start + 12 * i)
            .find(|&at| {
                self.short(at) == Some(tag)
                    && self.short(at + 2) == Some(kind)
                    && self.long(at + 4) == Some(1)
            })
            .map(|entry| entry + 8)
    }

    fn fraction(&self, pos: usize, tag: u16) -> Option<f64> {
        let offset = self.long(self.field(pos, tag, 5)?)?;
        let numerator = self.long(offset)?;
        let denominator = self.long(offset + 4)?;
        let valid = denominator > 0 && numerator > 0;
        valid.then_some(numerator as f64 / denominator as f64)
    }
}

fn exposure(data: &[u8]) -> Option<String> {
    let t = Tiff(data, data.starts_with(b"MM"));
    let root = t.long(4)?;
    let dir = t.long(t.field(root, 0x8769, 4)?)?;
    let mut terms = Vec::new();
    if let Some(s) = t.fraction(dir, 0x829a) {
        terms.push(if s < 0.5 {
            format!("1/{:.0} s", s.recip())
        } else {
            format!("{s:.2} s")
        });
    }
    if let Some(f) = t.fraction(dir, 0x829d) {
        terms.push(format!("f/{f:.1}"));
    }
    if let Some(at) = t.field(dir, 0x8827, 3) {
        terms.push(format!("ISO {}", t.short(at)?));
    }
    (!terms.is_empty()).then(|| terms.join(" · "))
}

#[test]
fn jpeg_profiles_are_ordered_and_missing_parts_ignored() {
    let mut data = vec![];
    for n in [2, 1] {
        data.extend_from_slice(b"\xff\xe2\0\x11ICC_PROFILE\0");
        data.extend_from_slice(&[n, 2, n]);
    }
    assert_eq!(jpeg(&data).icc_profile, Some(vec![1, 2]));
    assert!(jpeg(&data[19..]).icc_profile.is_none());
}

#[test]
fn p3_conversion_uses_native_precision_and_preserves_opacity() {
    let mut m = Media {
        w: 1,
        h: 1,
        frames: vec![vec![128, 32, 64]],
        photo: Some(super::Photo {
            depth: 16,
            rgba16: Arc::from([32768, 8192, 16384, 12000]),
            alpha: vec![47],
        }),
        ..Media::default()
    };
    let icc = ColorProfile::new_display_p3().encode().unwrap();
    convert(&mut m, &icc).unwrap();
    assert_ne!(m.frames[0], vec![128, 32, 64]);
    assert_eq!(m.photo.unwrap().rgba16[3], 12000);
}

#[test]
fn numeric_exif_fields_obey_offsets_and_byte_order() {
    let mut b = vec![0; 90];
    for (at, n) in [
        (4, 8u32),
        (8, 1),
        (10, 0x48769),
        (14, 1),
        (18, 24),
        (24, 3),
        (26, 0x5829a),
        (30, 1),
        (34, 64),
        (38, 0x5829d),
        (42, 1),
        (46, 72),
        (50, 0x38827),
        (54, 1),
        (58, 400),
        (64, 1),
        (68, 125),
        (72, 28),
        (76, 10),
    ] {
        b[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }
    assert_eq!(exposure(&b).unwrap(), "1/125 s · f/2.8 · ISO 400");
    assert_eq!(exposure(&b[..20]), None);
}

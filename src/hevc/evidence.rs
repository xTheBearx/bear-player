// Check a proposed HEVC reconstruction against decoded picture hash SEI.
use super::{Canvas, Decoder, Media, filter, probe::Plan, unescape};
use crate::{index, picture_digest};

/// A payload type or length can have any number of 255-byte extensions.
fn number(data: &mut &[u8]) -> Option<usize> {
    let mut value = 0usize;
    loop {
        let (&n, rest) = data.split_first()?;
        *data = rest;
        value = value.checked_add(n as usize)?;
        if n != 255 {
            return Some(value);
        }
    }
}

/// H.265 decoded picture hash. Only use unambiguous, complete messages.
fn digest(mut data: &[u8]) -> Option<(u8, &[u8])> {
    let mut found = None;
    while data != [0x80] {
        let kind = number(&mut data)?;
        let len = number(&mut data)?;
        let (body, rest) = data.split_at_checked(len)?;
        data = rest;
        if kind != 132 {
            continue;
        }
        let (&method, bytes) = body.split_first()?;
        let size = [16, 2, 4].get(method as usize)?;
        if bytes.len() != size * 3 || found.is_some() {
            return None;
        }
        found = Some((method, bytes));
    }
    found
}

/// Do what the direct decoder does up to display conversion and cropping.
/// A partially decoded or concealed frame cannot establish bit depth.
fn picture(plan: &Plan, key: &[u8]) -> Option<Canvas> {
    let mut decoder = Decoder::default();
    let mut media = Media::default();
    for nal in plan.sets() {
        decoder.nal(&mut media, &nal)?;
    }
    decoder.nal(&mut media, key)?;
    if decoder.damaged || decoder.slices != [1, 1] {
        return None;
    }
    let mut frame = decoder.current.take()?;
    if frame.broken || frame.pic.slice.all().contains(&Canvas::NONE) {
        return None;
    }
    filter::apply(&frame.s, &frame.p, &mut frame.pic, &mut Vec::new());
    Some(frame.pic)
}

// x265 can restart the two chroma CRCs at every CTU row. Require
// either three full planes or a full luma plane and both final rows.
fn compare(plan: &Plan, frame: &Canvas, message: (u8, &[u8])) -> Option<bool> {
    let (method, expected) = message;
    let planes = expected.chunks_exact(expected.len() / 3);
    let mut full = true;
    let mut last_row = method == 1;
    for (i, (p, bytes)) in frame.planes.iter().zip(planes).enumerate() {
        index::active()?;
        let pixels = p.data.all();
        let sum = |d| picture_digest::sum(method, d, p.stride, plan.depth);
        full &= sum(pixels) == bytes;
        if i == 0 && !full {
            return Some(false);
        }
        if i > 0 && last_row {
            let height = 1 << (plan.ctb - 1);
            let first = (p.h - 1) / height * height * p.stride;
            last_row = sum(&pixels[first..]) == bytes;
        }
    }
    Some(full || last_row)
}

/// Compare all three coded planes at native precision. A mismatch can
/// also mean a corrupt recording or other missing decoder parameters.
pub(crate) fn verify(plan: &Plan, key: &[u8], sei: &[u8]) -> Option<bool> {
    let ty = key.first()? >> 1;
    if !(16..=21).contains(&ty) || !(1..=7).contains(key.get(1)?) {
        return None;
    }
    if *sei.first()? != 40 << 1 || sei.get(1)? != key.get(1)? {
        return None;
    }
    let mut data = Vec::new();
    let end = sei.iter().rposition(|&v| v != 0)?;
    unescape(sei.get(2..=end)?, &mut data);
    let message = digest(&data)?;
    index::active()?;
    let frame = picture(plan, key)?;
    compare(plan, &frame, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec_tests::fixture;
    use crate::hevc::units;

    // First suffix SEI with x265 hash=1, 2 and 3 on the six-frame
    // ultrafast fixtures. The coded picture is 192 lines before cropping.
    const CLIPS: [&str; 2] = [
        include_str!("../../tests/fixtures/ultrafast-8.hevc.b64"),
        include_str!("../../tests/fixtures/ultrafast-10.hevc.b64"),
    ];
    const MESSAGES: [[&str; 3]; 2] = [
        [
            concat!(
                "UAGEMQBc1+80YfdVi6ArZEtFUbKVrRhc6lh8",
                "xpdYnwYdnKDrIJWfwHiLbythC5LpVqaSCgSA"
            ),
            "UAGEBwFkONb6YxSA",
            "UAGEDQIAd6zWABf9CAAf5M+A",
        ],
        [
            concat!(
                "UAGEMQDF6bme/puyJ+6KuJJYnZBlwMgtGHti",
                "Hof5JhGEujQDzn8B8mVbONnViun0sqlt4yqA"
            ),
            "UAGEBwEQ1/WopTmA",
            "UAGEDQIA5NQ8AC/FLAA282yA",
        ],
    ];

    fn first(text: &str, depth: usize) -> (Plan, Vec<u8>) {
        let data = fixture(text);
        let key = units(&data).find(|n| n.first() == Some(&40)).unwrap();
        let plan = Plan {
            size: [320, 192],
            crop: [0, 12],
            depth,
            ctb: 5,
            min: 4,
            sao: false,
            hiding: false,
            qdepth: Some(0),
            sync: depth == 10,
            ..Plan::default()
        };
        (plan, key.to_vec())
    }

    #[test]
    fn x265_suffix_checks_the_original_samples() {
        for (i, text) in CLIPS.into_iter().enumerate() {
            let (mut plan, key) = first(text, 8 + i * 2);
            for sei in MESSAGES[i].map(fixture) {
                assert_eq!(verify(&plan, &key, &sei), Some(true));
            }
            plan.depth = 18 - plan.depth;
            let sei = fixture(MESSAGES[i][0]);
            assert_eq!(verify(&plan, &key, &sei), Some(false));
        }
    }

    #[test]
    fn incomplete_or_inapplicable_evidence_is_ignored() {
        let (plan, key) = first(CLIPS[0], 8);
        let mut sei = fixture(MESSAGES[0][1]);
        assert_eq!(verify(&plan, &key[..key.len() / 2], &sei), None);
        assert_eq!(verify(&plan, &key, &sei[..7]), None);
        sei[4] = 3;
        assert_eq!(verify(&plan, &key, &sei), None);
        sei[4] = 1;
        sei[0] = 78;
        assert_eq!(verify(&plan, &key, &sei), None);
    }

    #[test]
    fn full_plane_crcs_and_x265_chroma_crcs_cannot_be_mixed() {
        let (plan, key) = first(CLIPS[0], 8);
        let mut sei = fixture(MESSAGES[0][1]);
        sei[7..9].copy_from_slice(&[0x53, 0x28]);
        assert_eq!(verify(&plan, &key, &sei), Some(false));
        sei[9..11].copy_from_slice(&[0x9a, 0xbe]);
        assert_eq!(verify(&plan, &key, &sei), Some(true));
        sei[5] ^= 1;
        assert_eq!(verify(&plan, &key, &sei), Some(false));
    }
}

//! Locate sound between self-contained JPEG or ProRes pictures.
use super::*;

pub(super) fn pieces(
    input: &mut Input,
    codec: Option<&Codec>,
    samples: &[Sample],
    ranges: &[Range<u64>],
) -> Vec<Range<u64>> {
    if codec.is_some() {
        return samples.iter().flat_map(|s| s.between.clone()).collect();
    }
    let mut out = vec![];
    for range in ranges.iter().take(4) {
        scan(input, range, &mut out);
        if index::active().is_none() {
            break;
        }
    }
    out
}

fn picture_end(input: &mut Input, pos: u64, end: u64) -> Option<u64> {
    let b = input.peek(pos, 16);
    if b.starts_with(&[255, 216, 255]) {
        return parts::picture(input, pos, end);
    }
    if b.get(4..8) != Some(b"icpf") {
        return None;
    }
    let bytes = number(&b[..4]);
    let next = pos.checked_add(bytes)?;
    (bytes >= 8 && next <= end).then_some(next)
}

fn marker(b: &[u8]) -> bool {
    b.starts_with(&[255, 216, 255]) || b.get(4..8) == Some(b"icpf")
}

fn scan(input: &mut Input, range: &Range<u64>, out: &mut Vec<Range<u64>>) {
    let mut pos = range.start;
    let mut from = None;
    let end = range.end.min(range.start.saturating_add(64 << 20));
    while pos < end && out.len() < 200 {
        if let Some(next) = picture_end(input, pos, range.end) {
            if let Some(start) = from.replace(next)
                && pos > start
            {
                out.push(start..pos)
            }
            pos = next;
        } else if let Some(candidate) = input.find(pos + 1, end, 16, marker) {
            pos = candidate;
        } else {
            break;
        }
    }
    if from.is_none() {
        out.push(range.clone())
    }
}

#[test]
fn invalid_movie_lengths_cannot_stall_or_skip_the_next_picture() {
    for bad in [0u32, 7, u32::MAX] {
        let mut bytes = bad.to_be_bytes().to_vec();
        bytes.extend_from_slice(b"icpf");
        bytes.extend_from_slice(b"\0\0\0\x08icpf1234\0\0\0\x08icpf");
        bytes.extend_from_slice(&[0; 16]);
        let mut input = Input::new(Box::new(std::io::Cursor::new(bytes))).unwrap();
        assert_eq!(picture_end(&mut input, 0, 44), None);
        let mut out = vec![];
        scan(&mut input, &(0..44), &mut out);
        assert_eq!(out, vec![16..20]);
    }
}

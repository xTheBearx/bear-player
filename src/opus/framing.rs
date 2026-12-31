//! RFC 6716 section 3.2. Delimit all frames before indexing audio bytes.

pub(super) type Frames<'a> = (u8, Vec<&'a [u8]>, usize);

fn length(b: &mut &[u8]) -> Option<usize> {
    let (&first, rest) = b.split_first()?;
    *b = rest;
    if first < 252 {
        return Some(first as usize);
    }
    let (&extra, rest) = b.split_first()?;
    *b = rest;
    Some(first as usize + 4 * extra as usize)
}

pub(super) fn frame_size(toc: u8) -> usize {
    if toc >= 128 {
        120 << (toc >> 3 & 3)
    } else if toc >= 96 {
        480 << ((toc >> 3) & 1)
    } else {
        [480, 960, 1920, 2880][(toc >> 3 & 3) as usize]
    }
}

fn padding(data: &mut &[u8]) -> Option<usize> {
    let mut n = 0;
    loop {
        let (&p, tail) = data.split_first()?;
        *data = tail;
        n += p.min(254) as usize;
        if p != 255 {
            return Some(n);
        }
    }
}

struct Layout {
    count: usize,
    vbr: bool,
    pad: usize,
}

impl Layout {
    fn read(toc: u8, data: &mut &[u8]) -> Option<Self> {
        let mut pad = 0;
        let (count, vbr) = match toc & 3 {
            0 => (1, false),
            1 => (2, false),
            2 => (2, true),
            _ => {
                let (&control, tail) = data.split_first()?;
                *data = tail;
                if control & 64 != 0 {
                    pad = padding(data)?;
                }
                ((control & 63) as usize, control & 128 != 0)
            }
        };
        if count == 0 || count * frame_size(toc) > 5760 {
            return None;
        }
        Some(Self { count, vbr, pad })
    }

    // Appendix B. All but the final stream carry one extra length
    // after the ordinary frame lengths and before the payload.
    fn lengths(&self, data: &mut &[u8], delimited: bool) -> Option<Vec<usize>> {
        let mut lengths = vec![];
        if self.vbr {
            for _ in 1..self.count {
                lengths.push(length(data)?);
            }
        }
        let last = if delimited {
            length(data)?
        } else {
            let payload = data.len().checked_sub(self.pad)?;
            if self.vbr {
                payload.checked_sub(lengths.iter().sum())?
            } else {
                if !payload.is_multiple_of(self.count) {
                    return None;
                }
                payload / self.count
            }
        };
        lengths.resize(self.count, last);
        Some(lengths)
    }
}

fn frames(packet: &[u8], delimited: bool) -> Option<(Frames<'_>, &[u8])> {
    let (&toc, mut b) = packet.split_first()?;
    if packet.len() > 8 * 65536 {
        return None;
    }
    let layout = Layout::read(toc, &mut b)?;
    let mut out = vec![];
    for n in layout.lengths(&mut b, delimited)? {
        if n > 1275 {
            return None;
        }
        let (frame, tail) = b.split_at_checked(n)?;
        b = tail;
        out.push(frame)
    }
    let rest = b.get(layout.pad..)?;
    if packet.len() - rest.len() > 65536 {
        return None;
    }
    Some(((toc & !3, out, layout.count * frame_size(toc)), rest))
}

pub(super) fn streams(mut buf: &[u8], count: usize) -> Option<Vec<Frames<'_>>> {
    let mut packets = Vec::with_capacity(count);
    let mut duration = None;
    for i in 0..count {
        let (packet, rest) = frames(buf, i + 1 < count)?;
        if duration.replace(packet.2).is_some_and(|n| n != packet.2) {
            return None;
        }
        packets.push(packet);
        buf = rest;
    }
    buf.is_empty().then_some(packets)
}

#[test]
fn packet_framing() {
    use super::duration;
    for (data, expected) in [
        (&[8, 1, 2][..], vec![2]),
        (&[9, 1, 2][..], vec![1, 1]),
        (&[10, 1, 1, 2, 3][..], vec![1, 2]),
        (&[11, 0xc2, 1, 1, 1, 2, 3, 0][..], vec![1, 2]),
    ] {
        let ((_, v, n), _) = frames(data, false).unwrap();
        assert_eq!(n, 960 * expected.len());
        assert_eq!(v.iter().map(|p| p.len()).collect::<Vec<_>>(), expected);
    }
    for invalid in [
        &[][..],
        &[11, 0],
        &[11, 7],
        &[9, 1],
        &[10, 252],
        &[11, 65, 255],
    ] {
        assert!(frames(invalid, false).is_none());
    }
    // Discontinuous transmission leaves frames empty.
    assert_eq!(frames(&[8], false).unwrap().0, (8, vec![&[][..]], 960));
    assert_eq!(duration(&[11, 3]), Some(2880));
    assert_eq!(duration(&[11, 0]), None);
}
#[test]
fn multistream_framing() {
    // Explicit last frame lengths, with padding only in the first stream.
    for first in [
        &[8, 2, 9, 9][..],
        &[1, 1, 9, 9],
        &[2, 1, 2, 9, 9, 9],
        &[3, 194, 1, 1, 2, 9, 9, 9, 0],
    ] {
        let bytes = [first, &[8, 7]].concat();
        let packets = streams(&bytes, 2).unwrap();
        assert!(packets[0].1.iter().flat_map(|s| s.iter()).all(|&b| b == 9));
        assert_eq!(packets[1].1[0], &[7]);
    }
    let mut long = vec![8, 252, 1];
    long.extend([1; 256]);
    long.extend([8, 7]);
    assert_eq!(streams(&long, 2).unwrap()[0].1[0].len(), 256);
    assert!(streams(&[8, 1, 9, 0, 7], 2).is_none());
    assert!(streams(&[8, 4, 9, 8, 7], 2).is_none());
}

#[test]
fn extended_padding_ends_exactly_before_the_following_stream() {
    let mut packet = vec![11, 65, 255, 1, 1, 42];
    packet.extend([0; 255]);
    packet.extend([8, 21]);
    let (first, rest) = frames(&packet, true).unwrap();
    assert_eq!(first.1, [&[42_u8][..]]);
    assert_eq!(rest, [8, 21]);
    assert!(frames(&packet[..packet.len() - 3], true).is_none());
}

#[test]
fn per_frame_and_total_duration_limits_are_inclusive() {
    assert!(frames(&[0; 1276], false).is_some());
    assert!(frames(&[0; 1277], false).is_none());
    assert_eq!(frames(&[11, 6], false).unwrap().0.2, 5760);
    assert!(frames(&[11, 7], false).is_none());
}

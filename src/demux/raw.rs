// Streams without a container: byte streams with start codes, and IVF.
use super::*;
/// Look for parameter sets that only H.265 has near the start.
pub fn is_hevc(b: &[u8]) -> bool {
    b.windows(5)
        .take(1 << 16)
        .any(|x| x[0..3] == [0, 0, 1] && matches!(x[3], 64 | 66 | 68) && x[4] == 1)
}
/// Look for the headers of MPEG-4 Part 2.
pub fn is_part_2(b: &[u8]) -> bool {
    let codes = || {
        let codes = b.windows(4).take(1 << 16).filter(|w| w[..3] == [0, 0, 1]);
        codes.map(|w| w[3])
    };
    codes().next() != Some(0xb3)
        && codes().any(|c| c == 0xb6)
        && codes().any(|c| matches!(c, 0x20..=0x2f))
}
/// Look for a sequence parameter set of H.266 near the start.
pub fn is_vvc(b: &[u8]) -> bool {
    b.windows(5)
        .take(1 << 16)
        .any(|x| x == [0, 0, 1, 0, 15 << 3 | 1])
}
/// Parameter sets of a configuration record or byte stream.
pub fn sets(codec: &Codec, b: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![];
    if b.starts_with(&[0, 0, 1]) || b.starts_with(&[0, 0, 0, 1]) {
        out.extend(
            crate::hevc::units(b)
                .filter(|u| !u.is_empty())
                .map(<[u8]>::to_vec),
        );
        return out;
    }
    if *codec == Codec::Vvc {
        let list = crate::vvc::record(b).map_or(vec![], |r| r.1);
        return list.into_iter().map(<[u8]>::to_vec).collect();
    }

    let _ = record(codec, b, &mut out);
    out
}
fn record(codec: &Codec, b: &[u8], out: &mut Vec<Vec<u8>>) -> Option<()> {
    let mut list = |mut s: &[u8], count: usize| -> Option<usize> {
        let whole = s.len();
        for _ in 0..count {
            let n = number(s.get(..2)?) as usize;
            out.push(s.get(2..2 + n)?.to_vec());
            s = &s[2 + n..]
        }
        Some(whole - s.len())
    };
    if *codec == Codec::Avc {
        let n = list(b.get(6..)?, *b.get(5)? as usize & 31)?;
        list(b.get(7 + n..)?, *b.get(6 + n)? as usize)?;
    } else {
        let mut at = 23;
        for _ in 0..*b.get(22)? {
            let count = number(b.get(at + 1..at + 3)?) as usize;
            at += 3 + list(b.get(at + 3..)?, count)?
        }
    }
    Some(())
}
/// H.263 has start codes of its own.
fn h263(input: &mut Input) -> Option<Layout> {
    let codec = Codec::Mpeg4(Flavour::H263([0; 4]));
    let start = |b: &[u8]| b.starts_with(&[0, 0]) && b.get(2).is_some_and(|v| v & 0xfc == 0x80);
    let first = input.find(0, input.len, 3, start)?;
    let mut t = Track::new(codec, "");
    let mut places = vec![first];
    while let Some(p) = input.find(places[places.len() - 1] + 3, input.len, 3, start) {
        if places.len() >= COUNT {
            return None;
        }
        places.push(p)
    }
    places.push(input.len);
    let mut scan = crate::mpeg4::Scan::new(Flavour::H263([0; 4]), &[]);
    scan.read(input.peek(first, 1 << 12))?;
    t.size = scan.stream.size;
    t.fps = Some(scan.fps()).filter(|&f| f > 0.).unwrap_or(25.);
    for (i, w) in places.windows(2).enumerate() {
        let size = usize::try_from(w[1] - w[0]).ok()?;
        t.packets.push(Packet::new(w[0], size, i as f64 / t.fps))
    }
    frames::order(input, &mut t)?;
    let mut layout = Layout::new("Elementary stream");
    layout.tracks.push(t);
    Some(layout)
}
pub fn elementary(input: &mut Input, head: &[u8]) -> Option<Layout> {
    if head.len() > 3 && head[..2] == [0, 0] && head[2] & 0xfc == 0x80 {
        return h263(input);
    }
    let start = input.find(0, 1 << 20, 4, |b| b.starts_with(&[0, 0, 1]))?;
    let b = input.peek(start, 1 << 16);

    let codec = identify(start, b)?;
    // Other files may contain the pattern by chance.
    if start >= 8
        && head.iter().any(|&v| v != 0)
        && !head.starts_with(&[0, 0])
        && codec != Codec::Mpeg
    {
        return None;
    }
    stream(input, codec)
}

fn identify(start: u64, b: &[u8]) -> Option<Codec> {
    let codec = if b.get(3) == Some(&0xb3) {
        Codec::Mpeg
    } else if is_part_2(b) {
        Codec::Mpeg4(Flavour::Mpeg4([0; 4]))
    } else if is_hevc(b) {
        Codec::Hevc
    } else if is_vvc(b) {
        Codec::Vvc
    } else if start < 8
        || b.windows(4)
            .any(|w| w[..3] == [0, 0, 1] && w[3] & 0x9f == 7)
    {
        Codec::Avc
    } else {
        return None;
    };

    Some(codec)
}
/// Pictures of a stream with start codes.
pub fn stream(input: &mut Input, codec: Codec) -> Option<Layout> {
    let mut layout = Layout::new("Elementary stream");
    let mut t = Track::new(codec, "");
    let framer = frames::Framer::new(&t.codec)?;

    let gaps = read_stream(input, framer, &mut t)?;
    spread(&mut layout, &mut t, &gaps, input.len);
    if !t.packets.iter().any(|p| p.key) {
        t.packets.first_mut()?.key = true
    }
    layout.tracks.push(t);
    Some(layout)
}

fn read_stream(
    input: &mut Input,
    mut framer: frames::Framer,
    t: &mut Track,
) -> Option<Vec<Range<u64>>> {
    let mut pos = 0;
    let mut gap = false;
    let mut gaps: Vec<Range<u64>> = vec![];
    while pos < input.len {
        index::active()?;
        let block = input.peek(pos, 1 << 16);
        if block.is_empty() {
            break;
        }
        let empty = block.len() > 4096 && block.iter().all(|&b| b == 0);
        if gap && !empty {
            framer.mark(f64::NAN, true)
        }
        let n = block.len() as u64;
        widen(&mut gaps, gap, empty, pos..pos + n);
        gap = empty;
        framer.push(block)?;
        pos += n
    }
    framer.finish(t, 25.)?;

    Some(gaps)
}
/// AV1 without a container has neither times nor an index.
pub fn obu(input: &mut Input) -> Option<Layout> {
    let n = input.len.min(256 << 20) as usize;
    let data = input.get(0, n)?;
    let units = crate::av1::units(data)?;
    let mut layout = Layout::new("AV1 stream");
    let mut t = Track::new(Codec::Av1, "");
    let end = units.last()?.end;
    for (i, r) in units.into_iter().enumerate() {
        let mut p = Packet::new(r.start as u64, r.len(), i as f64 / 25.);
        p.key = crate::av1::key(&data[r]).unwrap_or(false);
        t.packets.push(p)
    }
    layout.damaged = end < n;
    t.fps = 25.;
    layout.tracks.push(t);
    Some(layout)
}
fn widen(gaps: &mut Vec<Range<u64>>, before: bool, empty: bool, block: Range<u64>) {
    match gaps.last_mut() {
        Some(g) if before && empty => g.end = block.end,
        _ if empty => gaps.push(block),
        _ => (),
    }
}
/// Without a clock the length of a gap follows from the average data rate.
fn spread(layout: &mut Layout, t: &mut Track, gaps: &[Range<u64>], len: u64) {
    let empty: u64 = gaps.iter().map(|g| g.end - g.start).sum();
    let last = t.packets.iter().map(|p| p.time + p.length as f64);
    let time = last.fold(0., f64::max);
    if empty == 0 || time <= 0. {
        return;
    }
    let pace = time / (len - empty).max(1) as f64;
    layout.origin = Some(0.);
    layout.duration = len as f64 * pace;
    let mut k = 0;
    let mut shift = 0.;
    for p in &mut t.packets {
        while let Some(g) = gaps.get(k)
            && g.start < p.pos + p.size as u64
        {
            shift += (g.end - g.start) as f64 * pace;
            k += 1
        }
        p.time += shift
    }
}
/// Sound frames with parts missing between them.
pub fn sound(input: &mut Input) -> Option<Layout> {
    let start = input.find(0, input.len, 1, |b| b[0] != 0)?;
    let head = input.peek(start, 1 << 16).to_vec();
    let weigh = |codec: &Codec| {
        let mut t = Track::new(codec.clone(), "");
        let mut s = frames::Splitter::new(codec, false);
        let _ = s.push(&head);
        let _ = s.finish(&mut t);
        t.packets.iter().map(|p| p.size as usize).sum::<usize>()
    };
    let list = [Codec::Mpa, Codec::Aac, Codec::Dolby, Codec::Dts].map(|c| (weigh(&c), c));
    let (n, codec) = list.into_iter().max_by_key(|c| c.0)?;
    if n * 2 < head.len() {
        return None;
    }
    let whole = 0..input.len;
    let (mut t, gaps) = split(input, codec, whole, false)?;
    let mut layout = Layout::new("Sound stream");
    spread(&mut layout, &mut t, &gaps, input.len);
    layout.tracks.push(t);
    Some(layout)
}

fn push(splitter: &mut frames::Splitter, block: &[u8], reverse: bool) -> Option<()> {
    if reverse {
        let block: Vec<u8> = block
            .chunks(2)
            .flat_map(|w| w.iter().rev())
            .copied()
            .collect();
        splitter.push(&block)
    } else {
        splitter.push(block)
    }
}
fn timed(t: &mut Track, offset: u64) {
    let mut time = 0.;
    for p in &mut t.packets {
        p.pos += offset;
        p.time = time;
        time += p.length as f64
    }
}

fn block_size(pos: u64, end: u64, words: bool) -> u64 {
    // Missing parts begin at round positions.
    let step = if words { 4096 } else { 4096 - pos % 4096 };

    (end - pos).min(step)
}
/// The frames in a part of a file and its empty parts. `words`: as samples,
/// whose frames may have padding between them.
fn split(
    input: &mut Input,
    codec: Codec,
    part: Range<u64>,
    words: bool,
) -> Option<(Track, Vec<Range<u64>>)> {
    let mut t = Track::new(codec, "");
    let mut splitter = frames::Splitter::new(&t.codec, false);
    let (mut pos, mut gap, mut gaps) = (part.start, false, vec![]);
    while pos < part.end {
        index::active()?;

        let n = block_size(pos, part.end, words);
        let block = input.peek(pos, n as usize);
        if block.is_empty() {
            break;
        }
        let empty = !words && block.iter().all(|&b| b == 0);
        if gap && !empty {
            splitter.mark(f64::NAN, true)
        }
        widen(&mut gaps, gap, empty, pos..pos + n);
        gap = empty;
        push(&mut splitter, block, words && t.codec == Codec::Dolby)?;
        pos += n
    }
    splitter.finish(&mut t)?;
    timed(&mut t, part.start);
    Some((t, gaps))
}
/// DTS in a file of its own or in the chunks of DTS-HD, and any sound for a
/// digital output in a WAVE file.
pub fn digital(input: &mut Input, head: &[u8], named: bool) -> Option<Layout> {
    if let Some(h) = input.hidden() {
        let end = h.pos + h.len;
        let (mut t, gaps) = split(input, h.codec, h.pos..end, h.pace.is_some())?;
        let mut layout = Layout::new("WAVE");
        match h.pace {
            Some(pace) => place(&mut t, h.pos, pace),
            None => spread(&mut layout, &mut t, &gaps, end),
        }
        layout.tracks.push(t);
        return Some(layout);
    }

    let (mut part, name) = dts_part(input, head, named)?;
    let whole = part.end;
    part.end = part.end.min(input.len);
    let end = part.end;
    let (mut t, gaps) = split(input, Codec::Dts, part, false)?;
    let mut layout = Layout::new(name);
    spread(&mut layout, &mut t, &gaps, end);
    if whole > end {
        layout.truncated(end, whole)
    }
    layout.tracks.push(t);
    Some(layout)
}

fn dts_part(input: &mut Input, head: &[u8], named: bool) -> Option<(Range<u64>, &'static str)> {
    let mut part = 0..input.len;
    let mut name = "DTS stream";
    if head.starts_with(b"DTSHDHDR") {
        name = "DTS-HD";
        let mut pos = 0;
        while let Some(h) = input.get(pos, 16) {
            let n = number(&h[8..]);
            part.start = pos + 16;
            if h.starts_with(b"STRMDATA") {
                part.end = part.start.saturating_add(n);
                break;
            }
            pos = part.start.checked_add(n)?
        }
    } else {
        let first = head.iter().position(|&v| v != 0)?;
        let near = |b: &[u8]| crate::dts::sync(b).is_some();
        if !near(&head[first..]) && !(named && input.find(0, 1 << 20, 64, near).is_some()) {
            return None;
        }
    }

    Some((part, name))
}
/// Sound in the place of samples has their time, even after missing parts.
fn place(t: &mut Track, start: u64, pace: f64) {
    let mut steps: Vec<f64> = t
        .packets
        .windows(2)
        .map(|w| (w[1].pos - w[0].pos) as f64 / pace / w[0].length as f64)
        .collect();
    steps.sort_by(f64::total_cmp);
    if !(0.99..1.01).contains(steps.get(steps.len() / 2).unwrap_or(&0.)) {
        return;
    }
    let mut last = 0.;
    for p in &mut t.packets {
        p.time = (p.pos - start) as f64 / pace;
        p.broken |= p.time > last + 0.1;
        last = p.time + p.length as f64
    }
}

fn ivf_header(head: &[u8]) -> Option<(Track, f64, f64)> {
    let codec = match &head[8..12] {
        b"VP80" => Codec::Vp8,
        b"VP90" => Codec::Vp9,
        b"AV01" => Codec::Av1,
        _ => return None,
    };
    let mut t = Track::new(codec, String::from_utf8_lossy(&head[8..12]));
    let word = |i: usize| crate::binary::le(head, i);
    t.size = [
        crate::binary::short(head, 12)?,
        crate::binary::short(head, 14)?,
    ];
    let (rate, scale) = (word(16)? as f64, word(20)? as f64);
    if rate <= 0. || scale <= 0. {
        return None;
    }

    Some((t, rate, scale))
}
fn ivf_fps(t: &mut Track, rate: f64, scale: f64) {
    let steps: Vec<f64> = t
        .packets
        .windows(2)
        .map(|w| w[1].time - w[0].time)
        .collect();
    let step = steps
        .iter()
        .copied()
        .filter(|&s| s > 0.)
        .fold(f64::MAX, f64::min);
    t.fps = if step < 100. { 1. / step } else { rate / scale };
}
pub fn ivf(input: &mut Input) -> Option<Layout> {
    let head = input.get(0, 32)?.to_vec();
    let mut layout = Layout::new("IVF");
    let (mut t, rate, scale) = ivf_header(&head)?;
    let mut pos = u64::from(crate::binary::short(&head, 6)? as u16).max(32);
    while let Some(h) = input.get(pos, 12) {
        index::active()?;
        let n = crate::binary::le(h, 0)?;
        let time = u64::from_le_bytes(h[4..12].try_into().ok()?);
        if n > 256 << 20 || t.packets.len() >= COUNT {
            layout.damaged = true;
            break;
        }
        let mut p = Packet::new(pos + 12, n, time as f64 * scale / rate);
        p.length = (scale / rate) as f32;
        if n > 0 {
            t.packets.push(p)
        }
        pos += 12 + n as u64
    }
    if pos > input.len {
        layout.truncated(input.len, pos)
    }
    ivf_fps(&mut t, rate, scale);
    // Equal time stamps belong to layers and hidden pictures.
    frames::order(input, &mut t)?;
    layout.tracks.push(t);
    Some(layout)
}

#[test]
fn missing_blocks_extend_only_contiguous_holes() {
    let mut gaps = vec![];
    widen(&mut gaps, false, true, 0..4);
    widen(&mut gaps, true, true, 4..7);
    widen(&mut gaps, true, false, 7..8);
    widen(&mut gaps, false, true, 8..12);
    assert_eq!(gaps, [0..7, 8..12]);
}

#[test]
fn truncated_avc_record_keeps_the_completed_parameter_set() {
    let data = [1, 0, 0, 0, 0, 2, 0, 2, 0x67, 0x55, 0, 4, 0x68];
    assert_eq!(sets(&Codec::Avc, &data), [vec![0x67, 0x55]]);
}

//! Exercise incremental Matroska reading using tiny, hand-built EBML elements.
use super::*;

fn input(data: Vec<u8>) -> Input {
    Input::new(Box::new(std::io::Cursor::new(data))).unwrap()
}

fn node(id: u32, data: &[u8]) -> Vec<u8> {
    assert!(data.len() < 127);
    let mut bytes = id
        .to_be_bytes()
        .into_iter()
        .skip_while(|&b| b == 0)
        .collect::<Vec<_>>();
    bytes.push(0x80 | data.len() as u8);
    bytes.extend_from_slice(data);
    bytes
}

fn track(codec: &[u8]) -> Vec<u8> {
    let entry = [node(0xd7, &[1]), node(0x86, codec)].concat();
    node(0x1654ae6b, &node(0xae, &entry))
}

fn cluster(data: &[u8]) -> Vec<u8> {
    node(CLUSTER as u32, data)
}

fn frame(first: u8) -> Vec<u8> {
    node(0xa3, &[0x81, 0, 0, 128, first])
}

fn next(reader: &mut Reader, input: &mut Input) {
    let pos = reader.place();
    assert_eq!(reader.step(input), Some(true));
    assert!(reader.place() > pos);
}

#[test]
fn grouped_lacing_preserves_offsets_timestamps_flags_and_final_padding() {
    let blocks = [
        node(0xa1, &[0x81, 0xff, 0xfe, 12, 1, 11, 22, 33, 44]),
        node(0xfb, &[1]),
        node(0x9b, &[40]),
        node(0x75a2, &10_000_000_i32.to_be_bytes()),
    ]
    .concat();
    let contents = [node(0xe7, &[102]), node(0xa0, &blocks)].concat();
    let bytes = [track(b"V_VP8"), cluster(&contents)].concat();
    let at = bytes
        .windows(4)
        .position(|w| w == [11, 22, 33, 44])
        .unwrap() as u64;
    let mut input = input(bytes);
    let layout = parse(&mut input).unwrap();
    let packets = &layout.tracks[0].packets;
    assert_eq!(packets.len(), 2);
    let (a, b) = (packets[0], packets[1]);
    assert_eq!(a.range(), at..at + 2);
    assert_eq!(b.range(), at + 2..at + 4);
    assert_eq!((a.first, b.first), (11, 33));
    assert!(a.hidden && b.hidden && !a.key && !b.key);
    assert_eq!(a.time, 0.1);
    assert!(b.time.is_nan());
    assert!((a.length - 0.04).abs() < 1e-6);
    assert!((b.length - 0.03).abs() < 1e-6);
}

#[test]
fn unknown_cluster_releases_the_next_header_and_keeps_earlier_packets() {
    let tracks = track(b"V_VP8");
    let mut first = cluster(&frame(1));
    first[4] = 0xff;
    let boundary = (tracks.len() + first.len()) as u64;
    let second = cluster(&[node(0xe7, &[250]), frame(2)].concat());
    let mut input = input([tracks, first, second].concat());
    let mut reader = Reader::new(&input);
    next(&mut reader, &mut input);
    next(&mut reader, &mut input);
    assert_eq!(reader.place(), boundary);
    let first = reader.layout(&mut input).unwrap();
    next(&mut reader, &mut input);
    assert_eq!(reader.last(), 0.25);
    assert_eq!(reader.place(), input.len);
    assert_eq!(reader.step(&mut input), Some(false));
    assert_eq!(first.tracks[0].packets.len(), 1);
    assert_eq!(reader.layout.tracks[0].packets.len(), 2);
    assert!(!reader.damaged());
}

#[test]
fn gaps_mark_only_the_first_recovered_packet() {
    let tail = cluster(&[node(0xe7, &[250]), frame(2), frame(3)].concat());
    let data = [track(b"V_VP8"), cluster(&frame(1)), vec![0; 9], tail].concat();
    let layout = parse(&mut input(data)).unwrap();
    let packets = &layout.tracks[0].packets;
    assert!(layout.damaged);
    assert_eq!(
        packets.iter().map(|p| p.broken).collect::<Vec<_>>(),
        [false, true, false]
    );
}

#[test]
fn short_segment_skips_truncated_payload_without_inventing_a_packet() {
    let tail = cluster(&[frame(1), frame(2)].concat());
    let mut file = node(SEGMENT as u32, &[track(b"V_VP8"), tail].concat());
    let expected = file.len() as u64;
    file.pop();
    let layout = parse(&mut input(file)).unwrap();
    assert!(layout.damaged);
    assert_eq!(layout.expected, expected);
    assert_eq!(layout.tracks[0].packets.len(), 1);
    assert_eq!(layout.tracks[0].packets[0].first, 1);
}

#[test]
fn invalid_lace_skips_the_block_and_packet_limit_fails_the_walk() {
    let bad = node(0xa3, &[0x81, 0, 0, 4, 1, 11, 22, 33]);
    let data = [track(b"V_VP8"), cluster(&bad), cluster(&frame(8))].concat();
    let mut input = input(data);
    let mut reader = Reader::new(&input);
    next(&mut reader, &mut input);
    next(&mut reader, &mut input);
    assert!(reader.damaged());
    assert!(reader.layout.tracks[0].packets.is_empty());
    reader.total = COUNT;
    assert_eq!(reader.step(&mut input), None);
    assert!(reader.layout.tracks[0].packets.is_empty());
}

#[test]
fn subtitle_budget_allows_an_exact_fit_and_skips_the_next_cue() {
    let body = [frame(b'a'), frame(b'b')].concat();
    let mut input = input([track(b"S_TEXT/UTF8"), cluster(&body)].concat());
    let mut reader = Reader::new(&input);
    reader.budget = 1;
    next(&mut reader, &mut input);
    next(&mut reader, &mut input);
    assert_eq!(reader.budget, 0);
    assert_eq!(reader.layout.tracks[0].cues, vec![(0., 2., "a".into())]);
}

fn cues(offset: u8) -> Vec<u8> {
    let place = [node(0xf7, &[1]), node(0xf1, &[offset])].concat();
    let point = [node(0xb3, &[0x03, 0xe8]), node(0xb7, &place)].concat();
    node(0x1c53bb6b, &node(0xbb, &point))
}

#[test]
fn seeking_uses_segment_relative_offsets_and_starts_at_the_last_eligible_cue() {
    let info = node(0x1549a966, &node(0x4489, &2000_f32.to_be_bytes()));
    let tracks = track(b"V_VP8");
    let first = cluster(&frame(1));
    let second = cluster(&[node(0xe7, &[3, 232]), frame(2)].concat());
    let offset = info.len() + tracks.len() + cues(0).len() + first.len();
    let body = [info, tracks, cues(offset as u8), first, second].concat();
    let mut input = input(node(SEGMENT as u32, &body));
    let head = Head::read(&mut input).unwrap();
    assert_eq!(head.end(), 2.);
    let (early, inside) = head.from(&mut input, 0.999).unwrap();
    assert!(!inside);
    assert_eq!(early.place(), head.first().place());
    let (mut later, inside) = head.from(&mut input, 1.).unwrap();
    assert!(inside);
    assert_eq!(later.place(), 5 + offset as u64);
    assert_eq!(later.step(&mut input), Some(true));
    let layout = later.layout(&mut input).unwrap();
    let packets = &layout.tracks[0].packets;
    assert_eq!(packets.len(), 1);
    assert_eq!((packets[0].time, packets[0].first), (1., 2));
}

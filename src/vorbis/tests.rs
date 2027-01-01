//! Vorbis codebook budgets, residue channel ordering and Ogg recovery.
use super::*;

#[test]
fn ordered_codebook_obeys_symbol_count_and_memory_budget() {
    // Two one-bit symbols with no lookup table.
    let mut data = [0x42, 0x43, 0x56, 1, 0, 2, 0, 0, 0x81, 0];
    let mut budget = 32;
    let book = Book::read(&mut Input(&data, 0), &mut budget).unwrap();
    assert_eq!(budget, 0);
    let mut input = Input(&[2], 0);
    assert_eq!(book.symbol(&mut input), Some(0));
    assert_eq!(book.symbol(&mut input), Some(1));
    for n in 0..data.len() {
        assert!(Book::read(&mut Input(&data[..n], 0), &mut 32).is_none());
    }
    assert!(Book::read(&mut Input(&data, 0), &mut 31).is_none());
    data[8] = 0xc1;
    assert!(Book::read(&mut Input(&data, 0), &mut 32).is_none());
}

fn residue_books() -> ([Book; 2], [Option<usize>; 8]) {
    let books = [
        Book {
            nodes: vec![[-1, -2]],
            dim: 1,
            values: vec![],
        },
        Book {
            nodes: vec![[-1, -2]],
            dim: 2,
            values: vec![1., 2., 3., 4.],
        },
    ];
    let mut passes = [None; 8];
    passes[0] = Some(1);

    (books, passes)
}
fn residue(kind: usize, passes: [Option<usize>; 8]) -> Residue {
    Residue {
        kind,
        begin: 0,
        end: 4,
        size: 4,
        class: 0,
        passes: vec![passes],
    }
}
#[test]
fn residues_preserve_strided_sequential_and_interleaved_order() {
    let (books, passes) = residue_books();
    for (kind, first, second) in [
        (0, [1., 3., 2., 4.], [0.; 4]),
        (1, [1., 2., 3., 4.], [0.; 4]),
        (2, [1., 3., 0., 0.], [2., 4., 0., 0.]),
    ] {
        let residue = residue(kind, passes);
        let mut out = vec![vec![0.; 4]; 2];
        let mut input = Input(&[4], 0);
        residue
            .add(
                &mut input,
                &books,
                Spectrum {
                    out: &mut out,
                    ids: &[0, 1],
                    used: &[true, false],
                },
            )
            .unwrap();
        assert_eq!(input.1, 3);
        assert_eq!(out[0], first);
        assert_eq!(out[1], second);
    }
}

fn page(flags: u8, seq: u32, position: u64, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; 28];
    bytes[..4].copy_from_slice(b"OggS");
    bytes[5] = flags;
    bytes[6..14].copy_from_slice(&position.to_le_bytes());
    bytes[18..22].copy_from_slice(&seq.to_le_bytes());
    bytes[26] = 1;
    bytes[27] = payload.len() as u8;
    bytes.extend_from_slice(payload);
    let crc = sum(&bytes);
    bytes[22..26].copy_from_slice(&crc.to_le_bytes());
    bytes
}

#[test]
fn ogg_continued_packet_ranges_survive_resync_and_missing_ending() {
    let mut header = [0; 255];
    header[..8].copy_from_slice(b"OpusHead");
    let mut stream = page(2, 0, 0, &header);
    stream.extend(page(1, 1, 0, &[1, 2]));
    stream.extend([0; 5]);
    stream.extend(page(1, 3, 200, &[3]));
    stream.extend(page(0, 4, 300, &[4]));
    let mut events = vec![];
    scan_ogg(&mut Cursor::new(stream), |e| {
        events.push(match e {
            Ogg::Packet(0, bytes, ranges) => {
                assert_eq!(&bytes[255..], &[1, 2]);
                assert_eq!(ranges, &[(28, 255), (311, 2)]);
                "header"
            }
            Ogg::Packet(1, [4], _) => "next",
            Ogg::Gap => "gap",
            Ogg::Position(200) => "position",
            Ogg::End(None) => "end",
            _ => panic!("unexpected page event"),
        });
        Some(())
    })
    .unwrap();
    assert_eq!(events, ["header", "gap", "position", "next", "end"]);
}

// A mono signal with one ordered codebook, a flat type 1 floor, no residue,
// and two modes sharing one map. Fields after the book are LSB-first.
fn silent_setup() -> Vec<u8> {
    let mut setup = b"\x05vorbis".to_vec();
    setup.extend([0, 0x42, 0x43, 0x56, 1, 0, 2, 0, 0, 0x81]);
    let fields: [(usize, u8); 15] = [
        (4, 0),
        (22, 0), // No lookup or time transforms
        (6, 0),
        (16, 1),
        (7, 0),
        (4, 5), // Floor type 1
        (6, 0),
        (16, 1),
        (90, 0), // Residue type 1
        (50, 0), // Mapping 0
        (6, 1),
        (41, 0),
        (1, 1),
        (40, 0), // Short and long modes
        (1, 1),  // Framing bit
    ];
    pack(&mut setup, &fields);
    setup
}
fn pack(setup: &mut Vec<u8>, fields: &[(usize, u8)]) {
    let mut offset = 0;
    for &(width, mut value) in fields {
        for _ in 0..width {
            if offset == 0 {
                setup.push(0);
            }
            *setup.last_mut().unwrap() |= (value & 1) << offset;
            value >>= 1;
            offset = (offset + 1) % 8;
        }
    }
}

#[test]
fn setup_framing_and_packet_overlap_survive_short_long_transitions() {
    let mut media = Media::default();
    let mut head = [0; 30];
    head[..7].copy_from_slice(b"\x01vorbis");
    head[11] = 1;
    head[12..16].copy_from_slice(&48000u32.to_le_bytes());
    head[28] = 0x76;
    head[29] = 1;
    let setup = silent_setup();
    for n in 0..setup.len() {
        assert!(Decoder::new(&head, &setup[..n], &mut media).is_none());
    }
    let mut decoder = Decoder::new(&head, &setup, &mut media).unwrap();
    assert_eq!(media.rate, 48000);
    assert_eq!(decoder.block(0), Some(64));
    assert_eq!(decoder.block(2), Some(128));
    let mut out = Pcm::default();
    decoder.packet(&[0], &mut out).unwrap();
    assert!(out.is_empty());
    assert!(decoder.packet(&[1], &mut out).is_none());
    decoder.packet(&[2], &mut out).unwrap();
    assert_eq!(out.len(), 48);
    assert!(out.iter().all(|&pair| pair == [0.; 2]));
    decoder.reset();
    decoder.packet(&[0], &mut out).unwrap();
    assert_eq!(out.len(), 48);
}

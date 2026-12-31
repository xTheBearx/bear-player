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

#[test]
fn residues_preserve_strided_sequential_and_interleaved_order() {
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
    for (kind, first, second) in [
        (0, [1., 3., 2., 4.], [0.; 4]),
        (1, [1., 2., 3., 4.], [0.; 4]),
        (2, [1., 3., 0., 0.], [2., 4., 0., 0.]),
    ] {
        let residue = Residue {
            kind,
            begin: 0,
            end: 4,
            size: 4,
            class: 0,
            passes: vec![passes],
        };
        let mut out = vec![vec![0.; 4]; 2];
        let mut input = Input(&[4], 0);
        residue
            .add(&mut input, &books, &mut out, &[0, 1], &[true, false])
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

//! Theora and VP3 block order, token boundaries and quantization tests.

use super::*;

#[test]
fn vp3_partial_superblock_preserves_coded_order() {
    let setup = Setup::vp3(33, 16).unwrap();
    let map = Map::new(&setup);
    assert_eq!(map.planes, [(6, 2, 0), (3, 1, 12), (3, 1, 15)]);
    assert_eq!(map.supers, [0, 8, 12, 15, 18]);
    assert_eq!(&map.order[..12], &[0, 1, 7, 6, 9, 8, 2, 3, 4, 5, 11, 10]);
    assert_eq!(map.squares.len(), 3);
    assert_eq!(map.squares[2].0, [4, 5, 10, 11]);
    assert_eq!(map.squares[2].1[..map.colour], [14, 17]);
}

#[test]
fn quantization_interpolates_endpoints_with_distinct_dc_scales() {
    let bases = [[100; 64], [200; 64]];
    let ranges = [(vec![63], vec![0, 1])];
    let set = setup::matrices(&[[10; 64], [20; 64]], &bases, &ranges);
    assert_eq!(set.len(), 64);
    assert_eq!(&set[0][..2], &[80, 40]);
    assert_eq!(&set[63][..2], &[160, 80]);
}

#[test]
fn zero_end_run_closes_all_remaining_blocks() {
    let mut decoder = Decoder::new(b"VP3", 16, 16).unwrap();
    decoder.setup.as_mut().unwrap().trees[0] = Tree::new(|| Some(6)).unwrap();
    let mut bits = Reader(Bits::new(&[0; 4]));
    decoder.tokens(&mut bits, &[0, 1, 2, 3, 4, 5]).unwrap();
    assert_eq!(bits.0.pos, 28);
    assert_eq!(decoder.counts, [0; 6]);
}

#[test]
fn signed_coefficient_reads_sign_magnitude_then_run() {
    let mut decoder = Decoder::new(b"VP3", 16, 16).unwrap();
    let setup = decoder.setup.as_mut().unwrap();
    setup.trees[0] = Tree::new(|| Some(31)).unwrap();
    setup.trees[16] = Tree::new(|| Some(0)).unwrap();
    let mut bits = Reader(Bits::new(&[0, 0b11100000, 0]));
    decoder.tokens(&mut bits, &[0]).unwrap();
    assert_eq!(bits.0.pos, 19);
    assert_eq!(decoder.counts[0], 4);
    assert_eq!(decoder.values[0][..4], [0, 0, 0, -3]);
}

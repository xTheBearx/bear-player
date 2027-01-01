//! Compound prediction and output padding.
use super::*;

#[test]
fn compound_mask_and_equal_weights_agree() {
    let mut out = [0; 12];
    let pred = [[160; ROW * ROW], [480; ROW * ROW]];
    let mask = [32; ROW * ROW];
    average((&mut out, 6), [4, 2], &pred, [1, 1], 5, 255);
    let expected = [20, 20, 20, 20, 0, 0, 20, 20, 20, 20, 0, 0];
    assert_eq!(out, expected);
    out.fill(0);
    blend((&mut out, 6), [4, 2], &pred, &mask, [0, 0], 10, 255);
    assert_eq!(out, expected);
}

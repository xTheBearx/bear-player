// Verify the block order and chroma quantizer used by transform reconstruction.
use super::*;

#[test]
fn cells_visit_each_quadrant_in_raster_order_before_the_next() {
    let mut seen = [false; 256];
    for (cell, &position) in MORTON.iter().enumerate() {
        let slot = &mut seen[position as usize];
        assert!(!*slot);
        *slot = true;
        let quadrant = (cell / 128) * 2 + (cell % 16) / 8;
        assert_eq!(position as usize / 64, quadrant);
    }
    assert_eq!([MORTON[0], MORTON[1], MORTON[16], MORTON[17]], [0, 1, 2, 3]);
}

#[test]
fn subsampled_chroma_uses_the_nonlinear_quantization_table() {
    for qp in -24..=29 {
        assert_eq!(chroma_qp(qp, 1), qp);
    }
    assert_eq!(
        [30, 34, 35, 43, 44, 57].map(|q| chroma_qp(q, 1)),
        [29, 33, 33, 37, 38, 51]
    );
    for format in [2, 3] {
        assert_eq!(chroma_qp(43, format), 43);
        assert_eq!(chroma_qp(57, format), 51);
    }
}

#[test]
fn predicted_modes_wrap_and_unpredicted_modes_skip_candidates() {
    assert_eq!([0, 1, 2].map(|i| intra_mode(2, 2, true, i)), [2, 33, 3]);
    assert_eq!([0, 1, 2].map(|i| intra_mode(1, 1, true, i)), [0, 1, 26]);
    assert_eq!(intra_mode(1, 1, false, 24), 27);
    assert_eq!(intra_mode(26, 1, false, 0), 2);
}

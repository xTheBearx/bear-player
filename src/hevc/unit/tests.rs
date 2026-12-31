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

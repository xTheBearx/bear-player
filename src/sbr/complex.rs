//! Complex samples and arithmetic shared by SBR and parametric stereo.
pub(super) type Complex = [f64; 2];
pub(super) type Slot = [Complex; 64];
pub(super) fn mul([a, b]: Complex, [c, d]: Complex) -> Complex {
    [a * c - b * d, a * d + b * c]
}
pub(super) fn conj([a, b]: Complex) -> Complex {
    [a, -b]
}
pub(super) fn norm([a, b]: Complex) -> f64 {
    a * a + b * b
}
pub(super) fn scale([a, b]: Complex, x: f64) -> Complex {
    [a * x, b * x]
}
pub(super) fn sub([a, b]: Complex, [c, d]: Complex) -> Complex {
    [a - c, b - d]
}

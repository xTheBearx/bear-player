//! Shared lane operations for inverse cosine and sine transforms.

/// Numbers wide enough for the products of a bit depth.
pub(super) trait Word: Copy + Default {
    /// a * x + b * y
    fn mix(self, x: i32, b: Self, y: i32) -> Self;
    fn plus(self, b: Self) -> Self;
    fn minus(self, b: Self) -> Self;
    /// Divide by 1 << shift with rounding.
    fn round(self, shift: u32) -> Self;
    fn from(v: i32) -> Self;
    fn get(self) -> i32;
}
macro_rules! word {
    ($t:ty) => {
        impl Word for $t {
            #[inline(always)]
            fn mix(self, x: i32, b: Self, y: i32) -> Self {
                self.wrapping_mul(x as $t)
                    .wrapping_add(b.wrapping_mul(y as $t))
            }
            #[inline(always)]
            fn plus(self, b: Self) -> Self {
                self.wrapping_add(b)
            }
            #[inline(always)]
            fn minus(self, b: Self) -> Self {
                self.wrapping_sub(b)
            }
            #[inline(always)]
            fn round(self, shift: u32) -> Self {
                self.wrapping_add(1 << shift >> 1) >> shift
            }
            #[inline(always)]
            fn from(v: i32) -> Self {
                v as $t
            }
            #[inline(always)]
            fn get(self) -> i32 {
                self as i32
            }
        }
    };
}
word!(i32);
word!(i64);

/// Eight independent transforms side by side.
#[derive(Clone, Copy, Default)]
#[repr(align(32))]
pub(super) struct V<T>(pub(super) [T; 8]);
impl<T: Word> V<T> {
    #[inline(always)]
    pub(super) fn zip(self, b: Self, f: impl Fn(T, T) -> T) -> Self {
        let mut o = self;
        for (v, b) in o.0.iter_mut().zip(b.0) {
            *v = f(*v, b);
        }
        o
    }
    #[inline(always)]
    pub(super) fn map(self, f: impl Fn(T) -> T) -> Self {
        self.zip(self, |v, _| f(v))
    }
}
/// Values of the transforms by position.
pub(super) type Lanes<T> = [V<T>];
const COS: [i32; 33] = [
    16384, 16364, 16305, 16207, 16069, 15893, 15679, 15426, 15137, 14811, 14449, 14053, 13623,
    13160, 12665, 12140, 11585, 11003, 10394, 9760, 9102, 8423, 7723, 7005, 6270, 5520, 4756, 3981,
    3196, 2404, 1606, 804, 0,
];
const fn cos(angle: usize) -> i32 {
    match angle & 127 {
        a @ 0..=32 => COS[a],
        a @ 33..=64 => -COS[64 - a],
        a @ 65..=96 => -COS[a - 64],
        a => COS[128 - a],
    }
}
#[inline(always)]
pub(super) fn brev(bits: u32, x: usize) -> usize {
    x.reverse_bits() >> (usize::BITS - bits)
}
/// Rotate two values without rounding, exchanged when `FLIP` is set.
#[inline(always)]
pub(super) fn turn<T: Word, const FLIP: bool>(x: V<T>, y: V<T>, angle: usize) -> (V<T>, V<T>) {
    let (c, s) = (cos(angle), cos(angle.wrapping_sub(32)));
    let (p, q) = (
        x.zip(y, |a, b| a.mix(c, b, -s)),
        x.zip(y, |a, b| a.mix(s, b, c)),
    );
    if FLIP { (q, p) } else { (p, q) }
}
#[inline(always)]
pub(super) fn rotate<T: Word, const FLIP: bool>(
    t: &mut Lanes<T>,
    a: usize,
    b: usize,
    angle: usize,
) {
    let (x, y) = turn::<T, FLIP>(t[a], t[b], angle);
    t[a] = x.map(|v| v.round(14));
    t[b] = y.map(|v| v.round(14));
}
#[inline(always)]
pub(super) fn butterfly<T: Word>(t: &mut Lanes<T>, a: usize, b: usize) {
    let (x, y) = (t[a], t[b]);
    t[a] = x.zip(y, T::plus);
    t[b] = x.zip(y, T::minus);
}

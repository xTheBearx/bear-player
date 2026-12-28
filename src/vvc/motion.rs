// Motion data.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Vector {
    pub x: i32,
    pub y: i32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Motion {
    pub v: [Vector; 2],
    pub refs: [i8; 2],
    /// Weights of the two predictions.
    pub weight: u8,
    /// Half sample positions use the smoother filter.
    pub half: bool,
}
impl Motion {
    pub const INTRA: Self = Self {
        v: [Vector { x: 0, y: 0 }; 2],
        refs: [-1; 2],
        weight: 0,
        half: false,
    };
}

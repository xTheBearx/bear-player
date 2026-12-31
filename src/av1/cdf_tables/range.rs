//! Additional magnitude symbols for larger coefficients.

use super::FOUR_WAY;

type Defaults = [[[[u16; 5]; 21]; 2]; 5];
mod q0_to_20;
mod q121_to_255;
mod q21_to_60;
mod q61_to_120;
pub static COEFF_BR: [Defaults; 4] = [
    q0_to_20::VALUES,
    q21_to_60::VALUES,
    q61_to_120::VALUES,
    q121_to_255::VALUES,
];

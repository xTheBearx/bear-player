//! Base magnitudes indexed by transform and coefficient context.

use super::{FOUR_WAY, padded};

// The smallest transform omits contexts 11–20 and the final two.
// Indices refer to the full 42-context table, including the unused slots.
const fn split_contexts(first: [[u16; 5]; 11], last: [[u16; 5]; 19]) -> [[u16; 5]; 42] {
    let mut table: [[u16; 5]; 42] = padded(first, FOUR_WAY);
    let mut i = 0;
    while i < last.len() {
        table[21 + i] = last[i];
        i += 1;
    }
    table
}

type Defaults = [[[[u16; 5]; 42]; 2]; 5];
mod q0_to_20;
mod q121_to_255;
mod q21_to_60;
mod q61_to_120;
pub static COEFF_BASE: [Defaults; 4] = [
    q0_to_20::VALUES,
    q21_to_60::VALUES,
    q61_to_120::VALUES,
    q121_to_255::VALUES,
];

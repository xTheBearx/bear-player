//! Coefficient context layouts and initial probabilities shared by all quantizer ranges.

pub(super) type BaseDefaults = [[[[u16; 5]; 42]; 2]; 5];
pub(super) type RangeDefaults = [[[[u16; 5]; 21]; 2]; 5];

// A context with no initial preference has equally likely symbols and no
// observations. Keep these values explicit for the two alphabet sizes.
pub(super) const FOUR_WAY: [u16; 5] = [8192, 16384, 24576, 32768, 0];
pub(super) const BINARY: [u16; 3] = [16384, 32768, 0];

/// Complete the unused suffix of a context table at compile time.
pub(super) const fn padded<const W: usize, const N: usize, const USED: usize>(
    rows: [[u16; W]; USED],
    uniform: [u16; W],
) -> [[u16; W]; N] {
    let mut all = [uniform; N];
    let mut i = 0;
    while i < USED {
        all[i] = rows[i];
        i += 1;
    }
    all
}

// The smallest transform omits contexts 11–20 and the final two.
// Indices refer to the full 42-context table, including the unused slots.
pub(super) const fn split_contexts(first: [[u16; 5]; 11], last: [[u16; 5]; 19]) -> [[u16; 5]; 42] {
    let mut table: [[u16; 5]; 42] = padded(first, FOUR_WAY);
    let mut i = 0;
    while i < last.len() {
        table[21 + i] = last[i];
        i += 1;
    }
    table
}

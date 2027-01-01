//! Shared filter input, rounding and scalar tail for all CPU paths.
/// How a weighted sum becomes a result: `(sum + half) >> shift`, kept in a
/// range.
#[derive(Clone, Copy)]
pub(crate) struct Round {
    pub half: i32,
    pub shift: u32,
    pub range: [i16; 2],
}
impl Round {
    /// Without a range.
    pub fn by(half: i32, shift: u32) -> Self {
        Self {
            half,
            shift,
            range: [i16::MIN, i16::MAX],
        }
    }
}

pub(super) type Input<'a, const T: usize> = (&'a [i16], (usize, usize), &'a [i16; T]);

/// Finish the weighted sum starting at the first unprocessed column.
#[inline(always)]
pub(super) fn weigh_line<const T: usize>(
    r: &[&[i16]; T],
    taps: &[i16; T],
    (out, start): (&mut [i16], usize),
    to: Round,
) {
    for (x, o) in out.iter_mut().enumerate().skip(start) {
        let mut sum = to.half;
        for t in 0..T {
            sum += taps[t] as i32 * r[t][x] as i32
        }
        *o = ((sum >> to.shift) as i16).clamp(to.range[0], to.range[1])
    }
}

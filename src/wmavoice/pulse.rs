//! Decode adaptive pulse positions in two consecutive 80-sample windows.
use super::{Bits, previous_pitch};
pub(super) fn offset(index: usize) -> i32 {
    let v = index as i32;
    match index {
        0..=13 => 2 * v - 11,
        14 => 18,
        15 => 17,
        16..=30 => v + 3,
        _ => 2 * v - 27,
    }
}

struct Layout {
    periods: [i32; 2],
    first: bool,
    tracks: usize,
    field: usize,
    half: i32,
    extended: bool,
}

impl Layout {
    fn read(bits: &mut Bits, periods: [i32; 2]) -> Option<(Self, i32)> {
        let mut idx = bits.get(6)?;
        let extended = idx >= 54;
        if extended {
            idx = 54 + (idx - 54) * 4 + bits.get(2)?;
        }
        let mut center = offset(idx);
        if center < 0 && center + periods[0] >= 80 {
            center += periods[0]
        }
        let first = center < 80;
        let (tracks, field, half) = if periods.iter().all(|&p| p > 32) {
            (3, 4, 12)
        } else {
            (4, 3, 8)
        };

        Some((
            Self {
                periods,
                first,
                tracks,
                field,
                half,
                extended,
            },
            center,
        ))
    }

    // Rotate the search through the unmasked positions. A negative start
    // wraps within the first pitch interval before scanning later intervals.
    fn extra_position(&self, base: i32, j: usize, width: usize, index: usize) -> Option<usize> {
        let pitch = self.periods[j];
        let span = self.half * 2;

        let mut start = base - (1 << (width - 1));
        let end = if start < 0 {
            while start < 0 {
                start += pitch
            }
            pitch.min(80)
        } else {
            80
        };
        let start = start.min(end);
        (start..end)
            .chain(0..start)
            .chain(end..80)
            .filter(|&x| x < base || (x - base) % pitch >= span)
            .nth(index)
            .map(|x| x as usize)
    }

    fn extra(&self, bits: &mut Bits, j: usize, center: i32, previous: usize) -> Option<usize> {
        let width = if self.first { 5 - 2 * j } else { 4 };
        let index = bits.get(width)?;
        if center >= 80 {
            return Some(index);
        }
        let mut base = center - self.half;
        if j == 1 && self.first {
            base = previous as i32 - 80;
            while base < 0 {
                base += self.periods[0];
            }
        }
        self.extra_position(base, j, width, index)
    }
}

pub(super) struct Window {
    pub(super) pulses: [f64; 80],
    pub(super) gain: usize,
}

impl Window {
    fn periodic(&mut self, mut data: usize, layout: &Layout, base: i32, period: i32) {
        let tracks = layout.tracks;
        let field = layout.field;
        let sign = 1 << (field - 1);
        for track in (0..tracks).rev() {
            let mut pos = base + (track + tracks * (data & (sign - 1))) as i32;
            let value = if data & sign == 0 { 1. } else { -1. };
            while pos < 80 {
                if pos >= 0 {
                    self.pulses[pos as usize] += value
                }
                pos += period;
            }
            data >>= field;
        }
    }
    fn fill(&mut self, bits: &mut Bits, layout: &Layout, j: usize, center: i32) -> Option<()> {
        let data = bits.get(if layout.extended && j == 0 { 10 } else { 12 })?;
        if center < 80 {
            self.periodic(data, layout, center - layout.half, layout.periods[j]);
            Some(())
        } else {
            self.pair(data)
        }
    }
    fn pair(&mut self, data: usize) -> Option<()> {
        let pair = (data >> 1) & 255;
        let d = (1..=4).find(|&d| pair < d * (80 - d))?;
        let pos = pair - (d - 1) * (81 - d);
        let value = if data & 512 == 0 { 1. } else { -1. };
        self.pulses[pos] += value;
        self.pulses[pos + 2 * d - 1] += if data & 1 == 0 { value } else { -value };

        Some(())
    }
}

fn second_center(mut center: i32, first: bool, periods: [i32; 2]) -> i32 {
    let period = periods[0];
    center -= 80;
    if first {
        while center < 0 {
            center += period
        }
        if center < 80 {
            center -= periods[1]
        }
    } else {
        while center >= 2 * period - 1 {
            center -= period
        }
    }

    center
}
pub(super) fn windows(packed: u64, last: usize) -> Option<[Window; 2]> {
    let pitch = (packed >> 54) as usize;
    let prev = previous_pitch(last, pitch);
    let periods = [
        ((3 * prev + pitch + 2) / 4) as i32,
        ((prev + 3 * pitch + 2) / 4) as i32,
    ];
    let bytes = packed.to_be_bytes();
    let mut bits = Bits::new(&bytes);
    bits.pos = 10;
    let (layout, mut center) = Layout::read(&mut bits, periods)?;
    let mut out = std::array::from_fn(|_| Window {
        pulses: [0.; 80],
        gain: 0,
    });
    let mut extra = 0;
    for (j, w) in out.iter_mut().enumerate() {
        w.fill(&mut bits, &layout, j, center)?;
        extra = layout.extra(&mut bits, j, center, extra)?;
        let value = if bits.get(1)? == 0 { 1. } else { -1. };
        w.gain = bits.get(7)?;
        for pos in (extra..80).step_by(periods[j] as usize) {
            w.pulses[pos] += value;
        }
        if j == 0 {
            center = second_center(center, layout.first, periods);
        }
    }
    Some(out)
}

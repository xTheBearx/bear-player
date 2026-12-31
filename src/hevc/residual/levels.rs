//! Decode coefficient levels, Rice adaptation and sign hiding.
use super::*;

fn remaining(r: &mut Cabac, rice: usize, limit: Option<usize>) -> i32 {
    let longest = limit.map_or(32, |range| 29 - range);
    let mut n = 0;
    while n < longest && r.bypass() {
        n += 1
    }
    if n <= 3 {
        return ((n << rice) + r.raw(rice) as usize) as i32;
    }
    let extra = n - 3;
    let bits = match limit {
        Some(range) if n == longest => range,
        _ => (extra + rice).min(32),
    };
    ((((1i64 << extra) + 2) << rice) + r.raw(bits) as i64).min(i32::MAX as i64) as i32
}
pub(super) struct Magnitudes {
    values: [i32; 16],
    big: Option<usize>,
    escape: bool,
}

pub(super) struct Levels {
    pub(super) hide: bool,
    pub(super) wide: Option<usize>,
    pub(super) history: Option<usize>,
    pub(super) align: bool,
}
impl Levels {
    pub(super) fn read(&self, r: &mut Cabac, magnitudes: Magnitudes, list: &[u8]) -> [i32; 16] {
        let mut values = magnitudes.values;
        let count = list.len();
        let hidden = self.hide && list[0] - list[count - 1] > 3;
        let signed = count - hidden as usize;
        if self.align && magnitudes.escape {
            r.align()
        }
        let mut signs = r.raw(signed) << (32 - signed);
        let mut sum = 0;

        let mut rice = Rice::new(r, self.history);
        for (i, value) in values.iter_mut().enumerate().take(count) {
            let mut v = *value;
            if v == threshold(i, magnitudes.big) {
                v = rice.extend(r, v, self.wide);
            }
            sum ^= v;
            let negative = if i == signed {
                sum & 1 != 0
            } else {
                let s = signs >> 31 != 0;
                signs <<= 1;
                s
            };

            *value = if negative { -v } else { v };
        }
        values
    }
}

fn threshold(i: usize, big: Option<usize>) -> i32 {
    if i >= 8 {
        1
    } else if big == Some(i) {
        3
    } else {
        2
    }
}
struct Rice {
    history: Option<usize>,
    rice: usize,
    first: bool,
}
impl Rice {
    fn new(r: &Cabac, history: Option<usize>) -> Self {
        let rice = history.map_or(0, |k| r.rice[k] as usize / 4);
        Self {
            history,
            rice,
            first: true,
        }
    }
    fn extend(&mut self, r: &mut Cabac, mut v: i32, wide: Option<usize>) -> i32 {
        let extra = remaining(r, self.rice, wide);
        v = v.saturating_add(extra);
        if v > 3 << self.rice {
            self.rice += 1;
            if self.history.is_none() {
                self.rice = self.rice.min(4)
            }
        }

        if self.first
            && let Some(k) = self.history
        {
            update_rice(&mut r.rice[k], extra);
        }
        self.first = false;
        v
    }
}
fn update_rice(stat: &mut u8, extra: i32) {
    if extra >= 3 << (*stat / 4) {
        *stat += 1
    } else if 2 * extra < 1 << (*stat / 4) && *stat > 0 {
        *stat -= 1
    }
}
fn greater_than_one(r: &mut Cabac, set: usize, count: usize) -> (usize, Magnitudes) {
    let mut one = 1;
    let mut values = [1i32; 16];
    let mut big = None;
    let mut escape = count > 8;
    for (i, v) in values.iter_mut().enumerate().take(count.min(8)) {
        if r.bin(GT1 + 4 * set + one) {
            one = 0;
            *v = 2;
            if big.is_none() {
                big = Some(i)
            } else {
                escape = true
            }
        } else if one != 0 {
            one = (one + 1).min(3)
        }
    }
    (
        one,
        Magnitudes {
            values,
            big,
            escape,
        },
    )
}
pub(super) fn magnitudes(
    r: &mut Cabac,
    set: usize,
    previous: &mut usize,
    count: usize,
) -> Magnitudes {
    let (one, mut m) = greater_than_one(r, set, count);
    if let Some(i) = m.big.filter(|_| r.bin(GT2 + set)) {
        m.values[i] = 3;
        m.escape = true
    }
    *previous = one;
    m
}
#[test]
fn persistent_rice_updates_at_thresholds() {
    let mut stat = 0;
    update_rice(&mut stat, 0);
    assert_eq!(stat, 0);
    for _ in 0..4 {
        update_rice(&mut stat, 3);
    }
    assert_eq!(stat, 4);
    update_rice(&mut stat, 5);
    assert_eq!(stat, 4);
    update_rice(&mut stat, 0);
    assert_eq!(stat, 3);
}

#[test]
fn eighth_and_ninth_magnitudes_switch_escape_thresholds() {
    assert_eq!(threshold(7, Some(7)), 3);
    assert_eq!(threshold(7, None), 2);
    assert_eq!(threshold(8, Some(8)), 1);
}

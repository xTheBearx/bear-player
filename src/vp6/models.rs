//! VP6 probability updates and coefficient scan order.
use super::*;

impl Default for Models {
    fn default() -> Self {
        Self {
            types: TYPES,
            kinds: [[[0; 10]; 10]; 3],
            long: [[0xa2, 0x80], [0xa4, 0x80]],
            short: SHORT_DELTA,
            full: FULL_DELTA,
            mean: [[128; 11]; 2],
            near: [[[128; 5]; 3]; 2],
            runs: RUNS,
            levels: [[[[128; 11]; 6]; 3]; 2],
            bands: BANDS,
        }
    }
}
/// A probability of seven bits.
fn seven(r: &mut Reader) -> u8 {
    (2 * r.take(7) as u8).max(1)
}
/// Replace a probability unless its own one says it stays.
fn renew(r: &mut Reader, v: &mut u8, keep: u8) {
    if r.bit(keep) {
        *v = seven(r)
    }
}

fn revise(types: &mut [[u8; 2]; 10], r: &mut Reader) {
    for v in types.as_flattened_mut() {
        if r.bit(205) {
            let minus = r.flag();
            let d = match r.tree(&CHANGE_TREE, &CHANGE) {
                0 => 4 * r.take(7),
                d => d,
            } as u8;
            *v = v.wrapping_add(if minus { d.wrapping_neg() } else { d })
        }
    }
}

impl Models {
    /// Read changes to the kinds of macroblocks.
    pub(super) fn read_kinds(&mut self, r: &mut Reader) {
        for (i, types) in self.types.iter_mut().enumerate() {
            if r.bit(174) {
                *types = TYPE_SETS[r.take(4)][i]
            }
            if !r.bit(254) {
                continue;
            }

            revise(types, r)
        }

        self.rebuild_kinds()
    }

    fn rebuild_kinds(&mut self) {
        for (types, kinds) in self.types.iter().zip(&mut self.kinds) {
            for (i, p) in kinds.iter_mut().enumerate() {
                let [other, same] = types[i].map(u32::from);
                p[0] = (255 - 255 * other / (1 + other + same)) as u8;
                let mut w = types.map(|t| 100 * t[1] as u32);
                w[i] = 0;
                let share = |a: u32, b: u32| (1 + 255 * a / (1 + a + b)) as u8;
                let (still, short) = (w[0] + w[2], w[3] + w[4]);
                let (own, golden) = (w[1] + w[7], w[5] + w[6]);
                let far = w[8] + w[9];
                p[1] = share(still + short, own + golden + far);
                p[2] = share(still, short);
                p[3] = share(own, golden + far);
                p[4] = share(w[0], w[2]);
                p[5] = share(w[3], w[4]);
                p[6] = share(w[1], w[7]);
                p[7] = share(golden, far);
                p[8] = share(w[5], w[6]);
                p[9] = share(w[8], w[9]);
            }
        }
    }
    pub(super) fn read_vectors(&mut self, r: &mut Reader) {
        for (v, keep) in self.long.iter_mut().zip(&KEEP_KIND) {
            for (v, &keep) in v.iter_mut().zip(keep) {
                renew(r, v, keep)
            }
        }
        for (v, keep) in self.short.iter_mut().zip(&KEEP_SHORT) {
            for (v, &keep) in v.iter_mut().zip(keep) {
                renew(r, v, keep)
            }
        }
        for (v, keep) in self.full.iter_mut().zip(&KEEP_FULL) {
            for (v, &keep) in v.iter_mut().zip(keep) {
                renew(r, v, keep)
            }
        }
    }
    /// Read changes to the coefficients. Returns whether their order changed.
    pub(super) fn read_levels(&mut self, r: &mut Reader, key: bool) -> bool {
        // A key picture sets what it does not mention to the last value read
        // at the same place of another model.
        let mut last = [128; 11];
        let mut read = |r: &mut Reader, model: &mut [u8; 11], keep: &[u8; 11]| {
            let changes = model.iter_mut().zip(&mut last).zip(keep);
            for ((v, last), &keep) in changes {
                if r.bit(keep) {
                    *last = seven(r);
                    *v = *last
                } else if key {
                    *v = *last
                }
            }
        };
        for (model, keep) in self.mean.iter_mut().zip(&KEEP_DC) {
            read(r, model, keep)
        }
        let moved = self.read_bands_and_runs(r);
        for (after, keep) in KEEP_AC.iter().enumerate() {
            for (levels, keep) in self.levels.iter_mut().zip(keep) {
                for (model, keep) in levels[after].iter_mut().zip(keep) {
                    read(r, model, keep)
                }
            }
        }
        self.adapt();
        moved
    }

    fn read_bands_and_runs(&mut self, r: &mut Reader) -> bool {
        let moved = r.flag();
        if moved {
            for (v, &keep) in self.bands.iter_mut().zip(&KEEP_BAND).skip(1) {
                if r.bit(keep) {
                    *v = r.take(4) as u8
                }
            }
        }
        for (model, keep) in self.runs.iter_mut().zip(&KEEP_RUN) {
            for (v, &keep) in model.iter_mut().zip(keep) {
                renew(r, v, keep)
            }
        }
        moved
    }

    fn adapt(&mut self) {
        for (near, mean) in self.near.iter_mut().zip(&self.mean) {
            for (near, adapt) in near.iter_mut().zip(&ADAPT) {
                let neighbours = near.iter_mut().zip(mean).zip(adapt);
                for ((v, &m), [slope, offset]) in neighbours {
                    let base = (m as i32 * slope + 128) >> 8;
                    *v = (base + offset).clamp(1, 255) as u8
                }
            }
        }
    }
}
impl Order {
    pub(super) fn new(bands: &[u8; 64], version: u8) -> Self {
        let mut scan = [0u8; 64];
        let sorted = (0..16).flat_map(|b| (1..64).filter(move |&i| bands[i] == b));
        for (s, i) in scan[1..].iter_mut().zip(sorted) {
            *s = i as u8
        }
        let mut reach = [0; 65];
        let mut most = 0;
        for (i, r) in reach[..64].iter_mut().enumerate() {
            most = most.max(scan[i]);
            *r = most + (version > 6) as u8
        }
        reach[64] = reach[63];
        let place = scan.map(|s| {
            let z = jpeg::Z[s as usize];
            (z >> 3 | (z & 7) << 3) as u8
        });
        Self { place, reach }
    }
}

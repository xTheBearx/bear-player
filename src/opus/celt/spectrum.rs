//! Preserve CELT folding sources and reconstruct per-band energies.

use super::*;

/// Per-frame spectral shapes and the parts available to later bands.
struct Folding {
    spectra: [Vec<f64>; 2],
    folded: [Vec<f64>; 2],
    masks: [[u32; 21]; 2],
    anchor: usize,
    update: bool,
    dual: bool,
}

struct Source {
    low: [Vec<f64>; 2],
    fill: [u32; 2],
}

impl Folding {
    fn new(layout: &Layout) -> Self {
        let n = 120 << layout.lm;
        Self {
            spectra: [vec![0.; n], vec![0.; n]],
            folded: [vec![0.; n], vec![0.; n]],
            masks: [[0; 21]; 2],
            anchor: 0,
            update: true,
            dual: layout.dual,
        }
    }

    fn update_anchor(&mut self, layout: &Layout, i: usize) {
        let lo = B[i] << layout.lm;
        let width = (B[i + 1] - B[i]) << layout.lm;
        let base = B[layout.start] << layout.lm;
        if (lo >= width + base || i == layout.start + 1) && (self.update || self.anchor == 0) {
            self.anchor = i;
        }
        if i == layout.start + 1 && width > lo - base && width <= 2 * (lo - base) {
            // The second hybrid band repeats part of the first one.
            for f in &mut self.folded {
                f.copy_within(2 * (lo - base) - width..lo - base, lo - base)
            }
        }
    }
    fn prepare(&mut self, layout: &Layout, i: usize, blocks: usize) -> Source {
        let lo = B[i] << layout.lm;
        let width = (B[i + 1] - B[i]) << layout.lm;
        let base = B[layout.start] << layout.lm;

        self.update_anchor(layout, i);
        self.combine(layout, i);
        let folding =
            self.anchor != 0 && (layout.spread != 3 || blocks > 1 || layout.bands[i].tf < 0);
        if !folding {
            return Source {
                fill: [(1u32 << blocks) - 1; 2],
                low: Default::default(),
            };
        }
        let from = ((B[self.anchor] << layout.lm).saturating_sub(width)).max(base);
        let fill = self.coverage(layout, i, from, width);
        let low = self
            .folded
            .each_ref()
            .map(|v| v[from - base..from - base + width].to_vec());
        Source { low, fill }
    }

    fn combine(&mut self, layout: &Layout, i: usize) {
        if self.dual && i == layout.intensity {
            self.dual = false;
            let [a, b] = &mut self.folded;
            for (a, b) in a.iter_mut().zip(b) {
                *a = (*a + *b) / 2.;
            }
        }
    }

    // Blocks empty in all source bands stay empty.
    fn coverage(&self, layout: &Layout, i: usize, from: usize, width: usize) -> [u32; 2] {
        let mut fill = [0; 2];
        for j in layout.start..i {
            if B[j] << layout.lm < from + width && B[j + 1] << layout.lm > from {
                fill[0] |= self.masks[0][j];
                fill[1] |= self.masks[layout.ch - 1][j];
            }
        }
        fill
    }

    fn decode(&mut self, layout: &Layout, i: usize, bits: i32, shape: &mut Shape) {
        let blocks = if layout.transient { 1 << layout.lm } else { 1 };
        let source = self.prepare(layout, i, blocks);
        let band = BandInput {
            layout,
            i,
            source: &source,
            bits,
            blocks,
        };
        let lo = B[i] << layout.lm;
        let hi = B[i + 1] << layout.lm;
        let width = hi - lo;
        let base = B[layout.start] << layout.lm;
        let mut keep = [vec![0.; width], vec![0.; width]];
        if layout.ch == 1 || self.dual {
            self.independent(&band, shape, &mut keep)
        } else {
            self.coupled(&band, shape, &mut keep[0])
        }
        for (f, keep) in self.folded.iter_mut().zip(keep) {
            for (f, v) in f[lo - base..hi - base].iter_mut().zip(keep) {
                *f = v * (width as f64).sqrt()
            }
        }
        self.update = bits > 8 * layout.bands[i].n;
    }
    fn independent(&mut self, band: &BandInput, shape: &mut Shape, keep: &mut [Vec<f64>; 2]) {
        let i = band.i;
        for (channel, out) in keep.iter_mut().enumerate().take(band.layout.ch) {
            let x = &mut self.spectra[channel][band.range()];
            let mut plan = band.plan(channel);
            plan.bits /= band.layout.ch as i32;
            self.masks[channel][i] = shape.band(x, plan);
            out.copy_from_slice(x);
        }
    }
    fn coupled(&mut self, band: &BandInput, shape: &mut Shape, keep: &mut [f64]) {
        let [l, r] = &mut self.spectra;
        let mut plan = band.plan(0);
        plan.fill |= band.source.fill[1];
        let channels = (&mut l[band.range()], &mut r[band.range()]);
        let mask = shape.pair(channels, plan, band.i >= band.layout.intensity, keep);
        self.masks[0][band.i] = mask;
        self.masks[1][band.i] = mask;
    }
}
struct BandInput<'a> {
    layout: &'a Layout,
    i: usize,
    source: &'a Source,
    bits: i32,
    blocks: usize,
}
impl BandInput<'_> {
    fn range(&self) -> std::ops::Range<usize> {
        let lm = self.layout.lm;
        (B[self.i] << lm)..(B[self.i + 1] << lm)
    }
    fn plan(&self, channel: usize) -> Plan<'_> {
        let Self {
            layout,
            i,
            source,
            bits,
            blocks,
        } = *self;
        Plan {
            bits,
            blocks,
            lm: layout.lm as i32,
            log: LOG[i] + layout.lm as i32 * 8,
            tf: layout.bands[i].tf,
            low: &source.low[channel],
            fill: source.fill[channel],
        }
    }
}
impl Layout {
    fn fine_energy(&self, r: &mut Range, state: &mut Celt) {
        for (i, b) in self.bands.iter().enumerate().skip(self.start) {
            if b.fine > 0 {
                for e in &mut state.energy[..self.ch] {
                    e[i] += (r.raw(b.fine as usize) as f64 + 0.5) / (1 << b.fine) as f64 - 0.5
                }
            }
        }
    }
    fn refine_energy(&self, r: &mut Range, state: &mut Celt) {
        for priority in [false, true] {
            for (i, b) in self.bands.iter().enumerate().skip(self.start) {
                if b.priority != priority
                    || b.fine >= 8
                    || r.tell() + self.ch as i32 > r.data.len() as i32 * 8
                {
                    continue;
                }
                for e in &mut state.energy[..self.ch] {
                    e[i] += (r.raw(1) as f64 - 0.5) / (2 << b.fine) as f64
                }
            }
        }
    }
    fn scale(&self, spectra: &mut [Vec<f64>; 2], state: &Celt) {
        let means = [
            103., 100., 92., 85., 81., 77., 72., 70., 78., 75., 73., 71., 78., 74., 69., 72., 70.,
            74., 76., 71., 60.,
        ];
        for c in 0..self.ch {
            for i in self.start..self.end {
                let gain = 2f64.powf((state.energy[c][i] + means[i] / 16.).min(24.)) / 32768.;
                for x in &mut spectra[c][B[i] << self.lm..B[i + 1] << self.lm] {
                    *x *= gain
                }
            }
        }
    }
    pub(super) fn spectrum(&self, r: &mut Range, state: &mut Celt) -> [Vec<f64>; 2] {
        self.fine_energy(r, state);
        let mut frame = Folding::new(self);
        self.decode_shapes(r, &mut state.seed, &mut frame);
        let revive = self.anti != 0 && r.raw(1) != 0;
        self.refine_energy(r, state);
        if revive {
            self.revive(&mut frame.spectra, &frame.masks, state)
        }
        self.scale(&mut frame.spectra, state);
        frame.spectra
    }
    fn decode_shapes(&self, r: &mut Range, seed: &mut u32, frame: &mut Folding) {
        let total = r.data.len() as i32 * 64 - self.anti;
        let mut balance = self.balance;
        for i in self.start..self.end {
            let b = &self.bands[i];
            let left = total - r.frac() - 1;
            let bits = if i >= self.coded {
                0
            } else {
                (b.bits + balance / (self.coded - i).min(3) as i32)
                    .clamp(0, (left + 1).clamp(0, 16383))
            };
            let before = r.frac();
            let mut shape = Shape {
                r,
                spread: self.spread,
                remaining: left,
                seed,
            };

            frame.decode(self, i, bits, &mut shape);
            balance += b.bits + before - r.frac();
        }
    }
}
impl Layout {
    // Short blocks which lost all their pulses get noise near the level of
    // the preceding frames.
    fn revive(&self, spectra: &mut [Vec<f64>; 2], masks: &[[u32; 21]; 2], state: &mut Celt) {
        for i in self.start..self.end {
            let width = B[i + 1] - B[i];
            let depth = ((1 + self.bands[i].bits) / width as i32) >> self.lm;
            let limit = 0.5 * 2f64.powf(-0.125 * depth as f64);
            for c in 0..self.ch {
                let old = |k: usize| {
                    let v = state.old[k][c][i];
                    if self.ch == 1 {
                        v.max(state.old[k][1][i])
                    } else {
                        v
                    }
                };
                let drop = (state.energy[c][i] - old(0).min(old(1))).max(0.);
                let level = 2. * 2f64.powf(-drop) * if self.lm == 3 { 2f64.sqrt() } else { 1. };
                let r = level.min(limit) / ((width << self.lm) as f64).sqrt();
                let x = &mut spectra[c][B[i] << self.lm..B[i + 1] << self.lm];
                self.fill_missing(x, masks[c][i], r, &mut state.seed);
            }
        }
    }
    fn fill_missing(&self, x: &mut [f64], mask: u32, r: f64, seed: &mut u32) {
        let mut changed = false;
        for k in (0..1 << self.lm).filter(|k| mask >> k & 1 == 0) {
            for v in x[k..].iter_mut().step_by(1 << self.lm) {
                *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *v = if *seed & 32768 != 0 { r } else { -r }
            }
            changed = true
        }
        if changed {
            norm(x, 1.)
        }
    }
}

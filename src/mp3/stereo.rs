//! Joint stereo above the final right-channel band in each short window.
use super::{Band, Info, NOWHERE, PI, Scales};
impl Info {
    fn top(&self, bands: &mut [Band], right: &[f64; 576], rate: usize) -> [Option<usize>; 3] {
        let mut top = [None; 3];
        for (i, band) in bands.iter().enumerate() {
            if band.indices().any(|k| right[k] != 0.) {
                top[band.window] = Some(i)
            }
        }
        if self.long_count(rate) > 0 {
            top = [top.into_iter().max().flatten(); 3];
        }
        // The last band repeats the position of its neighbour.
        let n = if self.kind == 2 { 3 } else { 1 };
        for (w, &peak) in top.iter().enumerate().take(n) {
            let last = bands.len() - n + w;
            bands[last].position = if peak >= Some(last - n) {
                if rate < 3 { 3 } else { 0 }
            } else {
                bands[last - n].position
            };
        }
        top
    }
    fn gains(&self, rate: usize, position: usize, intense: bool) -> Option<[f64; 2]> {
        if !intense || position == NOWHERE || rate < 3 && position >= 7 {
            None
        } else if rate < 3 {
            // tan(position * 15 degrees)
            let (s, c) = (position as f64 * PI / 12.).sin_cos();
            Some([s / (s + c), c / (s + c)])
        } else {
            let k = 2f64.powf(-0.25 * (position.div_ceil(2) << (self.sc & 1)) as f64);
            Some(if position % 2 == 1 { [k, 1.] } else { [1., k] })
        }
    }
    pub(super) fn stereo(&self, x: &mut [[f64; 576]; 2], rate: usize, joint: u8, scales: &Scales) {
        let middle = joint & 2 != 0;
        // Start, end, step, scalefactor and window of each band.
        let mut bands = Vec::with_capacity(39);
        self.bands(rate, scales, |band| bands.push(band));
        let top = if joint & 1 != 0 {
            self.top(&mut bands, &x[1], rate)
        } else {
            [None; 3]
        };
        for (i, band) in bands.into_iter().enumerate() {
            let intense = joint & 1 != 0 && top[band.window].is_none_or(|t| i > t);
            let gains = self.gains(rate, band.position, intense);
            for k in band.indices() {
                let (l, r) = (x[0][k], x[1][k]);
                if let Some([a, b]) = gains {
                    x[0][k] = l * a;
                    x[1][k] = l * b;
                } else if middle {
                    x[0][k] = (l + r) * std::f64::consts::FRAC_1_SQRT_2;
                    x[1][k] = (l - r) * std::f64::consts::FRAC_1_SQRT_2;
                }
            }
        }
    }
}

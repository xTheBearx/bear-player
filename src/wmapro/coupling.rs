//! Group channel coupling and read the corresponding transform matrices.
use super::Bits;
type Matrix = [[f64; 8]; 8];
pub(super) struct Coupling {
    members: Vec<usize>,
    pub(super) matrix: Matrix,
    active: [bool; 28],
    stereo_sum: bool,
}
impl Coupling {
    fn rotate(matrix: &mut Matrix, b: &mut Bits, size: usize) -> Option<()> {
        // Each coded angle rotates two rows of the signed identity.
        let mut angles = Vec::new();
        for _ in 0..size * (size - 1) / 2 {
            angles.push(b.get(6)?)
        }
        for (i, row) in matrix.iter_mut().enumerate().take(size) {
            row[i] = if b.flag()? { 1. } else { -1. }
        }
        let mut angles = angles.into_iter();
        for i in 1..size {
            for j in 0..i {
                let angle = (32. - angles.next()? as f64) * std::f64::consts::PI / 64.;
                let (sin, cos) = angle.sin_cos();
                for k in 0..size {
                    let (x, y) = (matrix[j][k], matrix[i][k]);
                    matrix[j][k] = cos * x - sin * y;
                    matrix[i][k] = sin * x + cos * y;
                }
            }
        }

        Some(())
    }

    fn fixed(matrix: &mut Matrix, size: usize) -> Option<()> {
        if size == 3 {
            // Three speakers use a common signal, a difference
            // between the first two, and a third-channel residual.
            for (row, values) in
                matrix
                    .iter_mut()
                    .zip([[148., 181., 105.], [148., -181., 105.], [148., 0., -209.]])
            {
                row[..3].copy_from_slice(&values.map(|v| v / 256.));
            }
            return Some(());
        }
        // The fixed transforms use a cosine basis rounded to
        // eight fraction bits. No fixed basis above six channels.
        if size > 6 {
            return None;
        }
        for (i, row) in matrix.iter_mut().enumerate().take(size) {
            for (j, entry) in row.iter_mut().enumerate().take(size) {
                let beta = if j == 0 { 1. } else { 2. };
                let angle = std::f64::consts::PI * ((2 * i + 1) * j) as f64 / (2 * size) as f64;
                *entry = (256. * (beta / size as f64).sqrt() * angle.cos()).round() / 256.;
            }
        }

        Some(())
    }

    fn members(b: &mut Bits, remaining: &mut Vec<usize>) -> Option<Vec<usize>> {
        let mut members = Vec::new();
        if remaining.len() == 2 {
            members.append(remaining);
        } else {
            let mut next = Vec::new();
            for ch in remaining.drain(..) {
                if b.flag()? {
                    members.push(ch)
                } else {
                    next.push(ch)
                }
            }
            *remaining = next;
        }

        Some(members)
    }

    fn transform(b: &mut Bits, size: usize, mode: usize, stereo: bool) -> Option<(Matrix, bool)> {
        let mut matrix = [[0.; 8]; 8];
        let all = if size == 2 && mode < 2 {
            let gain = if stereo { 1. } else { 181. / 256. };
            matrix[0][0] = gain;
            matrix[0][1] = -gain;
            matrix[1][0] = gain;
            matrix[1][1] = gain;
            mode == 1
        } else {
            if mode == 3 {
                Self::rotate(&mut matrix, b, size)?;
            } else {
                Self::fixed(&mut matrix, size)?;
            }
            b.flag()?
        };
        Some((matrix, all))
    }

    pub(super) fn apply(
        &self,
        band: usize,
        bins: std::ops::Range<usize>,
        spectra: &mut [Vec<f64>],
        gains: &mut [[f64; 28]],
    ) {
        if self.active[band] {
            for bin in bins {
                let mut input = [0.; 8];
                for (j, &ch) in self.members.iter().enumerate() {
                    input[j] = spectra[ch][bin];
                }
                for (j, &ch) in self.members.iter().enumerate() {
                    spectra[ch][bin] = self.matrix[j].iter().zip(input).map(|(a, b)| a * b).sum();
                }
            }
        } else if self.stereo_sum {
            for gain in gains {
                gain[band] *= 1.4140625;
            }
        }
    }
    fn mode(b: &mut Bits, size: usize) -> Option<Option<usize>> {
        // US7299190B2, Fig. 25. A pair can use the same signed
        // unitary matrix as a larger group. Only the sum/difference
        // mode uses the extra stereo gain on uncoupled bands.
        let mode = if size == 2 {
            let pair = b.get(2)?;
            if pair == 2 {
                return Some(None);
            }
            pair
        } else {
            if !b.flag()? {
                return Some(None);
            }
            2 + b.get(1)?
        };
        Some(Some(mode))
    }

    pub(super) fn read(
        b: &mut Bits,
        channels: usize,
        bands: usize,
        stereo: bool,
    ) -> Option<Vec<Self>> {
        let mut remaining = (0..channels).collect::<Vec<_>>();
        let mut groups = Vec::new();
        while remaining.len() > 1 {
            let members = Self::members(b, &mut remaining)?;
            let size = members.len();
            if size == 0 {
                return None;
            }
            if size == 1 {
                continue;
            }
            let Some(mode) = Self::mode(b, size)? else {
                continue;
            };
            groups.push(Self::group(b, members, (mode, stereo), bands)?);
        }
        Some(groups)
    }
    fn group(
        b: &mut Bits,
        members: Vec<usize>,
        (mode, stereo): (usize, bool),
        bands: usize,
    ) -> Option<Self> {
        let size = members.len();
        let stereo_sum = stereo && size == 2 && mode < 2;

        let (matrix, all) = Self::transform(b, size, mode, stereo)?;
        let mut active = [all; 28];
        if !all {
            for item in &mut active[..bands] {
                *item = b.flag()?
            }
        }
        #[cfg(feature = "wma-trace")]
        if stereo && size == 2 && mode == 3 && active[..bands].contains(&true) {
            crate::wma_trace::record("pro-custom-stereo");
        }
        Some(Self {
            members,
            matrix,
            active,
            stereo_sum,
        })
    }
}

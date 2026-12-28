use super::{
    Symbols,
    residual::{Edge, Residual},
};
// AV1 section 9.3, contexts for unsplit 64x64 DC prediction blocks.
pub(super) fn tile(
    data: &[u8],
    update: bool,
    width: usize,
    height: usize,
    screen: bool,
) -> Option<Vec<u8>> {
    let mut s = Symbols::new(data, update)?;
    let mut part = [
        20137, 21547, 23078, 29566, 29837, 30261, 30524, 30892, 31724, 32768, 0,
    ];
    let mut palette = super::palette::Palette::default();
    let mut pal_above = vec![false; width / 64];
    let mut skip_cdf = [31671, 16515, 4576].map(|v| [v, 32768, 0]);
    let mut ym = [
        15588, 17027, 19338, 20218, 20682, 21110, 21825, 23244, 24189, 28165, 29093, 30466, 32768,
        0,
    ];
    let mut uv = [
        22631, 24152, 25378, 25661, 25986, 26520, 27055, 27923, 28244, 30059, 30941, 31961, 32768,
        0,
    ];
    let mut coef = Residual::default();
    let pixels = width * height;
    let mut out = vec![128u8; pixels * 3 / 2];
    let mut above = vec![false; width / 64];
    let mut top = vec![vec![Edge::default(); width / 4]; 3];
    for by in (0..height).step_by(64) {
        let mut left = [[Edge::default(); 16]; 3];
        let mut prev = false;
        let mut cache = Default::default();
        for bx in (0..width).step_by(64) {
            if s.read(&mut part)? != 0 {
                return None;
            }
            let skip = s.read(&mut skip_cdf[above[bx / 64] as usize + prev as usize])? != 0;
            above[bx / 64] = skip;
            prev = skip;
            if s.read(&mut ym)? != 0 || s.read(&mut uv)? != 0 {
                return None;
            }
            let colors = if screen {
                palette.read(&mut s, &mut pal_above[bx / 64], &mut cache)?
            } else {
                Default::default()
            };
            for plane in 0..3 {
                let p = usize::from(plane != 0);
                let w = width >> p;
                let base = [0, pixels, pixels + pixels / 4][plane];
                for j in (0..64 >> p).step_by(4) {
                    let y = (by >> p) + j;
                    for i in (0..64 >> p).step_by(4) {
                        let x = (bx >> p) + i;
                        let dst = base + y * w + x;
                        let mut sum = 0i32;
                        let mut count = 0;
                        if y > 0 {
                            for k in 0..4 {
                                sum += out[dst - w + k] as i32
                            }
                            count += 4
                        }
                        if x > 0 {
                            for k in 0..4 {
                                sum += out[dst + w * k - 1] as i32
                            }
                            count += 4
                        }
                        let dc = if count == 0 {
                            128
                        } else {
                            (sum + count / 2) / count
                        };
                        let a = &mut top[plane][x / 4];
                        let b = &mut left[plane][j / 4];
                        let diff = if skip {
                            *a = Edge::default();
                            *b = *a;
                            [0; 16]
                        } else {
                            coef.block(&mut s, p, false, a, b)?
                        };
                        for k in 0..16 {
                            let dc = colors[plane]
                                .get((j + k / 4) * (64 >> p) + i + k % 4)
                                .map_or(dc, |&v| v as i32);
                            out[dst + k / 4 * w + k % 4] = (dc + diff[k]).clamp(0, 255) as u8;
                        }
                    }
                }
            }
        }
    }
    s.finish()?;
    Some(out)
}

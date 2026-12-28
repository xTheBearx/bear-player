// ITU T.81, baseline sequential DCT, one interleaved scan with explicit tables.
pub(super) const Z: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
#[derive(Default)]
struct Table {
    counts: [u8; 16],
    symbols: Vec<u8>,
}
struct Reader<'a> {
    data: &'a [u8],
    byte: u8,
    left: u8,
}
impl Reader<'_> {
    fn bit(&mut self) -> Option<usize> {
        if self.left == 0 {
            self.byte = *self.data.first()?;
            self.data = &self.data[1..];
            if self.byte == 255 {
                self.data = self.data.strip_prefix(&[0])?
            }
            self.left = 8
        }
        self.left -= 1;
        Some(((self.byte >> self.left) & 1) as usize)
    }
    fn symbol(&mut self, t: &Table) -> Option<usize> {
        let (mut code, mut base) = (0, 0);
        for &count in &t.counts {
            code = code * 2 + self.bit()?;
            if code < count as usize {
                return Some(*t.symbols.get(base + code)? as usize);
            }
            code -= count as usize;
            base += count as usize
        }
        None
    }
    fn value(&mut self, n: usize) -> Option<i32> {
        if n == 0 {
            return Some(0);
        }
        if n > 11 {
            return None;
        }
        let mut v = 0;
        for _ in 0..n {
            v = v * 2 + self.bit()? as i32
        }
        Some(if v < 1 << (n - 1) {
            v + 1 - (1 << n)
        } else {
            v
        })
    }
}
#[derive(Default)]
struct Component {
    id: u8,
    x: usize,
    y: usize,
    q: usize,
    dc: usize,
    ac: usize,
    prev: i32,
    pixels: Vec<f32>,
}
fn word(b: &[u8]) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(..2)?.try_into().ok()?) as usize)
}
pub(super) fn transform(input: [f32; 64], matrix: &[[f32; 8]; 8]) -> [f32; 64] {
    let mut temp = [0.; 64];
    let mut out = [0.; 64];
    for y in 0..8 {
        for x in 0..8 {
            for k in 0..8 {
                temp[y * 8 + x] += input[y * 8 + k] * matrix[x][k]
            }
        }
    }
    for y in 0..8 {
        for x in 0..8 {
            for k in 0..8 {
                out[y * 8 + x] += temp[k * 8 + x] * matrix[y][k]
            }
        }
    }
    out
}
pub(super) fn decode(data: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    let mut b = data.strip_prefix(&[255, 216])?;
    let mut tables: [Table; 8] = Default::default();
    let mut quant = [None; 4];
    let mut components = vec![];
    loop {
        b = b.strip_prefix(&[255])?;
        let marker = *b.first()?;
        b = &b[1..];
        let len = word(b)?;
        let mut d = b.get(2..len)?;
        b = &b[len..];
        match marker {
            0xdb => {
                while !d.is_empty() {
                    *quant.get_mut(d[0] as usize)? = Some(d.get(1..65)?);
                    d = &d[65..]
                }
            }
            0xc4 => {
                while !d.is_empty() {
                    let id = d[0];
                    if id & 0xec != 0 {
                        return None;
                    }
                    let t = &mut tables[(id >> 4) as usize * 4 + (id & 3) as usize];
                    t.counts.copy_from_slice(d.get(1..17)?);
                    let n = t.counts.iter().map(|x| *x as usize).sum::<usize>();
                    t.symbols = d.get(17..17 + n)?.to_vec();
                    d = &d[17 + n..]
                }
            }
            0xc0 => {
                if !components.is_empty()
                    || *d.first()? != 8
                    || word(&d[1..])? != h
                    || word(&d[3..])? != w
                    || !matches!(d.get(5)?, 1 | 3)
                {
                    return None;
                }
                for a in d.get(6..6 + 3 * d[5] as usize)?.chunks_exact(3) {
                    let (x, y) = ((a[1] >> 4) as usize, (a[1] & 15) as usize);
                    if !(1..=4).contains(&x) || !(1..=4).contains(&y) {
                        return None;
                    }
                    components.push(Component {
                        id: a[0],
                        x,
                        y,
                        q: a[2] as usize,
                        pixels: vec![0.; 64 * x * y],
                        ..Default::default()
                    })
                }
            }
            0xda => {
                if components.is_empty() || *d.first()? as usize != components.len() {
                    return None;
                }
                for (i, c) in components.iter_mut().enumerate() {
                    if *d.get(1 + i * 2)? != c.id {
                        return None;
                    }
                    let tab = *d.get(2 + i * 2)?;
                    c.dc = (tab >> 4) as usize;
                    c.ac = 4 + (tab & 15) as usize;
                    if c.dc > 3 || c.ac > 7 {
                        return None;
                    }
                }
                if d.get(1 + 2 * components.len()..)? != [0, 63, 0] {
                    return None;
                }
                break;
            }
            0xe0..=0xef | 0xfe => (),
            _ => return None,
        }
    }
    let matrix = basis();
    let mut r = Reader {
        data: b,
        byte: 0,
        left: 0,
    };
    let mx = components.iter().map(|c| c.x).max()?;
    let my = components.iter().map(|c| c.y).max()?;
    let mut result = vec![0; w * h * 3];
    for top in (0..h).step_by(my * 8) {
        for left in (0..w).step_by(mx * 8) {
            for c in &mut components {
                let q = quant.get(c.q)?.as_ref()?;
                for by in 0..c.y {
                    for bx in 0..c.x {
                        let mut coeff = [0.; 64];
                        let n = r.symbol(&tables[c.dc])?;
                        c.prev = c.prev.checked_add(r.value(n)?)?;
                        coeff[0] = c.prev as f32 * q[0] as f32;
                        let mut i = 1;
                        while i < 64 {
                            let token = r.symbol(&tables[c.ac])?;
                            if token == 0 {
                                break;
                            }
                            if token == 240 {
                                i += 16;
                                continue;
                            }
                            i += token >> 4;
                            if i >= 64 || token & 15 == 0 {
                                return None;
                            }
                            coeff[Z[i]] = r.value(token & 15)? as f32 * q[i] as f32;
                            i += 1
                        }
                        let block = transform(coeff, &matrix);
                        for j in 0..8 {
                            let start = (by * 8 + j) * 8 * c.x + bx * 8;
                            c.pixels[start..start + 8].copy_from_slice(&block[j * 8..j * 8 + 8])
                        }
                    }
                }
            }
            for y in 0..(h - top).min(my * 8) {
                for x in 0..(w - left).min(mx * 8) {
                    let mut vals = [0.; 3];
                    for (i, c) in components.iter().enumerate() {
                        vals[i] = c.pixels[(y * c.y / my) * 8 * c.x + x * c.x / mx]
                    }
                    let [l, u, v] = vals;
                    let l = l + 128.;
                    let p = ((top + y) * w + left + x) * 3;
                    result[p..p + 3].copy_from_slice(
                        &[
                            l + 1.402 * v,
                            l - 0.344136 * u - 0.714136 * v,
                            l + 1.772 * u,
                        ]
                        .map(|n| n.round() as u8),
                    )
                }
            }
        }
    }
    Some(result)
}

pub(super) fn basis() -> [[f32; 8]; 8] {
    std::array::from_fn(|x| {
        std::array::from_fn(|u| {
            if u == 0 {
                0.5 / 2f32.sqrt()
            } else {
                0.5 * ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.).cos()
            }
        })
    })
}

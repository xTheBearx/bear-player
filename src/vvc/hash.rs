// Picture checksums sent for testing, H.274 8.6.
use super::picture::*;
#[derive(Clone, Debug)]
pub struct Checksum {
    kind: u8,
    single: bool,
    data: Vec<u8>,
}
#[derive(Clone, Debug)]
pub struct Outcome {
    pub poc: i32,
    pub broken: bool,
    /// Which components match, if a checksum was sent.
    pub equal: Option<Vec<bool>>,
}
impl Checksum {
    pub fn parse(b: &[u8]) -> Option<Self> {
        let mut i = 0;
        while i + 2 < b.len() {
            let mut code = [0; 2];
            for v in &mut code {
                loop {
                    let n = *b.get(i)?;
                    i += 1;
                    *v += n as usize;
                    if n != 255 {
                        break;
                    }
                }
            }
            let body = b.get(i..i + code[1])?;
            if code[0] == 132 {
                return Some(Self {
                    kind: *body.first()?,
                    single: body.get(1)? & 128 != 0,
                    data: body[2..].to_vec(),
                });
            }
            i += code[1]
        }
        None
    }
    pub fn compare(&self, c: &Canvas) -> Vec<bool> {
        let size = [16, 2, 4][self.kind.min(2) as usize];
        let count = if self.single { 1 } else { c.planes.len() };
        (0..count)
            .map(|i| self.data.get(i * size..(i + 1) * size) == Some(&sum(self.kind, c, i)))
            .collect()
    }
}
fn sum(kind: u8, c: &Canvas, i: usize) -> Vec<u8> {
    let p = &c.planes[i];
    let two = c.depth > 8;
    let bytes = |v: u16| [v as u8, (v >> 8) as u8].into_iter().take(1 + two as usize);
    match kind {
        0 => {
            let mut all = Vec::with_capacity(p.data.len() * 2);
            all.extend(p.data.iter().flat_map(|&v| bytes(v)));
            md5(all).to_vec()
        }
        1 => {
            let mut crc = 0xffffu32;
            for v in p.data.iter().flat_map(|&v| bytes(v)) {
                for bit in (0..8).rev() {
                    let top = crc >> 15 & 1;
                    crc = (crc << 1 | (v as u32 >> bit & 1)) & 0xffff;
                    crc ^= 0x1021 * top
                }
            }
            for _ in 0..16 {
                let top = crc >> 15 & 1;
                crc = crc << 1 & 0xffff ^ 0x1021 * top
            }
            (crc as u16).to_be_bytes().to_vec()
        }
        _ => {
            let mut sum = 0u32;
            for (y, row) in p.data.chunks(p.stride).enumerate() {
                for (x, &v) in row.iter().enumerate() {
                    let mask = ((x & 255) ^ (y & 255) ^ (x >> 8) ^ (y >> 8)) as u8;
                    for b in bytes(v) {
                        sum = sum.wrapping_add((b ^ mask) as u32)
                    }
                }
            }
            sum.to_be_bytes().to_vec()
        }
    }
}
pub fn md5(mut b: Vec<u8>) -> [u8; 16] {
    const TURN: [[u32; 4]; 4] = [
        [7, 12, 17, 22],
        [5, 9, 14, 20],
        [4, 11, 16, 23],
        [6, 10, 15, 21],
    ];
    let bits = b.len() as u64 * 8;
    b.push(128);
    while b.len() % 64 != 56 {
        b.push(0)
    }
    b.extend(bits.to_le_bytes());
    let add: [u32; 64] =
        std::array::from_fn(|i| (((i + 1) as f64).sin().abs() * 4294967296.0) as u32);
    let mut s = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    for part in b.chunks_exact(64) {
        let w: [u32; 16] =
            std::array::from_fn(|i| u32::from_le_bytes(part[i * 4..][..4].try_into().unwrap()));
        let [mut a, mut b, mut c, mut d] = s;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => (b & c | !b & d, i),
                1 => (d & b | !d & c, (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), 7 * i % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(add[i]).wrapping_add(w[g]);
            (a, d, c) = (d, c, b);
            b = b.wrapping_add(f.rotate_left(TURN[i / 16][i % 4]))
        }
        for (s, v) in s.iter_mut().zip([a, b, c, d]) {
            *s = s.wrapping_add(v)
        }
    }
    let mut out = [0; 16];
    for (o, v) in out.chunks_exact_mut(4).zip(s) {
        o.copy_from_slice(&v.to_le_bytes())
    }
    out
}
#[test]
fn md5_of_known_text() {
    let sum = md5(b"message digest".to_vec());
    assert_eq!(sum[..4], [0xf9, 0x6b, 0x69, 0x7d]);
}

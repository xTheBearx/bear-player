// Checksums of reconstructed planes for HEVC and VVC conformance.
pub fn sum(kind: u8, pixels: &[u16], stride: usize, depth: usize) -> Vec<u8> {
    let count = 1 + usize::from(depth > 8);
    let bytes = |v: u16| v.to_le_bytes().into_iter().take(count);
    match kind {
        0 => {
            let mut data = Vec::with_capacity(pixels.len() * count);
            data.extend(pixels.iter().copied().flat_map(bytes));
            md5(data).to_vec()
        }
        1 => crc(pixels.iter().copied().flat_map(bytes))
            .to_be_bytes()
            .to_vec(),
        _ => checksum(pixels, stride, count).to_be_bytes().to_vec(),
    }
}

fn checksum(pixels: &[u16], stride: usize, count: usize) -> u32 {
    let mut sum = 0u32;
    for (y, row) in pixels.chunks(stride).enumerate() {
        for (x, &v) in row.iter().enumerate() {
            let mask = (x ^ y ^ (x >> 8) ^ (y >> 8)) as u8;
            for b in v.to_le_bytes().into_iter().take(count) {
                sum = sum.wrapping_add((b ^ mask) as u32)
            }
        }
    }
    sum
}

fn crc(data: impl Iterator<Item = u8>) -> u16 {
    let mut crc = 0xffffu16;
    for v in data.chain([0, 0]) {
        for bit in (0..8).rev() {
            let top = crc >> 15;
            crc = (crc << 1 | (v as u16 >> bit & 1)) ^ (0x1021 * top);
        }
    }
    crc
}

fn md5(mut b: Vec<u8>) -> [u8; 16] {
    let bits = b.len() as u64 * 8;
    b.push(128);
    while b.len() % 64 != 56 {
        b.push(0)
    }
    b.extend(bits.to_le_bytes());
    let add: [u32; 64] = std::array::from_fn(|i| {
        let angle = (i + 1) as f64;
        (angle.sin().abs() * 4294967296.0) as u32
    });
    let mut s = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    for part in b.as_chunks::<64>().0 {
        block(&mut s, part, &add)
    }
    let mut out = [0; 16];
    for (o, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(s) {
        *o = v.to_le_bytes()
    }
    out
}

fn block(s: &mut [u32; 4], part: &[u8], add: &[u32; 64]) {
    const TURN: [[u32; 4]; 4] = [
        [7, 12, 17, 22],
        [5, 9, 14, 20],
        [4, 11, 16, 23],
        [6, 10, 15, 21],
    ];
    let words = part.as_chunks::<4>().0;
    let w: [u32; 16] = std::array::from_fn(|i| u32::from_le_bytes(words[i]));
    let [mut a, mut b, mut c, mut d] = *s;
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

#[test]
fn md5_of_known_text() {
    let sum = md5(b"message digest".to_vec());
    assert_eq!(sum[..4], [0xf9, 0x6b, 0x69, 0x7d]);
}

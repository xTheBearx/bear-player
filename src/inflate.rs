// RFC 1951. Bytes pack low bit first. Canonical Huffman codes themselves
// arrive most significant bit first, so the two readers are distinct.
pub(super) struct Reader<'a> {
    pub bytes: &'a [u8],
    pub bit: usize,
}
impl Reader<'_> {
    pub fn get(&mut self, n: usize) -> Option<usize> {
        let mut v = 0;
        for j in 0..n {
            v |= ((self.bytes.get(self.bit / 8)? >> (self.bit % 8)) as usize & 1) << j;
            self.bit += 1;
        }
        Some(v)
    }
}
struct Codes {
    count: [usize; 16],
    symbols: Vec<usize>,
}
impl Codes {
    fn new(lengths: &[usize]) -> Option<Self> {
        let mut count = [0; 16];
        let mut symbols = vec![];
        let mut left = 1i32;
        for (len, frequency) in count.iter_mut().enumerate().skip(1) {
            for (s, &l) in lengths.iter().enumerate() {
                if l == len {
                    *frequency += 1;
                    symbols.push(s)
                }
            }
            left = left * 2 - *frequency as i32;
            if left < 0 {
                return None;
            }
        }
        Some(Self { count, symbols })
    }
    fn read(&self, r: &mut Reader) -> Option<usize> {
        let (mut code, mut base, mut first) = (0, 0, 0);
        for &n in &self.count[1..] {
            code = code * 2 + r.get(1)?;
            if code < first + n {
                return self.symbols.get(base + code - first).copied();
            }
            base += n;
            first = (first + n) * 2;
        }
        None
    }
}
fn code_lengths(r: &mut Reader, nc: usize) -> Option<Codes> {
    let mut sizes = [0; 19];
    for &i in &[
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ][..nc]
    {
        sizes[i] = r.get(3)?
    }
    Codes::new(&sizes)
}
fn dynamic(r: &mut Reader) -> Option<(Codes, Codes)> {
    let nl = 257 + r.get(5)?;
    let nd = 1 + r.get(5)?;
    let nc = 4 + r.get(4)?;
    if nl > 286 {
        return None;
    }
    let tree = code_lengths(r, nc)?;
    let mut lens = vec![];
    while lens.len() < nl + nd {
        let (v, n) = match tree.read(r)? {
            16 => (*lens.last()?, 3 + r.get(2)?),
            17 => (0, 3 + r.get(3)?),
            18 => (0, 11 + r.get(7)?),
            v => (v, 1),
        };
        if lens.len() + n > nl + nd {
            return None;
        }
        lens.resize(lens.len() + n, v)
    }
    if lens[256] == 0 {
        return None;
    }
    Some((Codes::new(&lens[..nl])?, Codes::new(&lens[nl..])?))
}
pub(super) fn unpack(data: &[u8], size: usize) -> Option<Vec<u8>> {
    expand(data, size).filter(|out| out.len() == size)
}

fn stored(r: &mut Reader, out: &mut Vec<u8>, size: usize) -> Option<()> {
    r.bit = r.bit.next_multiple_of(8);
    let n = r.get(16)?;
    if n ^ r.get(16)? != 65535 || out.len() + n > size {
        return None;
    }
    out.extend_from_slice(r.bytes.get(r.bit / 8..r.bit / 8 + n)?);
    r.bit += 8 * n;
    Some(())
}
/// Unpack data of unknown size up to a limit.
pub(super) fn expand(data: &[u8], size: usize) -> Option<Vec<u8>> {
    if data.len() < 6
        || data[0] & 15 != 8
        || data[0] >> 4 > 7
        || data[1] & 32 != 0
        || u16::from_be_bytes([data[0], data[1]]) % 31 != 0
    {
        return None;
    }
    let mut r = Reader {
        bytes: &data[2..data.len() - 4],
        bit: 0,
    };
    let mut out = Vec::with_capacity(size.min(1 << 20));
    loop {
        let last = r.get(1)?;
        let kind = r.get(2)?;
        if kind == 0 {
            stored(&mut r, &mut out, size)?;
        } else {
            compressed(&mut r, kind, &mut out, size)?;
        }
        if last != 0 {
            break;
        }
    }
    (r.bit.div_ceil(8) == r.bytes.len()
        && super::png::adler(&out) == u32::from_be_bytes(data[data.len() - 4..].try_into().ok()?))
    .then_some(out)
}

fn compressed(r: &mut Reader, kind: usize, out: &mut Vec<u8>, size: usize) -> Option<()> {
    let (lit, dist) = match kind {
        1 => {
            let mut lens = [8; 288];
            lens[144..256].fill(9);
            lens[256..280].fill(7);
            (Codes::new(&lens)?, Codes::new(&[5; 32])?)
        }
        2 => dynamic(r)?,
        _ => return None,
    };
    loop {
        match lit.read(r)? {
            v @ 0..=255 => {
                if out.len() >= size {
                    return None;
                }
                out.push(v as u8)
            }
            256 => break,
            v @ 257..=285 => {
                copy_match(r, &dist, v - 257, (out, size))?;
            }
            _ => return None,
        }
    }

    Some(())
}

fn copy_match(
    r: &mut Reader,
    dist: &Codes,
    i: usize,
    (out, size): (&mut Vec<u8>, usize),
) -> Option<()> {
    let n = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ][i] + r.get(if i == 28 {
        0
    } else {
        (i / 4).saturating_sub(1)
    })?;
    let d = distance(r, dist)?;
    if d > out.len() || out.len() + n > size {
        return None;
    }
    for _ in 0..n {
        out.push(out[out.len() - d]);
    }

    Some(())
}

fn distance(r: &mut Reader, dist: &Codes) -> Option<usize> {
    let k = dist.read(r)?;
    if k >= 30 {
        return None;
    }
    let bits = (k / 2).saturating_sub(1);
    let d = if k < 4 {
        k + 1
    } else {
        1 + ((2 + (k & 1)) << bits) + r.get(bits)?
    };
    Some(d)
}

#[test]
fn matches_respect_overlap_output_limit_and_checksum() {
    let source = b"abcabcabcabcabcabc";
    let mut data: [u8; 13] = [120, 156, 75, 76, 74, 78, 68, 69, 0, 65, 124, 6, 229];
    assert_eq!(
        expand(&data, source.len()).as_deref(),
        Some(source.as_slice())
    );
    assert!(expand(&data, source.len() - 1).is_none());
    *data.last_mut().unwrap() ^= 1;
    assert!(expand(&data, source.len()).is_none());
}

#[test]
fn stored_blocks_consume_padding_and_validate_length_complement() {
    let mut r = Reader {
        bytes: &[255, 2, 0, 253, 255, 10, 20],
        bit: 3,
    };
    let mut out = vec![];
    assert_eq!(stored(&mut r, &mut out, 2), Some(()));
    assert_eq!(out, [10, 20]);
    assert_eq!(r.bit, 56);
    let mut bad = Reader {
        bytes: &[2, 0, 252, 255, 1, 2],
        bit: 0,
    };
    assert_eq!(stored(&mut bad, &mut out, 4), None);
    assert_eq!(out, [10, 20]);
}

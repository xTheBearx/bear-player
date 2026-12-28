// Bit reader over an unescaped payload. The buffer ends with zero padding, so
// a load may pass the last bit. Callers compare `pos` with `end` once per
// macroblock instead of checking every element.
pub const PAD: usize = 16;

/// Remove emulation prevention bytes and append padding.
pub fn unescape(nal: &[u8], out: &mut Vec<u8>) {
    out.clear();
    out.reserve(nal.len() + PAD);
    let (mut from, mut i) = (0, 2);
    while i < nal.len() {
        if nal[i] > 3 {
            // None of the next two bytes can end a 0, 0, 3 sequence.
            i += 3
        } else if nal[i] == 3 && nal[i - 1] == 0 && nal[i - 2] == 0 {
            out.extend_from_slice(&nal[from..i]);
            from = i + 1;
            i += 3
        } else {
            i += 1
        }
    }
    out.extend_from_slice(&nal[from.min(nal.len())..]);
    out.resize(out.len() + PAD, 0);
}

#[derive(Clone, Copy)]
pub struct Reader<'a> {
    pub data: &'a [u8],
    pub pos: usize,
    /// Position of the stop bit.
    pub end: usize,
}
impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        let end = data
            .iter()
            .rposition(|&b| b != 0)
            .map_or(0, |i| i * 8 + 7 - data[i].trailing_zeros() as usize);
        Self { data, pos: 0, end }
    }
    /// The next bits, left aligned. At least 57 are valid.
    #[inline(always)]
    pub fn word(&self) -> u64 {
        match self.data.get(self.pos / 8..self.pos / 8 + 8) {
            Some(b) => u64::from_be_bytes(b.try_into().unwrap()) << (self.pos % 8),
            None => 0,
        }
    }
    #[inline(always)]
    pub fn get(&mut self, n: usize) -> u32 {
        debug_assert!(n <= 32);
        let v = (self.word() >> 1 >> (63 - n)) as u32;
        self.pos += n;
        v
    }
    #[inline(always)]
    pub fn flag(&mut self) -> bool {
        self.get(1) != 0
    }
    /// Unsigned Exp-Golomb code. Values above 2^28 - 2 never occur.
    #[inline(always)]
    pub fn ue(&mut self) -> u32 {
        let word = self.word();
        let n = word.leading_zeros() as usize;
        if n > 28 {
            // All-ones values stay legal for 32-bit fields. Others fail range checks.
            self.pos += 2 * n.min(32) + 1;
            return u32::MAX;
        }
        self.pos += 2 * n + 1;
        (word >> (63 - 2 * n)) as u32 - 1
    }
    #[inline(always)]
    pub fn se(&mut self) -> i32 {
        let v = self.ue().min(1 << 30);
        if v & 1 == 0 {
            -((v >> 1) as i32)
        } else {
            (v >> 1) as i32 + 1
        }
    }
    pub fn over(&self) -> bool {
        self.pos > self.end
    }
    pub fn more(&self) -> bool {
        self.pos < self.end
    }
}

#[test]
fn escaped_payload() {
    let mut out = vec![];
    unescape(&[0, 0, 3, 1, 0, 0, 3, 0, 0, 3, 3, 9], &mut out);
    assert_eq!(out[..out.len() - PAD], [0, 0, 1, 0, 0, 0, 0, 3, 9]);
    unescape(&[5], &mut out);
    assert_eq!(out[..1], [5]);
    // 1, 010, 011, 00100, then the stop bit.
    let mut data = vec![0b1010_0110, 0b0100_1000];
    data.resize(2 + PAD, 0);
    let mut r = Reader::new(&data);
    assert_eq!([r.ue(), r.ue(), r.ue(), r.ue()], [0, 1, 2, 3]);
    assert!(!r.more() && !r.over());
}

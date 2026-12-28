pub(crate) struct Bool<'a> {
    data: &'a [u8],
    pos: usize,
    range: u32,
    value: u32,
}
impl<'a> Bool<'a> {
    pub fn new(data: &'a [u8]) -> Option<Self> {
        Some(Self {
            data,
            pos: 8,
            range: 255,
            value: *data.first()? as u32,
        })
    }
    pub fn bit(&mut self, p: u8) -> Option<bool> {
        let cut = 1 + ((self.range - 1) * p as u32 >> 8);
        let yes = self.value >= cut;
        if yes {
            self.value -= cut;
            self.range -= cut
        } else {
            self.range = cut
        }
        while self.range < 128 {
            self.range *= 2;
            if self.pos >= self.data.len() * 8 + 8 {
                return None;
            }
            self.value = self.value * 2
                + ((self.data.get(self.pos / 8).copied().unwrap_or(0) >> (7 - self.pos % 8)) & 1)
                    as u32;
            self.pos += 1
        }
        Some(yes)
    }
    pub fn flag(&mut self) -> Option<bool> {
        self.bit(128)
    }
    pub fn take(&mut self, n: usize) -> Option<usize> {
        let mut x = 0;
        for _ in 0..n {
            x = x * 2 + self.flag()? as usize
        }
        Some(x)
    }
    pub fn signed(&mut self, n: usize) -> Option<i32> {
        let x = self.take(n)? as i32;
        Some(if self.flag()? { -x } else { x })
    }
    pub fn tree(&mut self, t: &[i8], p: &[u8]) -> Option<usize> {
        let mut i = 0;
        loop {
            let v = t[i + self.bit(p[i / 2])? as usize];
            if v <= 0 {
                return Some((-v) as usize);
            }
            i = v as usize
        }
    }
}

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
    fn number(b: &[u8], i: &mut usize) -> Option<usize> {
        let mut v = 0;
        loop {
            let n = *b.get(*i)?;
            *i += 1;
            v += n as usize;
            if n != 255 {
                return Some(v);
            }
        }
    }
    pub fn parse(b: &[u8]) -> Option<Self> {
        let mut i = 0;
        while i + 2 < b.len() {
            let code = [Self::number(b, &mut i)?, Self::number(b, &mut i)?];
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
    crate::picture_digest::sum(kind, &p.data, p.stride, c.depth)
}

#[test]
fn checksum_skips_extended_payload_and_rejects_truncated_number() {
    let mut data = vec![3, 255, 1];
    data.resize(259, 0);
    data.extend([132, 4, 1, 128, 47, 57]);
    let sum = Checksum::parse(&data).unwrap();
    assert!(sum.single);
    assert_eq!(sum.data, [47, 57]);
    assert!(Checksum::parse(&[255, 255, 255]).is_none());
}

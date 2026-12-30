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
    crate::picture_digest::sum(kind, &p.data, p.stride, c.depth)
}

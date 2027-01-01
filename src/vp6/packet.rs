//! VP6 frame headers, coefficient partitions and filter signaling.
use super::*;

struct Header<'a> {
    key: bool,
    quality: usize,
    second: Option<usize>,
    payload: &'a [u8],
}

impl Decoder {
    fn key_dimensions(&mut self, b: &[u8]) -> Option<()> {
        let (rows, cols) = (*b.first()? as usize, *b.get(1)? as usize);
        if rows * cols == 0 {
            return None;
        }
        if [cols, rows] != [self.cols, self.rows] {
            [self.cols, self.rows] = [cols, rows];
            self.motion = vec![(INTRA, [0; 2]); cols * rows];
            self.above = vec![[NOTHING; 4]; cols];
            // Pictures of the old size must not be written again.
            self.spare = None;
            self.reset()
        }
        Some(())
    }

    fn check_version<'a>(&mut self, mut b: &'a [u8], key: bool) -> Option<&'a [u8]> {
        if key {
            let v = *b.first()?;
            if v >> 3 > 8 || v & 1 != 0 {
                // Interlaced pictures are not known to exist.
                self.reset();
                return None;
            }
            self.version = v >> 3;
            self.choice = v & 6 != 0;
            b = &b[1..]
        } else if self.last.is_none() {
            return None;
        }

        Some(b)
    }

    fn read_header<'a>(&mut self, data: &'a [u8]) -> Option<Header<'a>> {
        let first = *data.first()?;
        let key = first & 128 == 0;
        let quality = (first >> 1 & 63) as usize;

        let mut b = self.check_version(&data[1..], key)?;
        // The coefficients may have a part of their own.
        let mut second = None;
        if first & 1 != 0 || !self.choice {
            let at = u16::from_be_bytes([*b.first()?, *b.get(1)?]) as usize;
            second = Some(at).filter(|&n| n != 2);
            b = &b[2..]
        }
        if key {
            self.key_dimensions(b)?;
            b = b.get(4..)?
        }
        if b.is_empty() {
            return None;
        }
        Some(Header {
            key,
            quality,
            second,
            payload: b,
        })
    }

    fn prediction(&mut self, r: &mut Reader, key: bool) -> bool {
        let mut golden = key;
        let mut choose = key && self.choice;
        if key {
            r.take(2);
        } else {
            golden = r.flag();
            if self.choice {
                self.smooth = r.flag();
                if self.smooth {
                    r.flag();
                }
                choose = self.version > 7 && r.flag()
            }
        }
        if choose {
            self.choose(r)
        }
        golden
    }

    fn coefficients<'a>(&self, data: &'a [u8], second: Option<usize>, huffman: bool) -> Source<'a> {
        match second {
            None => Source::Shared,
            Some(n) => {
                let part = data.get(n..).unwrap_or_default();
                if huffman {
                    Source::Huffman(Bits::new(part), Box::new(Codes::new(&self.models)))
                } else {
                    Source::Apart(Reader::new(part))
                }
            }
        }
    }

    pub fn packet(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        if data.is_empty() {
            return Some(());
        }
        let data = self.form.body(data)?;
        let Header {
            key,
            quality,
            second,
            payload,
        } = self.read_header(data)?;
        let mut r = Reader::new(payload);
        let golden = self.prediction(&mut r, key);
        let huffman = r.flag();

        let source = self.coefficients(data, second, huffman);
        self.frame(r, source, key, quality);
        let done = self.last.clone()?;
        if golden {
            self.golden = Some(done.clone())
        }
        self.show(m, &done)
    }
    /// Read how to interpolate.
    fn choose(&mut self, r: &mut Reader) {
        let f = &mut self.filter;
        if r.flag() {
            f.mode = 2;
            f.flat = (r.take(5) as i32) << if self.version < 8 { 5 } else { 0 };
            f.longest = 2 << r.take(3)
        } else {
            f.mode = r.flag() as u8
        }
        f.set = if self.version > 7 { r.take(4) } else { 16 }
    }
}

#[test]
fn shared_and_separate_partitions_preserve_header_offsets() {
    let mut d = Decoder::new(Form::Flash, [48, 32], &[]);
    let mut data = [21, 66, 0, 2, 2, 3, 2, 3, 17, 18, 19];
    for end in 0..=8 {
        assert!(d.read_header(&data[..end]).is_none());
    }
    let header = d.read_header(&data).unwrap();
    assert_eq!(header.second, None);
    assert_eq!(header.quality, 10);
    assert_eq!(header.payload, &[17, 18, 19]);
    assert_eq!((d.cols, d.rows), (3, 2));
    data[3] = 10;
    assert_eq!(d.read_header(&data).unwrap().second, Some(10));
    data[1] |= 1;
    assert!(d.read_header(&data).is_none());
}

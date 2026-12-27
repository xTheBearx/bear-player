// RGB8 noninterlaced PNG with a zlib stream of stored DEFLATE blocks.
use std::io::{self, Write};
fn crc(data: impl Iterator<Item = u8>) -> u32 {
    let mut c = !0u32;
    for b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(c & 1));
        }
    }
    !c
}
fn adler(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &v in chunk {
            a += v as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}
fn chunk(out: &mut impl Write, tag: &[u8; 4], data: &[u8]) -> io::Result<()> {
    out.write_all(&(data.len() as u32).to_be_bytes())?;
    out.write_all(tag)?;
    out.write_all(data)?;
    out.write_all(&crc(tag.iter().chain(data).copied()).to_be_bytes())
}
pub fn encode(mut out: impl Write, w: usize, h: usize, rgb: &[u8]) -> io::Result<()> {
    if w == 0 || h == 0 || w > 8192 || h > 8192 || rgb.len() != 3 * w * h {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    out.write_all(b"\x89PNG\r\n\x1a\n")?;
    let mut header = [0; 13];
    header[..4].copy_from_slice(&(w as u32).to_be_bytes());
    header[4..8].copy_from_slice(&(h as u32).to_be_bytes());
    header[8] = 8;
    header[9] = 2;
    chunk(&mut out, b"IHDR", &header)?;
    let mut data = Vec::with_capacity(rgb.len() + h);
    for row in rgb.chunks_exact(3 * w) {
        data.push(0);
        data.extend_from_slice(row);
    }
    let mut blocks = data.chunks(65535).peekable();
    let mut block = Vec::with_capacity(65548);
    block.extend([120, 1]);
    while let Some(bytes) = blocks.next() {
        let last = blocks.peek().is_none();
        block.push(last as u8);
        let n = bytes.len() as u16;
        block.extend(n.to_le_bytes());
        block.extend((!n).to_le_bytes());
        block.extend(bytes);
        if last {
            block.extend(adler(&data).to_be_bytes())
        }
        chunk(&mut out, b"IDAT", &block)?;
        block.clear();
    }
    chunk(&mut out, b"IEND", &[])?;
    out.flush()
}
#[test]
fn checksums() {
    assert_eq!(crc(b"123456789".iter().copied()), 0xcbf43926);
    assert_eq!(adler(b"Wikipedia"), 0x11e60398);
    let mut out = vec![];
    encode(&mut out, 257, 100, &[255; 77100]).unwrap();
    assert_eq!(&out[out.len() - 4..], &[174, 66, 96, 130]);
}

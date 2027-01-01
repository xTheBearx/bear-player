//! Verify PNG chunks and save RGB, transparent and high-precision frames.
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
/// The decoder may finish as soon as the last pixels are available.
/// Verify every chunk up to and including IEND before accepting the image.
pub(crate) fn verify(data: &[u8]) -> Option<()> {
    let mut bytes = data.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    loop {
        crate::index::active()?;
        let len = crate::binary::be(bytes, 0)?;
        let payload = bytes.get(4..8 + len)?;
        let expected = crate::binary::be(bytes, 8 + len)? as u32;
        if crc(payload.iter().copied()) != expected {
            return None;
        }
        if payload.starts_with(b"IEND") {
            return (len == 0).then_some(());
        }
        bytes = bytes.get(12 + len..)?;
    }
}

pub(super) fn adler(data: &[u8]) -> u32 {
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
/// Write one PNG from packed RGB8 rows, ordered top to bottom. Both dimensions
/// must be between 1 and 8,192 pixels and the buffer must contain exactly three
/// bytes per pixel. Invalid input fails before writing. An I/O error may leave
/// partial output.
///
/// ```
/// let mut png = Vec::new();
/// bear_player::png::encode(&mut png, 1, 1, &[30, 80, 150])?;
/// assert!(png.starts_with(b"\x89PNG"));
/// # Ok::<(), std::io::Error>(())
/// ```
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
    write_blocks(&mut out, &data)?;
    chunk(&mut out, b"IEND", &[])?;
    out.flush()
}

fn write_blocks(out: &mut impl Write, data: &[u8]) -> io::Result<()> {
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
            block.extend(adler(data).to_be_bytes())
        }
        chunk(out, b"IDAT", &block)?;
        block.clear();
    }
    Ok(())
}
#[test]
fn checksums() {
    assert_eq!(crc(b"123456789".iter().copied()), 0xcbf43926);
    assert_eq!(adler(b"Wikipedia"), 0x11e60398);
    let mut out = vec![];
    encode(&mut out, 257, 100, &[255; 77100]).unwrap();
    assert_eq!(&out[out.len() - 4..], &[174, 66, 96, 130]);
}

#[test]
fn roundtrip() {
    let pixels = (0..(257 * 100 * 3))
        .map(|i| (i * 139) as u8)
        .collect::<Vec<_>>();
    let mut out = vec![];
    encode(&mut out, 257, 100, &pixels).unwrap();
    let m = crate::Media::decode(&out).unwrap();
    assert_eq!(m.frames[0], pixels);
    out[50] ^= 1;
    assert!(crate::Media::decode(&out).is_none());
}

/// Export a picture's straight alpha and normalized samples, without the
/// display background. Stream one row at a time even for large photos.
pub fn encode_photo(
    out: impl Write,
    (w, h): (usize, usize),
    rgb: &[u8],
    photo: &crate::photos::Photo,
) -> io::Result<()> {
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let deep = photo.depth > 8;
    if !deep && photo.alpha.is_empty() {
        return encode(out, w, h, rgb);
    }
    use png_codec::BitDepth::{Eight, Sixteen};
    use png_codec::{ColorType, Encoder};
    let mut header = Encoder::new(out, w as u32, h as u32);
    header.set_color(ColorType::Rgba);
    header.set_depth(if deep { Sixteen } else { Eight });
    let mut writer = header.write_header()?;
    let mut stream = writer.stream_writer()?;
    if deep {
        write_words(&mut stream, (w, h), &photo.rgba16)?;
    } else {
        write_alpha(&mut stream, (w, h), rgb, &photo.alpha)?;
    }
    stream.finish()?;
    writer.finish()?;
    Ok(())
}

fn write_words(
    output: &mut impl Write,
    (width, height): (usize, usize),
    samples: &[u16],
) -> io::Result<()> {
    if samples.len() != 4 * width * height {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut row = Vec::with_capacity(width * 8);
    for words in samples.chunks_exact(width * 4) {
        row.clear();
        row.extend(words.iter().flat_map(|s| s.to_be_bytes()));
        output.write_all(&row)?;
    }
    Ok(())
}

fn write_alpha(
    out: &mut impl Write,
    (w, h): (usize, usize),
    rgb: &[u8],
    alpha: &[u8],
) -> io::Result<()> {
    if rgb.len() != 3 * w * h || alpha.len() != w * h {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut row = Vec::with_capacity(w * 4);
    for y in 0..h {
        row.clear();
        for (i, &a) in alpha.iter().enumerate().skip(y * w).take(w) {
            row.extend_from_slice(&rgb[3 * i..3 * i + 3]);
            row.push(a);
        }
        out.write_all(&row)?;
    }
    Ok(())
}

#[test]
fn exported_photos_keep_transparency_and_word_precision() {
    let rgb = [21, 44, 55, 19, 25, 27];
    let words = [1234, 1235, 1236, 256, 0, 65535, 0, 65535];
    for depth in [8, 16] {
        let mut out = vec![];
        let mut photo = crate::photos::Photo {
            depth,
            alpha: vec![1, 255],
            ..Default::default()
        };
        if depth == 16 {
            photo.rgba16 = words.into();
        }
        encode_photo(&mut out, (2, 1), &rgb, &photo).unwrap();
        let decoded = crate::Media::decode(&out).unwrap();
        assert_eq!(decoded.photo.as_ref(), Some(&photo));
        if depth == 8 {
            assert_eq!(decoded.frames[0], rgb);
        }
    }
}

#[test]
fn stored_blocks_split_after_65535_bytes() {
    let mut out = vec![];
    write_blocks(&mut out, &vec![0; 65536]).unwrap();
    assert_eq!(&out[8..15], &[120, 1, 0, 255, 255, 0, 0]);
    let second = 8 + 7 + 65535 + 4;
    assert_eq!(&out[second + 8..second + 13], &[1, 1, 0, 254, 255]);
}

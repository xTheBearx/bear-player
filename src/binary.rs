//! Read integer fields and bounded container chunks without owning a decoder.
pub(crate) const LIMIT: usize = 512 * 1024 * 1024;
pub(crate) fn le(b: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(p..)?.get(..4)?.try_into().ok()?) as usize)
}
pub(crate) fn be(b: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_be_bytes(b.get(p..)?.get(..4)?.try_into().ok()?) as usize)
}
// WAVEFORMATEXTENSIBLE wraps the codec tag in a subtype GUID. Keep
// codec-specific bytes after the 22-byte extension, including WMA flags.
pub(crate) fn wave_format(f: &[u8]) -> Option<std::borrow::Cow<'_, [u8]>> {
    if short(f, 0)? != 0xfffe {
        return Some(std::borrow::Cow::Borrowed(f));
    }
    let extra = short(f, 16)?.checked_sub(22)?;
    if f.get(26..40)? != [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] {
        return None;
    }
    let mut fmt = f[..18].to_vec();
    fmt[..2].copy_from_slice(&f[24..26]);
    fmt[16..18].copy_from_slice(&(extra as u16).to_le_bytes());
    fmt.extend_from_slice(f.get(40..40 + extra)?);
    Some(std::borrow::Cow::Owned(fmt))
}

#[test]
fn extended_wave_subtype_preserves_private_data() {
    let mut header = [0u8; 58];
    header[..2].copy_from_slice(&0xfffeu16.to_le_bytes());
    header[16] = 40;
    header[24..40].copy_from_slice(&[98, 1, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    header[54] = 64;
    let f = wave_format(&header).unwrap();
    assert_eq!(short(&f, 0), Some(0x162));
    assert_eq!(short(&f, 16), Some(18));
    assert_eq!(f[18..], header[40..]);
    for n in 2..header.len() {
        assert!(wave_format(&header[..n]).is_none());
    }
    header[16] = 21;
    assert!(wave_format(&header).is_none());
    header[16] = 40;
    header[39] ^= 1;
    assert!(wave_format(&header).is_none());
}

pub(crate) fn short(b: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(p..)?.get(..2)?.try_into().ok()?) as usize)
}
pub(crate) fn chunks(mut b: &[u8], big: bool) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let n = if big { be(b, 4)? } else { le(b, 4)? };
        let pair = (&b[..4], b.get(8..8 + n)?);
        b = b.get(8 + n + n % 2..).unwrap_or_default();
        Some(pair)
    })
}

#[test]
fn offsets_beyond_input_do_not_wrap() {
    for pos in [usize::MAX, usize::MAX - 1, 4] {
        assert_eq!(be(&[0; 4], pos), None);
        assert_eq!(le(&[0; 4], pos), None);
        assert_eq!(short(&[0; 4], pos), None);
    }
}

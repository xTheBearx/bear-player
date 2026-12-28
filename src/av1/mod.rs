//! AV1 low-overhead bitstream inspection and tile entropy decoding.
mod symbol;
pub use symbol::Symbols;

#[derive(Debug, PartialEq, Eq)]
pub struct Obu<'a> {
    pub kind: u8,
    pub temporal_id: u8,
    pub spatial_id: u8,
    pub payload: &'a [u8],
}
impl<'a> Obu<'a> {
    /// Parse a single open bitstream unit from a bounded sample, returning
    /// the remaining units. Without an explicit length the sample ends here.
    pub fn parse(mut data: &'a [u8]) -> Option<(Self, &'a [u8])> {
        let (&h, rest) = data.split_first()?;
        if h & 0x81 != 0 {
            return None;
        }
        data = rest;
        let ext = if h & 4 != 0 {
            let (&v, tail) = data.split_first()?;
            if v & 7 != 0 {
                return None;
            }
            data = tail;
            v
        } else {
            0
        };
        let size = if h & 2 != 0 {
            let mut value = 0u64;
            for i in 0..8 {
                let (&v, tail) = data.split_first()?;
                data = tail;
                value |= ((v & 127) as u64) << (i * 7);
                if v & 128 == 0 {
                    break;
                }
                if i == 7 {
                    return None;
                }
            }
            u32::try_from(value).ok()? as usize
        } else {
            data.len()
        };
        let (payload, remaining) = data.split_at_checked(size)?;
        Some((
            Self {
                kind: h >> 3,
                temporal_id: ext >> 5,
                spatial_id: (ext >> 3) & 3,
                payload,
            },
            remaining,
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packet_bounds_and_layer_ids() {
        let (first, rest) = Obu::parse(&[0x12, 0, 0x36, 0x68, 0x81, 0, 5]).unwrap();
        assert_eq!(first.kind, 2);
        let (second, rest) = Obu::parse(rest).unwrap();
        assert_eq!(
            (second.kind, second.temporal_id, second.spatial_id),
            (6, 3, 1)
        );
        assert_eq!(second.payload, &[5]);
        assert!(rest.is_empty());
        assert!(Obu::parse(&[0x32, 2, 1]).is_none());
        assert!(Obu::parse(&[0x32, 128, 128, 128, 128, 128, 128, 128, 128, 0]).is_none());
    }
    #[test]
    fn protect_probability_state_and_trailing_bits() {
        let mut s = Symbols::new(&[0x80], false).unwrap();
        assert!(s.read(&mut [40000, 32768, 0]).is_none());
        let mut cdf = [16384, 32768, 0];
        assert_eq!(s.read(&mut cdf), Some(1));
        assert_eq!(cdf, [16384, 32768, 0]);
        assert!(s.finish().is_none());
        assert!(Symbols::new(&[0x80], true).unwrap().finish().is_some());
    }
}

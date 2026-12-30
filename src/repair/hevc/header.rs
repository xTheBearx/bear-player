// Read HEVC bit depth even if only the start of the SPS survives.
pub fn depth(sets: &[Vec<u8>]) -> Option<usize> {
    sets.iter().find_map(|s| Some(details(s)?.1))
}

pub fn details(sps: &[u8]) -> Option<([usize; 2], usize)> {
    if sps.first()? >> 1 != 33 || sps.get(1)? & 7 == 0 {
        return None;
    }
    let mut b = vec![];
    crate::repair::plain(sps, &mut b);
    let mut r = crate::bits::Bits::new(b.get(2..)?);
    profile(&mut r)?;
    r.ue()?;
    if r.ue()? == 3 {
        r.skip(1)?
    }
    let size = [r.ue()?, r.ue()?];
    if r.flag()? {
        for _ in 0..4 {
            r.ue()?;
        }
    }
    let bits = r.ue()?.checked_add(8)?;
    (bits <= 16).then_some((size, bits))
}

fn profile(r: &mut crate::bits::Bits<'_>) -> Option<()> {
    r.get(4)?;
    let layers = r.get(3)?;
    r.skip(1 + 96)?;
    let mut skip = 0;
    if layers > 0 {
        for i in 0..8 {
            let (a, b) = (r.flag()?, r.flag()?);
            if i < layers {
                skip += a as usize * 88 + b as usize * 8
            }
        }
        r.skip(skip)?
    }
    Some(())
}

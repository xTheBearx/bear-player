//! Translate program chains and angle blocks into ordered playback ranges.
use super::*;
fn seconds(b: &[u8]) -> Option<f64> {
    let bcd = |x: u8| ((x >> 4) < 10 && (x & 15) < 10).then_some(((x >> 4) * 10 + (x & 15)) as f64);
    let rate = if b[3] >> 6 == 3 { 30000. / 1001. } else { 25. };
    Some(3600. * bcd(b[0])? + 60. * bcd(b[1])? + bcd(b[2])? + bcd(b[3] & 63)? / rate)
}
fn parts(ptt: &[u8], n: usize) -> Option<&[u8]> {
    let count = u16at(ptt, 0)?;
    if n > count {
        return None;
    }
    let start = u32at(ptt, 4 + 4 * n)?;
    let end = if n < count {
        u32at(ptt, 8 + 4 * n)?
    } else {
        ptt.len()
    };
    let parts = ptt.get(start..end)?;
    if parts.is_empty() || parts.len() % 4 != 0 || parts.len() > 4 * 999 {
        return None;
    }
    Some(parts)
}

fn cells<'a>(pgci: &'a [u8], parts: &[u8], i: usize, p: &[u8]) -> Option<&'a [[u8; 24]]> {
    let chain = u16at(p, 0)?;
    let program = u16at(p, 2)?;
    if chain == 0 || chain > u16at(pgci, 0)? {
        return None;
    }
    let pgc = pgci.get(u32at(pgci, 4 + chain * 8)?..)?;
    let programs = *pgc.get(2)? as usize;
    let cells = *pgc.get(3)? as usize;
    if program == 0 || program > programs {
        return None;
    }
    let map = pgc.get(u16at(pgc, 0xe6)?..)?.get(..programs)?;
    let info = pgc.get(u16at(pgc, 0xe8)?..)?.get(..cells * 24)?;
    let first = map[program - 1] as usize;
    let last = if parts.get((i + 1) * 4..).and_then(|v| u16at(v, 0)) == Some(chain) {
        let next = u16at(parts, (i + 1) * 4 + 2)?;
        *map.get(next.checked_sub(1)?)? as usize
    } else {
        cells + 1
    };
    if first == 0 || first >= last || last > cells + 1 {
        return None;
    }
    Some(info[(first - 1) * 24..(last - 1) * 24].as_chunks::<24>().0)
}

impl Title {
    fn select_angle<'a>(
        &mut self,
        mut c: &'a [u8; 24],
        cells: &mut std::slice::Iter<'a, [u8; 24]>,
        angle: usize,
    ) -> Option<&'a [u8; 24]> {
        let mut count = 1;
        loop {
            let alt = cells.next()?;
            count += 1;
            if count > 9 {
                return None;
            }
            if count == angle {
                c = alt
            }
            match alt[0] & 0xf0 {
                0x90 => {}
                0xd0 => break,
                _ => return None,
            }
        }
        if angle > count || (self.angles != 0 && self.angles != count) {
            return None;
        }
        self.angles = count;
        Some(c)
    }
    fn append(&mut self, records: &[[u8; 24]], angle: usize, elapsed: &mut f64) -> Option<()> {
        let mut cells = records.iter();
        while let Some(record) = cells.next() {
            // Select one alternative per angle block, without adding its siblings' time.
            let c = match record[0] & 0xf0 {
                0 => record,
                0x50 => self.select_angle(record, &mut cells, angle)?,
                _ => return None,
            };
            let lo = u32at(c, 8)? as u64 * 2048;
            let hi = (u32at(c, 20)? as u64 + 1) * 2048;
            if hi <= lo || self.ranges.len() >= 4096 {
                return None;
            }
            self.ranges.push((lo, hi, c[0] & 4 != 0));
            *elapsed += seconds(&c[4..8])?;
        }
        Some(())
    }
}
pub(super) fn parse(b: &[u8], n: usize, angle: usize) -> Option<Title> {
    if !(1..=9).contains(&angle) {
        return None;
    }
    if !b.starts_with(b"DVDVIDEO-VTS") || !(1..=99).contains(&n) {
        return None;
    }
    let ptt = table(b, 0xc8)?;
    let pgci = table(b, 0xcc)?;
    let parts = parts(ptt, n)?;
    let mut title = Title::default();
    let mut elapsed = 0.;
    for (i, p) in parts.as_chunks::<4>().0.iter().enumerate() {
        let records = cells(pgci, parts, i, p)?;
        title.chapters.push((elapsed, format!("Chapter {}", i + 1)));
        title.append(records, angle, &mut elapsed)?;
    }
    (angle <= title.angles.max(1)).then_some(title)
}

#[test]
fn angle_selection_accumulates_only_the_requested_cells() {
    let mut records = [[0; 24]; 3];
    for (i, record) in records.iter_mut().enumerate() {
        record[0] = [0x50, 0xd4, 0][i];
        record[6] = i as u8 + 1;
        record[11] = i as u8;
        record[23] = i as u8;
    }
    let mut t = Title::default();
    let mut elapsed = 0.;
    t.append(&records, 2, &mut elapsed).unwrap();
    assert_eq!(t.angles, 2);
    assert_eq!(elapsed, 5.);
    assert_eq!(t.ranges, [(2048, 4096, true), (4096, 6144, false)]);
    assert!(t.append(&records[..1], 1, &mut elapsed).is_none());
    assert!(t.append(&records, 3, &mut elapsed).is_none());
}

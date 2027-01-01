//! Group MPEG fields and reorder reference frames in MPEG-1, MPEG-2 and Part 2 streams.
use super::*;
impl Framer {
    pub(super) fn part_2(&mut self, from: u64, end: u64, b: &[u8]) -> Option<()> {
        let Scanner::Part2(scan) = &mut self.scanner else {
            return None;
        };
        let shot = scan.read(&[&[0, 0, 1], b].concat());
        if b[0] != 0xb6 {
            if matches!(b[0], 0..=0x2f | 0xb0 | 0xb2 | 0xb3 | 0xb5) {
                self.open.get_or_insert(from);
                self.size = scan.stream.size;
                self.fps = scan.fps();
                self.interlaced |= scan.stream.interlaced;
            }
            return Some(());
        }

        self.part2_picture(from, end, shot)
    }
    fn part2_picture(&mut self, from: u64, end: u64, shot: Option<Shot>) -> Option<()> {
        let index = self.units.len();
        let start = self.open.take().unwrap_or(from);
        let s = shot.unwrap_or(Shot {
            key: false,
            reference: false,
            empty: true,
        });
        let m = &mut self.mpeg;
        if self.broken || self.marks.iter().any(|m| m.2) {
            m.refs = 0
        }
        let hidden = s.empty || !s.reference && m.refs < 2;
        if s.reference {
            m.refs += 1;
            self.pending_reference(index);
        }
        self.add(start..end, s.key, hidden, 2 * index as i64)?;
        if s.reference {
            self.units[index].order = i64::MAX
        }
        Some(())
    }
    pub(super) fn mpeg(&mut self, from: u64, end: u64, b: &[u8]) -> Option<()> {
        match b[0] {
            0xb3 if b.len() >= 8 => self.sequence(from, b),
            0xb8 => {
                self.open.get_or_insert(from);
                self.mpeg.closed = b.get(4).is_some_and(|v| v & 64 != 0)
            }
            0xb5 if b.get(1).is_some_and(|v| v >> 4 == 1) && b.len() >= 7 => {
                self.interlaced |= b[2] & 8 == 0;
                self.fps *= ((b[6] >> 5 & 3) + 1) as f64 / ((b[6] & 31) + 1) as f64;
                if self.open.is_none() {
                    self.extend(end)
                }
            }
            0xb5 if b.get(1).is_some_and(|v| v >> 4 == 8) => self.coding_extension(b, end),
            0 if b.len() >= 3 => self.mpeg_picture(from, end, b)?,

            _ => self.extend(end),
        }
        Some(())
    }
    fn sequence(&mut self, from: u64, b: &[u8]) {
        self.open.get_or_insert(from);
        self.size = [
            (number(&b[1..3]) >> 4) as usize,
            (number(&b[2..4]) & 4095) as usize,
        ];
        let rates = [
            0.,
            24000. / 1001.,
            24.,
            25.,
            30000. / 1001.,
            30.,
            50.,
            60000. / 1001.,
            60.,
        ];
        self.fps = rates.get(b[4] as usize & 15).copied().unwrap_or(0.);
        self.mpeg.sequence = true
    }
    fn coding_extension(&mut self, b: &[u8], end: u64) {
        // Coding extension: one field or a whole frame.
        let structure = b.get(3).map_or(3, |v| v & 3) as usize;
        self.mpeg.field = if structure == 3 {
            0
        } else if self.mpeg.field > 0 && self.mpeg.field != structure {
            3
        } else {
            structure
        };
        self.extend(end)
    }
    fn mpeg_picture(&mut self, from: u64, end: u64, b: &[u8]) -> Option<()> {
        let kind = (b[2] >> 3 & 7) as usize;
        let count = (number(&b[1..3]) >> 6) as usize;
        let m = &mut self.mpeg;
        if second_field(m, kind, count, !self.units.is_empty()) {
            self.open = None;
            self.extend(end);
            return Some(());
        }
        m.kind = kind;
        m.count = count;
        m.field = 0;
        let index = self.units.len();
        let key = kind == 1;
        let entry = key && std::mem::take(&mut m.sequence);

        let hidden = self.mpeg_visibility(kind, key, index);
        let start = self.open.take().unwrap_or(from);
        self.add(start..end, entry || key, hidden, 2 * index as i64)?;
        if kind != 3 {
            self.units[index].order = i64::MAX
        }
        Some(())
    }

    fn pending_reference(&mut self, index: usize) {
        if let Some(p) = self.mpeg.pending.replace(index)
            && let Some(u) = self.units.get_mut(p)
        {
            u.order = 2 * index as i64 - 1
        }
    }
    fn mpeg_visibility(&mut self, kind: usize, key: bool, index: usize) -> bool {
        let m = &mut self.mpeg;
        let broken = self.broken || self.marks.iter().any(|m| m.2);
        if broken {
            m.refs = 0
        }
        let hidden = match kind {
            3 => m.refs < 2 && !(m.closed && m.refs == 1),
            1 => false,
            _ => m.refs == 0,
        };
        if kind != 3 {
            if key || m.refs > 0 {
                m.refs += 1
            }

            self.pending_reference(index);
        }

        hidden
    }
}
fn second_field(m: &Mpeg, kind: usize, count: usize, has_units: bool) -> bool {
    matches!(m.field, 1 | 2)
        && count == m.count
        && (kind == m.kind || m.kind == 1 && kind == 2)
        && has_units
}

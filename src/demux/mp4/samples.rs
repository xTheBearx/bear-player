//! Build the MP4 packet index from sample tables and keyframe marks.
use super::*;

struct Runs<'a> {
    data: &'a [u8],
    run: usize,
    left: usize,
    value: i64,
}
impl<'a> Runs<'a> {
    fn new(data: &'a [u8], value: i64) -> Self {
        Self {
            data,
            run: 0,
            left: 0,
            value,
        }
    }
    fn read(&mut self, duration: bool) {
        while self.left == 0 {
            let pos = 8 + 8 * self.run;
            if let (Some(n), Some(v)) = (be(self.data, pos), be(self.data, pos + 4)) {
                self.left = n;
                self.value = v as u32 as i32 as i64;
                if duration {
                    self.value = self.value.max(0)
                }
                self.run += 1;
            } else {
                self.left = usize::MAX;
                if !duration {
                    self.value = 0
                }
            }
        }
    }
}

struct Clock<'a> {
    times: Runs<'a>,
    shifts: Runs<'a>,
    current: i64,
}
impl<'a> Clock<'a> {
    fn new(times: &'a [u8], shifts: Option<&'a [u8]>) -> Self {
        Self {
            times: Runs::new(times, 1),
            shifts: Runs::new(shifts.unwrap_or_default(), 0),
            current: 0,
        }
    }
    fn advance(&mut self, mut n: usize) -> (i64, i64) {
        let start = self.current;
        while n > 0 {
            self.times.read(true);
            let k = n.min(self.times.left);
            self.current += k as i64 * self.times.value;
            self.times.left -= k;
            n -= k;
        }
        self.shifts.read(false);
        self.shifts.left -= 1;
        (start + self.shifts.value, self.current - start)
    }
}
struct Sizes<'a> {
    sizes: Option<&'a [u8]>,
    compact: Option<&'a [u8]>,
    fixed: usize,
    count: usize,
}
impl<'a> Sizes<'a> {
    fn read(table: &'a [u8]) -> Option<Self> {
        let sizes = atom(table, b"stsz");
        let compact = atom(table, b"stz2");
        let (fixed, count) = match (sizes, compact) {
            (Some(s), _) => (be(s, 4)?, be(s, 8)?),
            (_, Some(s)) => (0, be(s, 8)?),
            _ => return None,
        };

        Some(Self {
            sizes,
            compact,
            fixed,
            count,
        })
    }
    fn size(&self, i: usize) -> Option<usize> {
        if self.fixed != 0 {
            return Some(self.fixed);
        }
        if let Some(s) = self.sizes {
            return be(s, 12 + i * 4);
        }
        let s = self.compact?;
        Some(match s[7] {
            4 => (*s.get(12 + i / 2)? >> if i % 2 == 0 { 4 } else { 0 } & 15) as usize,
            8 => *s.get(12 + i)? as usize,
            _ => word(s, 12 + 2 * i)?,
        })
    }
}
struct Chunks<'a> {
    offsets: &'a [u8],
    wide: bool,
    map: &'a [u8],
    run: usize,
}
impl<'a> Chunks<'a> {
    fn read(table: &'a [u8]) -> Option<Self> {
        let (offsets, wide) = match atom(table, b"stco") {
            Some(d) => (d, false),
            None => (atom(table, b"co64")?, true),
        };
        let map = atom(table, b"stsc")?;

        Some(Self {
            offsets,
            wide,
            map,
            run: 0,
        })
    }
    fn position(&mut self, chunk: usize, remaining: usize) -> Option<(u64, usize)> {
        let (offsets, map) = (self.offsets, self.map);
        if chunk % 4096 == 0 {
            index::active()?
        }
        while self.run + 1 < be(map, 4)? && be(map, 20 + self.run * 12)? <= chunk {
            self.run += 1
        }
        let pos = if self.wide {
            long(offsets, 8 * chunk)?
        } else {
            be(offsets, 4 + 4 * chunk)? as u64
        };
        let n = be(map, 12 + self.run * 12)?.min(remaining);

        Some((pos, n))
    }
}
struct Packets<'a> {
    clock: Clock<'a>,
    sizes: Sizes<'a>,
    state: &'a State,
    track: &'a mut Track,
}
impl Packets<'_> {
    fn pcm(&mut self, mut pos: u64, n: usize, (stride, unit): (usize, usize)) {
        let (s, t) = (self.state, &mut *self.track);
        // Single sample frames are gathered into larger packets.
        let mut left = n;
        while left > 0 {
            let k = left.min((16384 / unit).max(1) * unit);
            let bytes = k / unit * stride;
            let (a, _) = self.clock.advance(k);
            if bytes == 0 {
                break;
            }
            let mut p = Packet::new(pos, bytes, a as f64 / s.scale + s.shift);
            p.key = true;
            p.length = k as f32 / t.rate.max(1) as f32;
            t.packets.push(p);
            pos += bytes as u64;
            left -= k
        }
    }
    fn append(&mut self, mut pos: u64, done: usize, n: usize) -> Option<()> {
        let (s, t) = (self.state, &mut *self.track);
        for i in done..done + n {
            let size = self.sizes.size(i)?;
            let (a, d) = self.clock.advance(1);
            if t.packets.len() >= COUNT {
                return None;
            }
            let mut p = Packet::new(pos, size, a as f64 / s.scale + s.shift);
            p.length = (d as f64 / s.scale) as f32;
            p.key = true;
            t.packets.push(p);
            pos = pos.checked_add(size as u64)?
        }

        Some(())
    }
}
/// Packets from the sample tables.
pub(super) fn samples(t: &mut Track, s: &State, table: &[u8]) -> Option<()> {
    let mut chunks = Chunks::read(table)?;
    let times = atom(table, b"stts").unwrap_or_default();
    let shifts = atom(table, b"ctts");

    let sizes = Sizes::read(table)?;
    let (count, fixed) = (sizes.count, sizes.fixed);
    let unit = t.pcm.as_ref().map(|p| (p.stride, p.unit));
    if t.codec == Codec::Pcm && unit.is_none() || count == 0 && fixed == 0 {
        return (count == 0).then_some(());
    }

    let mut packets = Packets {
        clock: Clock::new(times, shifts),
        sizes,
        state: s,
        track: t,
    };
    let mut done = 0;
    for chunk in 1..=be(chunks.offsets, 4)? {
        let (pos, n) = chunks.position(chunk, count - done)?;
        if let Some(unit) = unit {
            packets.pcm(pos, n, unit);
        } else {
            packets.append(pos, done, n)?;
        }
        done += n;
    }
    sync_samples(t, table)
}
fn sync_samples(t: &mut Track, table: &[u8]) -> Option<()> {
    if let Some(sync) = atom(table, b"stss")
        && !t.codec.intra()
        && t.codec.video()
    {
        for p in &mut t.packets {
            p.key = false
        }
        for k in sync.get(8..)?.as_chunks::<4>().0.iter().take(be(sync, 4)?) {
            if let Some(p) = t.packets.get_mut((number(k) as usize).wrapping_sub(1)) {
                p.key = true
            }
        }
    }

    // Open random access points marked by grouping only are left unused.
    Some(())
}

#[test]
fn sample_clock_keeps_signed_offsets_and_clamps_negative_steps() {
    let table = |words: &[i32]| {
        words
            .iter()
            .flat_map(|v| v.to_be_bytes())
            .collect::<Vec<_>>()
    };
    let times = table(&[0, 3, 2, 10, 1, -1, 1, 7]);
    let shifts = table(&[0, 2, 1, -2, 1, 4]);
    let mut clock = Clock::new(&times, Some(&shifts));
    assert_eq!(clock.advance(2), (-2, 20));
    assert_eq!(clock.advance(1), (24, 0));
    assert_eq!(clock.advance(1), (20, 7));
    assert_eq!(clock.advance(1), (27, 7));
}

#[test]
fn compact_four_bit_sample_sizes_read_high_nibble_first() {
    let mut data = [0; 13];
    data[7] = 4;
    data[12] = 0x39;
    let sizes = Sizes {
        sizes: None,
        compact: Some(&data),
        fixed: 0,
        count: 2,
    };
    assert_eq!(
        [sizes.size(0), sizes.size(1), sizes.size(2)],
        [Some(3), Some(9), None]
    );
}

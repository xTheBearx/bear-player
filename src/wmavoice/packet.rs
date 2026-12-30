//! WMA Voice superframe parsing and bounded continuation assembly.
use super::{ADAPTIVE, Bits, Group, Issue, RESIDUAL, Read, SPEECH, block_count};

fn pitch_blocks(
    read: &mut impl FnMut(usize) -> Result<usize, Issue>,
    mode: usize,
    rate: usize,
    adaptive: &mut Vec<u64>,
) -> Result<u64, Issue> {
    let blocks = block_count(mode);
    let doubles = [0, 2, 5][(mode + 1) % 3];
    let positions = 5 - blocks.ilog2() as usize;
    let min = rate * 25 / 10000;
    let max = (rate * 185 + 5000) / 10000;
    let range = max - min;
    let low = range * 25 / 64;
    let high = range * 44 / 64;
    let limit = max + high + low * 2 - 4 * min;
    let delta = (range >> 7) << 5;
    let frame_lag = if mode < 8 {
        let value = read((range - 1).ilog2() as usize + 1)?;
        if value >= range {
            return Err(Issue::Invalid);
        }
        Some(min + value)
    } else {
        None
    };
    let mut last = 0;
    for block in 0..blocks {
        let lag = if let Some(lag) = frame_lag {
            lag
        } else {
            let pitch = if block == 0 {
                read((limit - 1).ilog2() as usize + 1)?
            } else {
                last + read((delta - 1).ilog2() as usize + 1)? - delta / 2
            };
            last = pitch.clamp(delta / 2, limit - delta / 2);
            let t1 = (low - min) * 4;
            let t2 = t1 + (high - low) * 2;
            if pitch < t1 {
                4 * min + pitch
            } else if pitch < t2 {
                4 * low + 2 * (pitch - t1)
            } else {
                4 * (high + pitch - t2).min(max - 1)
            }
        };
        // Pack up to 45 pulse bits, 7 gain bits and a quarter-sample lag.
        let mut packed = 0u64;
        for i in 0..5 {
            let n = 1 + positions * (1 + usize::from(i < doubles));
            packed = (packed << n) | read(n)? as u64;
        }
        adaptive.push(packed | (read(7)? as u64) << 45 | (lag as u64) << 52);
    }

    Ok(ADAPTIVE | mode as u64)
}

fn mode_code(read: &mut impl FnMut(usize) -> Result<usize, Issue>) -> Result<usize, Issue> {
    // Seven escape pairs terminate the code themselves. The next
    // bit belongs to the payload even when that last pair was 11.
    let mut code = 0;
    for _ in 0..7 {
        let pair = read(2)?;
        code += pair;
        if pair != 3 {
            break;
        }
    }

    Ok(code)
}
fn payload(
    read: &mut impl FnMut(usize) -> Result<usize, Issue>,
    mode: usize,
    rate: usize,
    adaptive: &mut Vec<u64>,
) -> Result<u64, Issue> {
    Ok(match mode {
        0 => read(8)? as u64,
        1 => SPEECH | read(28)? as u64,
        2 => {
            let min = rate * 25 / 10000;
            let range = (rate * 185 + 5000) / 10000 - min;
            let idx = read((range - 1).ilog2() as usize + 1)?;
            if idx >= range {
                return Err(Issue::Invalid);
            }
            // The two extra position bits in an extended window
            // replace two bits of the first block's pulse field.
            adaptive.push(((min + idx) as u64) << 54 | (read(27)? as u64) << 27 | read(27)? as u64);
            ADAPTIVE | 2
        }

        mode @ 3..=16 => pitch_blocks(read, mode, rate, adaptive)?,
        _ => return Err(Issue::Invalid),
    })
}

struct Format {
    wide: bool,
    rate: usize,
    codes: [Option<usize>; 22],
}

impl Format {
    fn read(fmt: &[u8], wide: bool, rate: usize) -> Option<Self> {
        let mut types = Bits::new(&fmt[40..]);
        // Frame types are assigned consecutive slots within each VLC group.
        let mut codes = [None; 22];
        let mut next = [0usize; 8];
        for i in 0..17 {
            let group = types.get(3)?;
            let slot = next.get_mut(group)?;
            if *slot >= 3 || group * 3 + *slot >= codes.len() {
                return None;
            }
            codes[group * 3 + *slot] = Some(i);
            *slot += 1;
        }

        Some(Self { wide, rate, codes })
    }
    fn parse(&self, bits: &mut Bits, start: usize, residual: bool) -> Result<Group, Issue> {
        let wide = self.wide;
        let mut read = |n| bits.get(n).ok_or(Issue::Short);
        if read(1)? != 1 {
            #[cfg(feature = "wma-trace")]
            crate::wma_trace::record("voice-music");
            return Err(Issue::Invalid);
        }
        let keep = if read(1)? == 1 { read(12)? } else { 480 };
        if !(1..=480).contains(&keep) {
            return Err(Issue::Invalid);
        }
        let mut frames = [0; 3];
        if residual {
            let high = if wide { read(10)? as u64 } else { 0 };
            frames[2] = ((high << 24) | read(24)? as u64) << 29;
            frames[0] = RESIDUAL | ((read(if wide { 26 } else { 24 })? as u64) << 29);
        }
        let mut adaptive = Vec::new();
        for f in &mut frames {
            if !residual {
                let high = if wide { read(10)? as u64 } else { 0 };
                *f = ((high << 24) | read(24)? as u64) << 29;
            }

            let mode = self.codes[mode_code(&mut read)?].ok_or(Issue::Invalid)?;
            *f |= payload(&mut read, mode, self.rate, &mut adaptive)?;
        }
        Ok(Group {
            adaptive: adaptive.into_boxed_slice(),
            start,
            frames,
            keep,
        })
    }
}

#[derive(Default)]
struct Index {
    groups: Vec<Group>,
    count: usize,
    blocks: usize,
}
impl Index {
    fn push(&mut self, g: Group) -> Option<()> {
        self.count = self.count.checked_add(g.keep)?;
        self.blocks += g.adaptive.len();
        if self.blocks > 16_000_000 {
            return None;
        }
        self.groups.push(g);
        Some(())
    }
}

struct Pending {
    // Three eight-block frames, spectral indices and optional duration.
    data: [u8; 160],
    used: usize,
    residual: bool,
}
impl Pending {
    fn append(&mut self, b: &mut Bits, count: usize) -> Option<()> {
        if self.used + count > self.data.len() * 8 {
            return None;
        }
        for _ in 0..count {
            self.data[self.used / 8] |= (b.get(1)? as u8) << (7 - self.used % 8);
            self.used += 1;
        }
        Some(())
    }
    fn finish(&mut self, fmt: &Format, index: &mut Index, may_continue: bool) -> Option<()> {
        let mut joined = Bits {
            data: &self.data,
            pos: 0,
            end: self.used,
        };
        let g = match fmt.parse(&mut joined, index.count, self.residual) {
            Ok(g) => g,
            Err(Issue::Short) if may_continue => return Some(()),
            Err(_) => return None,
        };
        if joined.pos + 1 == self.used && joined.get(1)? != 0 {
            return None;
        }
        if joined.pos != self.used {
            return None;
        }

        index.push(g)?;
        self.used = 0;
        self.data.fill(0);
        Some(())
    }
}

fn read_packet(
    packet: &[u8],
    fmt: &Format,
    index: &mut Index,
    pending: &mut Pending,
) -> Option<()> {
    let stride = packet.len();
    let width = (stride * 8 - 1).ilog2() as usize + 1;
    let mut b = Bits::new(packet);
    b.get(4)?;
    let residual = b.get(1)? != 0;
    let mut starts = 0;
    loop {
        let n = b.get(6)?;
        starts += n;
        if n < 63 {
            break;
        }
    }
    let carry = b.get(width)?;

    if (carry == 0) != (pending.used == 0) || starts > stride * 8 / 80 + 1 {
        return None;
    }
    if pending.used > 0 {
        pending.append(&mut b, carry)?;
        pending.finish(fmt, index, starts == 0 && b.pos == b.end)?;
        if pending.used > 0 {
            return Some(());
        }
    }
    if index.groups.len() + starts > 4_000_000 {
        return None;
    }
    for i in 0..starts {
        let left = b.end - b.pos;
        let mut trial = b.clone();

        let g = match fmt.parse(&mut trial, index.count, residual) {
            Ok(g) => g,
            Err(Issue::Short) if i + 1 == starts && (1..pending.data.len() * 8).contains(&left) => {
                pending.append(&mut b, left)?;
                pending.residual = residual;
                break;
            }
            Err(_) => return None,
        };
        b = trial;
        // Independently encoded superframes have a zero separator.
        // A carry count already identifies the next start position.
        if i + 1 < starts && b.get(1)? != 0 {
            return None;
        }

        index.push(g)?;
    }
    Some(())
}

pub(super) fn groups(
    r: &mut impl Read,
    fmt: &[u8],
    bytes: u64,
    stride: usize,
    wide: bool,
    rate: usize,
) -> Option<(Vec<Group>, usize)> {
    let fmt = Format::read(fmt, wide, rate)?;
    let mut index = Index::default();
    let mut pending = Pending {
        data: [0; 160],
        used: 0,
        residual: false,
    };
    let mut packet = vec![0; stride];
    for _ in 0..bytes / stride as u64 {
        crate::index::active()?;
        r.read_exact(&mut packet).ok()?;

        read_packet(&packet, &fmt, &mut index, &mut pending)?;
    }
    if pending.used != 0 || index.count == 0 {
        return None;
    }
    Some((index.groups, index.count))
}

#[test]
fn continuation_limit_counts_bits_across_byte_boundaries() {
    let mut pending = Pending {
        data: [0; 160],
        used: 1277,
        residual: false,
    };
    let mut bits = Bits::new(&[0b1010_0000]);
    // A refused carry must leave the packet available for inspection.
    assert!(pending.append(&mut bits, 4).is_none());
    assert_eq!((bits.pos, pending.used), (0, 1277));
    assert!(pending.append(&mut bits, 3).is_some());
    assert_eq!(pending.data[159], 0b101);
    assert!(pending.append(&mut bits, 1).is_none());
    assert_eq!((bits.pos, pending.used), (3, 1280));
}

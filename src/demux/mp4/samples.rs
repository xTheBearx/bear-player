//! Build the MP4 packet index from sample tables and keyframe marks.
use super::*;
fn clock<'a>(times: &'a [u8], shifts: Option<&'a [u8]>) -> impl FnMut(usize) -> (i64, i64) + 'a {
    // Runs of durations and of composition offsets, consumed in step.
    let mut clock = 0i64;
    let (mut run, mut left, mut delta) = (0, 0usize, 1i64);
    let (mut other, mut rest, mut shift) = (0, 0usize, 0i64);
    move |n: usize| {
        let start = clock;
        let mut n = n;
        while n > 0 {
            while left == 0 {
                match (be(times, 8 + 8 * run), be(times, 12 + 8 * run)) {
                    (Some(c), Some(d)) => {
                        left = c;
                        // A negative step is a repair by some editors.
                        delta = (d as u32 as i32 as i64).max(0);
                        run += 1
                    }
                    _ => left = usize::MAX,
                }
            }
            let k = n.min(left);
            clock += k as i64 * delta;
            left -= k;
            n -= k
        }
        if let Some(c) = shifts {
            while rest == 0 {
                match (be(c, 8 + 8 * other), be(c, 12 + 8 * other)) {
                    (Some(n), Some(v)) => {
                        rest = n;
                        shift = v as u32 as i32 as i64;
                        other += 1
                    }
                    _ => {
                        rest = usize::MAX;
                        shift = 0
                    }
                }
            }
            rest -= 1
        }
        (start + shift, clock - start)
    }
}
/// Packets from the sample tables.
pub(super) fn samples(t: &mut Track, s: &State, table: &[u8]) -> Option<()> {
    let (offsets, wide) = match atom(table, b"stco") {
        Some(d) => (d, false),
        None => (atom(table, b"co64")?, true),
    };
    let map = atom(table, b"stsc")?;
    let times = atom(table, b"stts").unwrap_or_default();
    let shifts = atom(table, b"ctts");
    let sizes = atom(table, b"stsz");
    let compact = atom(table, b"stz2");
    let (fixed, count) = match (sizes, compact) {
        (Some(s), _) => (be(s, 4)?, be(s, 8)?),
        (_, Some(s)) => (0, be(s, 8)?),
        _ => return None,
    };
    let size = |i: usize| -> Option<usize> {
        if fixed != 0 {
            return Some(fixed);
        }
        if let Some(s) = sizes {
            return be(s, 12 + i * 4);
        }
        let s = compact?;
        Some(match s[7] {
            4 => (*s.get(12 + i / 2)? >> if i % 2 == 0 { 4 } else { 0 } & 15) as usize,
            8 => *s.get(12 + i)? as usize,
            _ => word(s, 12 + 2 * i)?,
        })
    };
    let mut next = clock(times, shifts);
    let unit = t.pcm.as_ref().map(|p| (p.stride, p.unit));
    if t.codec == Codec::Pcm && unit.is_none() || count == 0 && fixed == 0 {
        return (count == 0).then_some(());
    }
    let limit = COUNT;
    let mut done = 0;
    let mut run = 0;
    let chunks = be(offsets, 4)?;
    for chunk in 1..=chunks {
        if chunk % 4096 == 0 {
            index::active()?
        }
        while run + 1 < be(map, 4)? && be(map, 20 + run * 12)? <= chunk {
            run += 1
        }
        let mut pos = if wide {
            long(offsets, 8 * chunk)?
        } else {
            be(offsets, 4 + 4 * chunk)? as u64
        };
        let n = be(map, 12 + run * 12)?.min(count - done);
        if let Some((stride, unit)) = unit {
            // Single sample frames are gathered into larger packets.
            let mut left = n;
            while left > 0 {
                let k = left.min((16384 / unit).max(1) * unit);
                let bytes = k / unit * stride;
                let (a, _) = next(k);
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
            done += n;
            continue;
        }
        for i in done..done + n {
            let size = size(i)?;
            let (a, d) = next(1);
            if t.packets.len() >= limit {
                return None;
            }
            let mut p = Packet::new(pos, size, a as f64 / s.scale + s.shift);
            p.length = (d as f64 / s.scale) as f32;
            p.key = true;
            t.packets.push(p);
            pos = pos.checked_add(size as u64)?
        }
        done += n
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
    let mut next = clock(&times, Some(&shifts));
    assert_eq!(next(2), (-2, 20));
    assert_eq!(next(1), (24, 0));
    assert_eq!(next(1), (20, 7));
    assert_eq!(next(1), (27, 7));
}

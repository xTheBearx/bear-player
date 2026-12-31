//! Apply per-track fragment defaults and per-run sample overrides.
use super::*;
pub(super) fn fragment(
    layout: &mut Layout,
    states: &mut [State],
    data: &[u8],
    file: Range<u64>,
) -> Option<()> {
    let mut implicit = file.start;
    for (_, traf) in atoms(data).filter(|v| v.0 == b"traf") {
        let Some((k, defaults)) = Defaults::read(traf, states, file.start, implicit)? else {
            continue;
        };
        let mut track = Fragment {
            state: &mut states[k],
            track: &mut layout.tracks[k],
            offset: defaults.base,
            defaults,
        };
        track.decode_time(traf)?;
        for (_, run) in atoms(traf).filter(|v| v.0 == b"trun") {
            track.run(run, file.end)?;
        }
        implicit = track.offset
    }
    Some(())
}
struct Defaults {
    base: u64,
    duration: u64,
    bytes: u64,
    usual: u64,
}
impl Defaults {
    fn read(
        traf: &[u8],
        states: &[State],
        pos: u64,
        implicit: u64,
    ) -> Option<Option<(usize, Self)>> {
        let tf = atom(traf, b"tfhd")?;
        let flags = be(tf, 0)? & 0xffffff;
        let id = be(tf, 4)?;
        let mut i = 8;
        let mut take = |bit: usize, width: usize| -> Option<Option<u64>> {
            if flags & bit == 0 {
                return Some(None);
            }
            i += width;
            Some(Some(number(tf.get(i - width..i)?)))
        };
        let base = take(1, 8)?;
        take(2, 4)?;
        let base = base.unwrap_or(if flags & 0x20000 != 0 { pos } else { implicit });
        let k = states.iter().position(|s| s.id == id);
        let Some(k) = k else {
            return Some(None);
        };

        let s = &states[k];
        let duration = take(8, 4)?.unwrap_or(s.extends[0] as u64);
        let bytes = take(16, 4)?.unwrap_or(s.extends[1] as u64);
        let usual = take(32, 4)?.unwrap_or(s.extends[2] as u64);

        Some(Some((
            k,
            Self {
                base,
                duration,
                bytes,
                usual,
            },
        )))
    }
}
struct Fragment<'a> {
    state: &'a mut State,
    track: &'a mut Track,
    offset: u64,
    defaults: Defaults,
}
impl Fragment<'_> {
    fn decode_time(&mut self, traf: &[u8]) -> Option<()> {
        if let Some(dt) = atom(traf, b"tfdt") {
            self.state.clock = if *dt.first()? == 1 {
                long(dt, 4)?
            } else {
                be(dt, 4)? as u64
            }
        }

        Some(())
    }
    fn run(&mut self, run: &[u8], len: u64) -> Option<()> {
        let Defaults {
            base,
            duration,
            bytes,
            usual,
        } = self.defaults;
        let flags = be(run, 0)? & 0xffffff;
        let count = be(run, 4)?;
        if count + self.track.packets.len() > COUNT {
            return None;
        }
        let mut i = 8;
        let mut take = |bit: usize| -> Option<Option<usize>> {
            if flags & bit == 0 {
                return Some(None);
            }
            i += 4;
            Some(Some(be(run, i - 4)?))
        };
        if let Some(v) = take(1)? {
            self.offset = base.checked_add_signed(v as u32 as i32 as i64)?
        }
        let first = take(4)?;
        for j in 0..count {
            let d = take(256)?.map_or(duration, |v| v as u64);
            let n = take(512)?.unwrap_or(bytes as usize);
            let f = take(1024)?.unwrap_or(match first {
                Some(f) if j == 0 => f,
                _ => usual as usize,
            });
            let shift = take(2048)?.unwrap_or(0) as u32 as i32 as i64;

            if n > 0 && self.offset < len {
                self.packet(n, d, f, shift);
            }
            self.offset = self.offset.checked_add(n as u64)?;
            self.state.clock = self.state.clock.checked_add(d)?;
        }
        Some(())
    }
    fn packet(&mut self, n: usize, d: u64, f: usize, shift: i64) {
        let (s, t, offset) = (&self.state, &mut self.track, self.offset);
        let time = (s.clock as i64 + shift) as f64 / s.scale + s.shift;
        let mut p = Packet::new(offset, n, time);
        p.length = (d as f64 / s.scale) as f32;
        p.key = f & 0x10000 == 0;
        if let Some(f) = &t.pcm {
            p.length = (n / f.stride * f.unit) as f32 / t.rate.max(1) as f32
        }
        t.packets.push(p);
    }
}

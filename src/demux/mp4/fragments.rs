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

/// Optional fields appear in flag order. An absent field consumes no bytes.
struct Fields<'a> {
    flags: usize,
    data: &'a [u8],
    at: usize,
}
impl<'a> Fields<'a> {
    fn new(data: &'a [u8]) -> Option<Self> {
        Some(Self {
            flags: be(data, 0)? & 0xffffff,
            data,
            at: 8,
        })
    }
    fn take(&mut self, bit: usize, width: usize) -> Option<Option<u64>> {
        if self.flags & bit == 0 {
            return Some(None);
        }
        self.at += width;
        Some(Some(number(self.data.get(self.at - width..self.at)?)))
    }
    fn word(&mut self, bit: usize) -> Option<Option<usize>> {
        Some(self.take(bit, 4)?.map(|v| v as usize))
    }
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
        let mut fields = Fields::new(tf)?;
        let flags = fields.flags;
        let id = be(tf, 4)?;
        let base = fields.take(1, 8)?;
        fields.take(2, 4)?;
        let base = base.unwrap_or(if flags & 0x20000 != 0 { pos } else { implicit });
        let Some(k) = states.iter().position(|s| s.id == id) else {
            return Some(None);
        };
        let s = &states[k];
        let duration = fields.take(8, 4)?.unwrap_or(s.extends[0] as u64);
        let bytes = fields.take(16, 4)?.unwrap_or(s.extends[1] as u64);
        let usual = fields.take(32, 4)?.unwrap_or(s.extends[2] as u64);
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
        let mut fields = Fields::new(run)?;
        let count = be(run, 4)?;
        if count + self.track.packets.len() > COUNT {
            return None;
        }
        if let Some(v) = fields.word(1)? {
            let base = self.defaults.base;
            self.offset = base.checked_add_signed(v as u32 as i32 as i64)?
        }
        let first = fields.word(4)?;
        for j in 0..count {
            let d = fields
                .word(256)?
                .map_or(self.defaults.duration, |v| v as u64);
            let n = fields.word(512)?.unwrap_or(self.defaults.bytes as usize);
            let f = fields.word(1024)?.unwrap_or(match first {
                Some(f) if j == 0 => f,
                _ => self.defaults.usual as usize,
            });
            let shift = fields.word(2048)?.unwrap_or(0) as u32 as i32 as i64;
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

#[test]
fn missing_fragment_fields_do_not_advance_and_short_fields_fail() {
    let mut f = Fields::new(&[0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 7]).unwrap();
    assert_eq!(f.word(1), Some(None));
    assert_eq!(f.word(256), Some(Some(7)));
    assert_eq!(f.word(256), None);
}

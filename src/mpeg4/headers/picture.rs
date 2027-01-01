//! Video object plane headers, timing and resynchronisation markers.
use super::*;

struct PictureTime {
    time: i64,
    times: [i64; 2],
    field_times: [i64; 2],
}
impl Stream {
    pub(super) fn picture(&mut self, b: &mut Bits) -> Option<Header> {
        if self.tools.studio || !self.ready {
            return None;
        }
        let kind = [Kind::I, Kind::P, Kind::B, Kind::S][b.get(2)?];
        if kind == Kind::B && !self.tools.control {
            self.low_delay = false
        }
        let moving = kind == Kind::P || kind == Kind::S && self.tools.sprite == 2;

        let (seconds, ticks) = self.read_ticks(b, moving)?;

        let Some(timing) = self.advance_clock(kind, seconds, ticks) else {
            return Some(Header::Empty);
        };
        b.skip(1)?;
        if !b.flag()? {
            return Some(Header::Empty);
        }

        self.prediction_id(b)?;
        let low = moving && b.flag()?;

        self.skip_estimates(b, kind)?;
        self.coded_picture(b, kind, low, timing)
    }
    fn skip_estimates(&self, b: &mut Bits, kind: Kind) -> Option<()> {
        if self.tools.shape != 0 || self.tools.scalable || self.tools.sprite == 1 {
            return None;
        }
        b.skip(self.tools.estimates[0])?;
        if kind != Kind::I {
            b.skip(self.tools.estimates[1])?
        }
        if kind == Kind::B {
            b.skip(self.tools.estimates[2])?
        }

        Some(())
    }
    fn coded_picture(
        &mut self,
        b: &mut Bits,
        kind: Kind,
        low: bool,
        timing: PictureTime,
    ) -> Option<Header> {
        let PictureTime {
            time,
            times,
            field_times,
        } = timing;
        let end = b.data.len() * 8;
        let (dc_limit, top_first, alternate, warp) = self.picture_tools(b, kind, end)?;
        let (quant, codes) = self.picture_quantizer(b, kind)?;
        self.pictures += 1;
        Some(Header::Picture(Box::new(Vop {
            kind,
            low,
            dc_limit,
            top_first,
            alternate,
            quant,
            codes,
            warp,
            times,
            field_times,
            time,
        })))
    }

    fn read_ticks(&mut self, b: &mut Bits, moving: bool) -> Option<(i64, i64)> {
        let mut seconds = 0;
        while b.flag()? {
            seconds += 1
        }
        b.skip(1)?;
        if b.peek(self.clock_bits + 1) & 1 == 0 {
            // The description of the layer is not for this stream.
            self.clock_bits = (1..16)
                .find(|n| {
                    if moving {
                        b.peek(n + 6) & 0x37 == 0x30
                    } else {
                        b.peek(n + 5) & 0x1f == 0x18
                    }
                })
                .unwrap_or(16)
        }
        let ticks = b.get(self.clock_bits)? as i64;

        Some((seconds, ticks))
    }
    fn advance_clock(&mut self, kind: Kind, seconds: i64, ticks: i64) -> Option<PictureTime> {
        let mut times = [0; 2];
        let mut field_times = [0; 2];
        let time;
        if kind != Kind::B {
            time = self.advance_reference(seconds, ticks);
        } else {
            let distance = self.distance;
            time = (self.base[1] + seconds) * self.rate[0] + ticks;
            let own = (distance - (self.time - time)) & 0xffff;
            if own >= distance || own == 0 {
                return None;
            }
            times = [distance, own];

            field_times = self.b_fields(time, own, distance)?;
        }

        Some(PictureTime {
            time,
            times,
            field_times,
        })
    }

    fn advance_reference(&mut self, seconds: i64, ticks: i64) -> i64 {
        self.base = [self.base[0] + seconds, self.base[0]];
        let mut now = self.base[0] * self.rate[0] + ticks;
        if self.bugs.clock && now < self.time {
            self.base[0] += 1;
            now += self.rate[0]
        }
        // Distances have sixteen bits.
        self.distance = (now - self.time) & 0xffff;
        self.time = now;

        now
    }
    fn b_fields(&mut self, time: i64, own: i64, distance: i64) -> Option<[i64; 2]> {
        if self.field_time == 0 {
            self.field_time = own
        }
        let round = |v: i64| (v + v.signum() * (self.field_time / 2)) / self.field_time;
        let start = round(self.time - distance);
        let mut field_times = [round(self.time), round(time)].map(|t| ((t - start) * 2) & 0xffff);
        if field_times[0] <= field_times[1] || field_times[1] <= 1 {
            field_times = [4, 2];
            if self.interlaced {
                return None;
            }
        }

        Some(field_times)
    }
    fn prediction_id(&self, b: &mut Bits) -> Option<()> {
        if self.tools.prediction {
            let n = (self.clock_bits + 3).min(15);
            b.skip(n)?;
            if b.flag()? {
                b.skip(n)?
            }
            b.skip(1)?
        }

        Some(())
    }
    fn picture_tools(
        &self,
        b: &mut Bits,
        kind: Kind,
        end: usize,
    ) -> Option<(i32, bool, bool, Warp)> {
        if b.pos + 3 > end {
            return None;
        }
        let dc_limit = [99, 13, 15, 17, 19, 21, 23, 0][b.get(3)?];
        let mut top_first = false;
        let mut alternate = false;
        if self.interlaced {
            top_first = b.flag()?;
            alternate = b.flag()?
        }
        let warp = if kind == Kind::S && self.tools.sprite == 2 {
            self.trajectory(b)?
        } else {
            Warp {
                points: 1,
                ..Warp::default()
            }
        };

        Some((dc_limit, top_first, alternate, warp))
    }
    fn picture_quantizer(&self, b: &mut Bits, kind: Kind) -> Option<(i32, [usize; 2])> {
        let quant = b.get(self.quant_bits)? as i32;
        let mut codes = [1; 2];
        if kind != Kind::I {
            codes[0] = b.get(3)?
        }
        if kind == Kind::B {
            codes[1] = b.get(3)?
        }
        if quant == 0 || codes.contains(&0) {
            return None;
        }

        Some((quant, codes))
    }
    /// Skip the header between two parts of a picture. Returns the first
    /// macroblock and the quantiser if it changes.
    pub fn part(&self, b: &mut Bits, v: &mut Vop, blocks: usize) -> Option<(usize, usize)> {
        let at = Self::part_address(b, v, blocks)?;
        let quant = b.get(self.quant_bits)?;
        if b.flag()? {
            while b.flag()? {}
            b.skip(self.clock_bits + 7)?;
            if v.kind == Kind::S && self.tools.sprite == 2 {
                v.warp = self.trajectory(b)?
            }
            b.skip(match v.kind {
                Kind::I => 0,
                Kind::B => 6,
                _ => 3,
            })?
        }

        self.prediction_id(b)?;
        Some((at, quant))
    }

    fn part_address(b: &mut Bits, v: &Vop, blocks: usize) -> Option<usize> {
        let end = b.data.len() * 8;
        if b.pos + 20 > end {
            return None;
        }
        let mut n = 0;
        while !b.flag()? {
            n += 1
        }
        if n != v.prefix() {
            return None;
        }
        let at = b.get(bits_for(blocks))?;
        if at == 0 || at >= blocks {
            return None;
        }

        Some(at)
    }
}

// RFC 3550 sections 6.4 and 6.5. Reports use the negotiated RTSP channels.
use super::*;
#[derive(Default)]
pub(super) struct Stats {
    id: Option<u32>,
    expected: i64,
    high: u32,
    received: i64,
    prev: (i64, i64),
    time: Option<(Instant, u32)>,
    jitter: f64,
}
impl Stats {
    pub(super) fn record(&mut self, data: &[u8], format: Format) {
        // Validate the negotiated payload type and header without the playback
        // sequence filter. RFC 3550 section 6.4.1 counts late and duplicate arrivals.
        let validator = Receiver {
            format: Some(format),
            ..Default::default()
        };
        let Some((_, ts, seq, id, _)) = validator.payload(data) else {
            return;
        };
        let rate = format.rate;
        if self.id.is_some_and(|v| v != id) {
            return;
        }
        if self.id.is_none() {
            self.id = Some(id);
            self.expected = 1;
            self.high = seq as u32;
        } else {
            let step = seq.wrapping_sub(self.high as u16) as i16;
            if step > 0 {
                self.high = self.high.wrapping_add(step as u32);
                self.expected += step as i64;
            }
        }
        self.received_at(ts, rate);
    }
    fn received_at(&mut self, ts: u32, rate: usize) {
        let t = Instant::now();
        if let Some((before, old)) = self.time {
            let diff =
                (t - before).as_secs_f64() * rate as f64 - ts.wrapping_sub(old) as i32 as f64;
            self.jitter += (diff.abs() - self.jitter) / 16.;
        }
        self.time = Some((t, ts));
        self.received = self.received.wrapping_add(1);
    }
    fn loss(&mut self) -> u32 {
        let count = self.expected - self.prev.0;
        let missing = count - (self.received - self.prev.1);
        self.prev = (self.expected, self.received);
        let frac = if count > 0 && missing > 0 {
            (missing * 256 / count).min(255) as u32
        } else {
            0
        };
        // Signed 24-bit cumulative loss can be negative after duplicates.
        let lost = (self.expected - self.received).clamp(-8388608, 8388607) as u32 & 0xffffff;
        (frac << 24) | lost
    }
    fn reply(&mut self, local: u32, remote: u32, ntp: u64) -> Vec<u8> {
        let loss = self.loss();
        let mut reply = vec![0x81, 201, 0, 7];
        for word in [
            local,
            remote,
            loss,
            self.high,
            self.jitter as u32,
            (ntp >> 16) as u32,
            0,
        ] {
            reply.extend(word.to_be_bytes())
        }
        let name = format!("bear-{local:08x}");
        reply.extend([0x81, 202, 0, 5]);
        reply.extend(local.to_be_bytes());
        reply.extend([1, name.len() as u8]);
        reply.extend(name.as_bytes());
        reply.push(0);
        reply
    }
}
impl Control {
    pub(super) fn report(&mut self, i: usize, ch: u8, mut bytes: &[u8]) -> Result<bool> {
        while bytes.len() >= 4 && bytes[0] >> 6 == 2 {
            let n = (u16::from_be_bytes([bytes[2], bytes[3]]) as usize + 1) * 4;
            let Some(part) = bytes.get(..n) else { break };
            bytes = &bytes[n..];
            if part.len() < 8 {
                continue;
            }
            let remote = u32::from_be_bytes(part[4..8].try_into().unwrap());
            if self.stats[i].id.is_some_and(|v| v != remote) {
                continue;
            }
            if part[1] == 203 && i == 0 {
                return Ok(true);
            }
            if part[1] != 200 || n < 28 {
                continue;
            }
            let ntp = u64::from_be_bytes(part[8..16].try_into().unwrap());
            let ts = u32::from_be_bytes(part[16..20].try_into().unwrap());
            self.sync[i] = Some((ntp, ts));
            let msg = self.stats[i].reply(self.local, remote, ntp);
            let mut response = vec![36, ch, 0, msg.len() as u8];
            response.extend(msg);
            self.socket
                .write_all(&response)
                .map_err(|e| e.to_string())?;
        }
        Ok(false)
    }
    fn align(&mut self, rate: usize) {
        if self.aligned {
            return;
        }
        if let ([Some((vn, vt)), Some((an, at))], [Some(v), Some(a)]) = (self.sync, self.start) {
            let diff = an.wrapping_sub(vn) as i64 as f64 / 4294967296.
                + a.wrapping_sub(at) as i32 as f64 / rate as f64
                - v.wrapping_sub(vt) as i32 as f64 / 90000.;
            let offset = (diff.clamp(-2., 2.) * rate as f64).round() as i64;
            if offset > 0 {
                for _ in 0..offset {
                    self.pcm.push_front([0.; 2]);
                }
            } else {
                let n = (-offset) as usize;
                let cut = n.min(self.pcm.len());
                self.pcm.drain(..cut);
                self.trim = n - cut;
            }
            self.aligned = true;
        }
    }
    pub(super) fn samples(&mut self, n: usize) -> Result<Vec<[f32; 2]>> {
        let rate = self.audio.as_ref().unwrap().1.format.unwrap().rate;
        let mut bytes = self.pending.iter().map(Vec::len).sum::<usize>();
        let mut pictures = self
            .pending
            .iter()
            .filter(|v| v.get(1).is_some_and(|v| v & 128 != 0))
            .count();
        loop {
            self.align(rate);
            if self.pcm.len() >= n
                || pictures >= 3
                || bytes >= 8 * 1024 * 1024
                || self.pending.len() >= 4096
            {
                break;
            }
            let Some(p) = self.pump(true)? else { break };
            if !p.is_empty() {
                bytes += p.len();
                pictures += usize::from(p.get(1).is_some_and(|v| v & 128 != 0));
                self.pending.push_back(p);
            }
        }
        let take = n.min(self.pcm.len());
        let mut out: Vec<_> = self.pcm.drain(..take).collect();
        out.resize(n, [0.; 2]);
        Ok(out)
    }
}
#[test]
fn receiver_report_wrap_and_loss() {
    let mut stats = Stats::default();
    for seq in [65535u16, 0, 2] {
        let mut p = [0; 13];
        p[0] = 128;
        p[2..4].copy_from_slice(&seq.to_be_bytes());
        stats.record(&p, Format::new(0, None).unwrap())
    }
    let r = stats.reply(1, 0, 0x123456789abc0000);
    assert_eq!(r.len(), 56);
    assert_eq!(&r[12..16], &[64, 0, 0, 1]);
    assert_eq!(&r[16..20], &[0, 1, 0, 2]);
    assert_eq!(&r[24..28], &[0x56, 0x78, 0x9a, 0xbc]);
}

#[test]
fn late_packets_reduce_loss_without_replaying_audio() {
    let fmt = Format::new(0, None).unwrap();
    let mut stats = Stats::default();
    let mut playback = Receiver {
        format: Some(fmt),
        ..Default::default()
    };
    let mut p = [0u8; 13];
    p[0] = 128;
    p[1] = 8;
    stats.record(&p, fmt);
    assert!(stats.id.is_none());
    p[1] = 0;
    for (seq, plays, loss) in [
        (65535u16, true, [0, 0, 0, 0]),
        (1, true, [128, 0, 0, 1]),
        (0, false, [0, 0, 0, 0]),
        (1, false, [0, 255, 255, 255]),
        (3, true, [128, 0, 0, 0]),
    ] {
        p[2..4].copy_from_slice(&seq.to_be_bytes());
        stats.record(&p, fmt);
        assert_eq!(playback.packet(&p).is_some(), plays);
        let report = stats.reply(1, 0, 0);
        assert_eq!(&report[12..16], &loss);
    }
    assert_eq!(stats.high, 65539);
}

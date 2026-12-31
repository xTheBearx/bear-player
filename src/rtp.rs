// RFC 3550, RFC 3551 and RTSP/1.0 interleaved binary streams.
use crate::{Media, index};
#[path = "rtcp.rs"]
mod rtcp;
#[path = "rtp_avc.rs"]
mod video;
use std::{
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket},
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, String>;
mod session;
struct Control {
    socket: TcpStream,
    seq: u32,
    session: String,
    url: String,
    channel: u8,
    primary: Option<Format>,
    local: u32,
    stats: [rtcp::Stats; 2],
    audio: Option<(u8, Receiver)>,
    pcm: std::collections::VecDeque<[f32; 2]>,
    pending: std::collections::VecDeque<Vec<u8>>,
    start: [Option<u32>; 2],
    sync: [Option<(u64, u32)>; 2],
    aligned: bool,
    ended: bool,
    trim: usize,
}
impl Control {
    fn receive(&mut self) -> Result<Option<Vec<u8>>> {
        if let Some(p) = self.pending.pop_front() {
            return Ok(Some(p));
        }
        self.pump(false)
    }
    fn read_interleaved(&mut self) -> Result<Option<(u8, Vec<u8>)>> {
        let mut h = [0; 4];
        if let Err(e) = self.socket.read_exact(&mut h) {
            if e.kind() == ErrorKind::UnexpectedEof {
                return Ok(None);
            }
            return Err(e.to_string());
        }
        if h[0] != b'$' {
            return Err("Expected interleaved RTP".into());
        }
        let mut data = vec![0; u16::from_be_bytes([h[2], h[3]]) as usize];
        self.socket
            .read_exact(&mut data)
            .map_err(|e| e.to_string())?;
        Ok(Some((h[1], data)))
    }

    fn audio_packet(&mut self, data: &[u8]) -> Result<bool> {
        let Some((_, rx)) = &mut self.audio else {
            return Ok(false);
        };
        self.stats[1].record(data, rx.format.unwrap());
        if let Some(mut a) = rx.packet(data) {
            let stamp = u32::from_be_bytes(data[4..8].try_into().unwrap());
            self.start[1].get_or_insert(stamp);
            let cut = self.trim.min(a.len());
            self.trim -= cut;
            self.pcm.extend(a.drain(cut..));
            if self.pcm.len() > rx.format.unwrap().rate * 3 {
                return Err("RTSP audio exceeded three seconds of lead".into());
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn pump(&mut self, audio_only: bool) -> Result<Option<Vec<u8>>> {
        if self.ended {
            return Ok(None);
        }
        while let Some((channel, data)) = self.read_interleaved()? {
            if channel == self.channel {
                self.stats[0].record(&data, self.primary.unwrap());
                return Ok(Some(data));
            }
            if self.audio.as_ref().is_some_and(|a| channel == a.0) {
                if self.audio_packet(&data)? && audio_only {
                    return Ok(Some(Vec::new()));
                }
                continue;
            }
            let index = if channel == self.channel + 1 {
                0
            } else if self.audio.as_ref().is_some_and(|a| channel == a.0 + 1) {
                1
            } else {
                continue;
            };
            if self.report(index, channel, &data)? {
                self.ended = true;
                return Ok(None);
            }
        }
        Ok(None)
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        if !self.session.is_empty() {
            let _ = write!(
                self.socket,
                "TEARDOWN {} RTSP/1.0\r\nCSeq: {}\r\n{}\r\n",
                self.url,
                self.seq + 1,
                self.session
            );
        }
    }
}
#[derive(Clone, Copy)]
struct Format {
    pt: u8,
    rate: usize,
    channels: usize,
    tag: usize,
    bits: usize,
}
impl Format {
    fn preset(pt: u8) -> &'static str {
        match pt {
            0 => "PCMU/8000",
            8 => "PCMA/8000",
            10 => "L16/44100/2",
            11 => "L16/44100",
            _ => "",
        }
    }
    fn new(pt: u8, map: Option<&str>) -> Option<Self> {
        let mut fields = map.unwrap_or_else(|| Self::preset(pt)).split('/');
        let (tag, bits) = match fields.next()?.to_ascii_uppercase().as_str() {
            "PCMU" => (7, 8),
            "PCMA" => (6, 8),
            "L16" => (1, 16),
            "H264" => (264, 0),
            _ => return None,
        };
        let rate = fields.next()?.parse().ok()?;
        let channels = fields.next().unwrap_or("1").parse().ok()?;
        if tag == 264 && rate != 90000
            || !(1..=2).contains(&channels)
            || !(8000..=192000).contains(&rate)
        {
            return None;
        }
        Some(Self {
            pt,
            tag,
            bits,
            rate,
            channels,
        })
    }
}
enum Source {
    Socket(UdpSocket),
    Control(Box<Control>),
}
// Bound both the time spent waiting for a gap and the number of held datagrams.
const GAP_WAIT: Duration = Duration::from_millis(40);
const MAX_PENDING: usize = 32;
#[derive(Default)]
struct Reorder {
    pending: Vec<(u16, Instant, Vec<u8>)>,
}
impl Reorder {
    fn push(&mut self, seq: u16, data: Vec<u8>, now: Instant) {
        if !self.pending.iter().any(|p| p.0 == seq) {
            self.pending.push((seq, now, data));
        }
    }
    fn ready(&mut self, last: u16, now: Instant) -> Option<Vec<u8>> {
        let (i, first) = self
            .pending
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| p.0.wrapping_sub(last))?;
        if first.0 == last.wrapping_add(1)
            || self.pending.len() >= MAX_PENDING
            || self
                .pending
                .iter()
                .any(|p| now.duration_since(p.1) >= GAP_WAIT)
        {
            return Some(self.pending.swap_remove(i).2);
        }
        None
    }
}
pub(crate) struct Stream {
    reorder: Reorder,
    source: Source,
    video: Option<Box<video::Video>>,
    rx: Receiver,
}
#[derive(Default)]
struct Receiver {
    format: Option<Format>,
    ssrc: Option<u32>,
    last: Option<u16>,
    next: Option<u32>,
}
fn listen(addr: SocketAddr) -> Result<UdpSocket> {
    let socket = if let std::net::IpAddr::V4(group) = addr.ip()
        && group.is_multicast()
    {
        let socket =
            UdpSocket::bind((Ipv4Addr::UNSPECIFIED, addr.port())).map_err(|e| e.to_string())?;
        socket
            .join_multicast_v4(&group, &Ipv4Addr::UNSPECIFIED)
            .map_err(|e| e.to_string())?;
        socket
    } else {
        UdpSocket::bind(addr).map_err(|e| e.to_string())?
    };
    socket
        .set_read_timeout(Some(Duration::from_millis(200)))
        .map_err(|e| e.to_string())?;
    Ok(socket)
}
impl Source {
    fn open(url: &str) -> Result<(Self, Option<Format>, String)> {
        if let Some(bind) = url.strip_prefix("rtp://") {
            let (bind, fmt) = if let Some((ip, pt)) = bind.split_once("?h264=") {
                let pt = pt
                    .parse::<u8>()
                    .ok()
                    .filter(|p| (96..=127).contains(p))
                    .ok_or("Expected H.264 RTP payload number 96–127")?;
                (ip, Format::new(pt, Some("H264/90000")))
            } else {
                (bind, None)
            };
            let addr = bind
                .parse::<SocketAddr>()
                .map_err(|_| "Use rtp://IP:port")?;
            Ok((Self::Socket(listen(addr)?), fmt, String::new()))
        } else {
            let (control, format, params) = Control::connect(url)?;
            Ok((Self::Control(Box::new(control)), Some(format), params))
        }
    }
}
impl Stream {
    fn first_video(&mut self, m: &mut Media, params: &str) -> Result<()> {
        let mut v = Box::<video::Video>::default();
        v.setup(params).ok_or("Invalid RTP H.264 parameters")?;
        self.video = Some(v);
        if let Source::Control(c) = &self.source
            && let Some((_, rx)) = &c.audio
        {
            m.rate = rx.format.unwrap().rate as u32;
        }
        if !self.picture(m)? {
            return Err("No RTP keyframe".into());
        }
        Ok(())
    }

    pub(crate) fn open(url: &str) -> Result<Media> {
        let (source, format, params) = Source::open(url)?;
        let mut stream = Self {
            reorder: Reorder::default(),
            source,
            video: None,
            rx: Receiver {
                format,
                ..Default::default()
            },
        };
        let mut m = Media::default();
        if format.is_some_and(|f| f.tag == 264) {
            stream.first_video(&mut m, &params)?;
        } else {
            m.samples = stream.read()?.ok_or("No RTP packets")?.into();
            m.rate = stream.rx.format.unwrap().rate as u32;
        }
        m.rtp = Some(Box::new(stream));
        Ok(m)
    }
    pub(crate) fn read(&mut self) -> Result<Option<Vec<[f32; 2]>>> {
        let start = Instant::now();
        while let Some(data) = self.receive(start)? {
            if let Some(v) = self.rx.packet(&data) {
                return Ok(Some(v));
            }
        }
        Ok(None)
    }
    fn picture(&mut self, m: &mut Media) -> Result<bool> {
        let start = Instant::now();
        while let Some(data) = self.receive(start)? {
            let last = self.rx.last;
            let Some((p, ts, seq, ssrc, f)) = self.rx.payload(&data) else {
                continue;
            };
            self.rx.last = Some(seq);
            self.rx.ssrc = Some(ssrc);
            if f.tag != 264 {
                return Err("Expected AVC".into());
            }
            if self.video.as_mut().ok_or("Video closed")?.packet(
                m,
                p,
                ts,
                last.is_some_and(|v| v.wrapping_add(1) != seq),
                data[1] & 128 != 0,
            ) {
                if let Source::Control(c) = &mut self.source {
                    c.start[0].get_or_insert(ts);
                }
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn ordered(&mut self, data: Vec<u8>) -> Result<Option<Vec<u8>>> {
        let Source::Socket(socket) = &self.source else {
            return Ok(Some(data));
        };
        let Some(last) = self.rx.last else {
            return Ok(Some(data));
        };
        let Some((_, _, seq, _, _)) = self.rx.payload(&data) else {
            return Ok(None);
        };
        if seq != last.wrapping_add(1) {
            if self.reorder.pending.is_empty() {
                socket
                    .set_read_timeout(Some(Duration::from_millis(5)))
                    .map_err(|e| e.to_string())?;
            }
            self.reorder.push(seq, data, Instant::now());
            return Ok(None);
        }
        Ok(Some(data))
    }

    fn pending(&mut self) -> Result<Option<Vec<u8>>> {
        if let Some(last) = self.rx.last
            && let Some(packet) = self.reorder.ready(last, Instant::now())
        {
            if self.reorder.pending.is_empty()
                && let Source::Socket(socket) = &self.source
            {
                socket
                    .set_read_timeout(Some(Duration::from_millis(200)))
                    .map_err(|e| e.to_string())?;
            }
            return Ok(Some(packet));
        }
        Ok(None)
    }
    fn receive(&mut self, start: Instant) -> Result<Option<Vec<u8>>> {
        loop {
            index::active().ok_or("Open cancelled")?;
            if start.elapsed() > Duration::from_secs(12) {
                return Err("Timed out waiting for RTP media".into());
            }
            if let Some(packet) = self.pending()? {
                return Ok(Some(packet));
            }
            let socket = match &mut self.source {
                Source::Socket(socket) => socket,
                Source::Control(c) => return c.receive(),
            };
            let mut buf = vec![0; 65536];
            match socket.recv_from(&mut buf) {
                Ok((n, _)) => buf.truncate(n),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    continue;
                }
                Err(e) => return Err(e.to_string()),
            }
            if let Some(packet) = self.ordered(buf)? {
                return Ok(Some(packet));
            }
        }
    }
}
impl Receiver {
    fn body(b: &[u8]) -> Option<&[u8]> {
        let mut start = 12 + 4 * (b[0] as usize & 15);
        if b[0] & 16 != 0 {
            start +=
                4 + 4 * u16::from_be_bytes(b.get(start + 2..start + 4)?.try_into().ok()?) as usize
        }
        let pad = if b[0] & 32 != 0 {
            *b.last()? as usize
        } else {
            0
        };
        let payload = b.get(start..b.len().checked_sub(pad)?)?;
        if payload.is_empty() {
            return None;
        }
        Some(payload)
    }
    fn payload<'a>(&self, b: &'a [u8]) -> Option<(&'a [u8], u32, u16, u32, Format)> {
        if b.len() < 12 || b[0] >> 6 != 2 {
            return None;
        }
        let pt = b[1] & 127;
        let f = self.format.or_else(|| Format::new(pt, None))?;
        if pt != f.pt {
            return None;
        }
        let seq = u16::from_be_bytes([b[2], b[3]]);
        let ts = u32::from_be_bytes(b[4..8].try_into().ok()?);
        let ssrc = u32::from_be_bytes(b[8..12].try_into().ok()?);
        if self.ssrc.is_some_and(|id| id != ssrc)
            || self
                .last
                .is_some_and(|last| seq.wrapping_sub(last) as i16 <= 0)
        {
            return None;
        }
        let payload = Self::body(b)?;
        Some((payload, ts, seq, ssrc, f))
    }
    fn packet(&mut self, b: &[u8]) -> Option<Vec<[f32; 2]>> {
        let (payload, ts, seq, ssrc, f) = self.payload(b)?;
        if f.tag == 264 {
            return None;
        }
        let mut m = Media::default();
        let gap = ts.wrapping_sub(self.next.unwrap_or(ts)) as usize;
        if gap <= f.rate / 2 {
            m.samples.resize(gap)
        }
        let before = m.samples.len();
        m.pcm(payload, f.rate, f.channels, f.bits, f.tag, true)?;
        self.ssrc = Some(ssrc);
        self.last = Some(seq);
        self.next = Some(ts.wrapping_add((m.samples.len() - before) as u32));
        self.format = Some(f);
        Some(m.samples.into_pairs())
    }
}

impl Media {
    /// Return whether the controlled RTP session has an audio track.
    pub fn has_rtp_audio(&self) -> bool {
        self.rtp
            .as_ref()
            .is_some_and(|s| matches!(&s.source,Source::Control(c) if c.audio.is_some()))
    }
    /// Request stereo PCM frames from a controlled RTP session. An absent audio
    /// track yields an empty vector. Read or decode failures return a message.
    pub fn rtp_audio(&mut self, frames: usize) -> Result<Vec<[f32; 2]>> {
        if let Some(s) = self.rtp.as_mut()
            && let Source::Control(c) = &mut s.source
            && c.audio.is_some()
        {
            return c.samples(frames);
        }
        Ok(vec![])
    }
    /// Take a buffered picture or read and decode the next RTP picture. Returns
    /// owned frame bytes, `None` when no picture is produced or an error
    /// message for a closed or failed stream.
    pub fn next_rtp_frame(&mut self) -> Result<Option<Vec<u8>>> {
        if let Some(frame) = self.frames.pop() {
            return Ok(Some(frame));
        }
        let mut stream = self.rtp.take().ok_or("RTP closed")?;
        let got = stream.picture(self);
        self.rtp = Some(stream);
        if !got? {
            return Ok(None);
        }
        Ok(self.frames.pop())
    }
}

#[cfg(test)]
mod tests;

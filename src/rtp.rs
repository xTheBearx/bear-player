// RFC 3550, RFC 3551 and RTSP/1.0 interleaved binary streams.
use crate::{Media, index};
#[path = "rtcp.rs"]
mod rtcp;
#[path = "rtp_avc.rs"]
mod video;
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket},
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, String>;
fn field<'a>(header: &'a str, key: &str) -> Option<&'a str> {
    header
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
}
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
    fn request(&mut self, verb: &str, url: &str, extra: &str) -> Result<(String, String)> {
        self.seq += 1;
        write!(
            self.socket,
            "{verb} {url} RTSP/1.0\r\nCSeq: {}\r\n{extra}{}\r\n",
            self.seq, self.session
        )
        .map_err(|e| e.to_string())?;
        let mut bytes = vec![];
        while !bytes.ends_with(b"\r\n\r\n") {
            if bytes.len() > 32768 {
                return Err("RTSP headers too large".into());
            }
            let mut byte = [0];
            self.socket
                .read_exact(&mut byte)
                .map_err(|e| e.to_string())?;
            bytes.push(byte[0])
        }
        let header = String::from_utf8(bytes).map_err(|_| "Invalid RTSP response")?;
        if !header.starts_with("RTSP/1.0 200 ")
            || field(&header, "CSeq").and_then(|v| v.parse::<u32>().ok()) != Some(self.seq)
        {
            return Err("RTSP server rejected the request".into());
        }
        let n = field(&header, "Content-Length")
            .unwrap_or("0")
            .parse::<usize>()
            .map_err(|_| "Invalid body length")?;
        if n > 1 << 20 {
            return Err("Oversized RTSP response".into());
        }
        let mut body = vec![0; n];
        self.socket
            .read_exact(&mut body)
            .map_err(|e| e.to_string())?;
        Ok((
            header,
            String::from_utf8(body).map_err(|_| "Invalid session description")?,
        ))
    }
    fn connect(url: &str) -> Result<(Self, Format, String)> {
        let name = url
            .strip_prefix("rtsp://")
            .ok_or("Expected RTSP")?
            .split('/')
            .next()
            .unwrap();
        if name.is_empty()
            || name.contains('@')
            || url.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err("Invalid RTSP address".into());
        }
        let addr = if name.contains(':') && !name.ends_with(']') {
            name.to_owned()
        } else {
            format!("{name}:554")
        };
        let socket = addr
            .to_socket_addrs()
            .map_err(|e| e.to_string())?
            .find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(8)).ok())
            .ok_or("Cannot connect to RTSP server")?;
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| e.to_string())?;
        socket
            .set_write_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| e.to_string())?;
        let mut c = Self {
            socket,
            seq: 0,
            session: String::new(),
            url: url.to_owned(),
            channel: 0,
            primary: None,
            stats: Default::default(),
            local: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos()
                ^ std::process::id(),
            audio: None,
            pcm: Default::default(),
            pending: Default::default(),
            start: [None; 2],
            sync: [None; 2],
            aligned: false,
            ended: false,
            trim: 0,
        };
        let (h, sdp) = c.request("DESCRIBE", url, "Accept: application/sdp\r\n")?;
        let mut video = None;
        let mut audio = None;
        for part in sdp.split("\nm=").skip(1) {
            let part = part.trim_end_matches('\r');
            let mut lines = part.lines();
            let mut items = lines.next().unwrap_or_default().split_whitespace();
            let kind = items.next();
            if !matches!(kind, Some("audio" | "video")) {
                continue;
            }
            items.next();
            if items.next() != Some("RTP/AVP") {
                continue;
            }
            let control = lines
                .find_map(|s| s.strip_prefix("a=control:"))
                .unwrap_or("*");
            for value in items {
                let Ok(pt) = value.parse::<u8>() else {
                    continue;
                };
                let map = part
                    .lines()
                    .find_map(|s| s.strip_prefix(&format!("a=rtpmap:{pt} ")));
                if let Some(format) = Format::new(pt, map)
                    && (format.tag == 264) == (kind == Some("video"))
                {
                    let params = part
                        .lines()
                        .find_map(|s| s.strip_prefix(&format!("a=fmtp:{pt} ")))
                        .unwrap_or_default();
                    let slot = if format.tag == 264 {
                        &mut video
                    } else {
                        &mut audio
                    };
                    slot.get_or_insert((format, control, params.to_owned()));
                    break;
                }
            }
        }
        let (format, track, params) = video
            .or_else(|| audio.take())
            .ok_or("Expected H.264, PCMA, PCMU or L16")?;
        for (i, (fmt, track)) in std::iter::once((format, track))
            .chain(audio.map(|(f, t, _)| (f, t)))
            .enumerate()
        {
            let base = field(&h, "Content-Base").unwrap_or(url);
            let path = if track == "*" {
                url.to_owned()
            } else if track.starts_with("rtsp://") {
                track.to_owned()
            } else if track.starts_with('/') {
                format!("rtsp://{name}{track}")
            } else {
                format!("{}/{}", base.trim_end_matches('/'), track)
            };
            if path.chars().any(|v| v.is_control() || v.is_whitespace()) {
                return Err("Invalid RTSP control address".into());
            }
            let (h, _) = c.request(
                "SETUP",
                &path,
                &format!(
                    "Transport: RTP/AVP/TCP;unicast;interleaved={}-{}\r\n",
                    2 * i,
                    2 * i + 1
                ),
            )?;
            let transport = field(&h, "Transport").ok_or("Missing RTSP transport")?;
            let channel: u8 = transport
                .split("interleaved=")
                .nth(1)
                .and_then(|v| v.split('-').next()?.parse().ok())
                .ok_or("RTSP requires interleaved TCP")?;
            let id = field(&h, "Session")
                .ok_or("Missing RTSP session")?
                .split(';')
                .next()
                .unwrap();
            if id.is_empty() || id.chars().any(char::is_control) {
                return Err("Invalid RTSP session".into());
            }
            let session = format!("Session: {id}\r\n");
            if channel == 255 {
                return Err("Invalid RTSP channel".into());
            }
            if i == 0 {
                c.channel = channel;
                c.primary = Some(fmt);
                c.session = session;
            } else {
                if c.session != session || channel.abs_diff(c.channel) < 2 {
                    return Err("Conflicting RTSP session or channels".into());
                }
                c.audio = Some((
                    channel,
                    Receiver {
                        format: Some(fmt),
                        ..Default::default()
                    },
                ));
            }
        }
        c.request("PLAY", url, "Range: npt=0.000-\r\n")?;
        Ok((c, format, params))
    }
    fn receive(&mut self) -> Result<Option<Vec<u8>>> {
        if let Some(p) = self.pending.pop_front() {
            return Ok(Some(p));
        }
        self.pump(false)
    }
    fn pump(&mut self, audio_only: bool) -> Result<Option<Vec<u8>>> {
        if self.ended {
            return Ok(None);
        }
        let mut h = [0; 4];
        loop {
            if let Err(e) = self.socket.read_exact(&mut h) {
                if e.kind() == std::io::ErrorKind::UnexpectedEof {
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
            if h[1] == self.channel {
                self.stats[0].record(&data, self.primary.unwrap());
                return Ok(Some(data));
            }
            if let Some((channel, rx)) = &mut self.audio
                && h[1] == *channel
            {
                self.stats[1].record(&data, rx.format.unwrap());
                if let Some(mut a) = rx.packet(&data) {
                    let stamp = u32::from_be_bytes(data[4..8].try_into().unwrap());
                    self.start[1].get_or_insert(stamp);
                    let cut = self.trim.min(a.len());
                    self.trim -= cut;
                    self.pcm.extend(a.drain(cut..));
                    if self.pcm.len() > rx.format.unwrap().rate * 3 {
                        return Err("RTSP audio exceeded three seconds of lead".into());
                    }
                    if audio_only {
                        return Ok(Some(Vec::new()));
                    }
                }
                continue;
            }
            let index = if h[1] == self.channel + 1 {
                0
            } else if self.audio.as_ref().is_some_and(|a| h[1] == a.0 + 1) {
                1
            } else {
                continue;
            };
            if self.report(index, h[1], &data)? {
                self.ended = true;
                return Ok(None);
            }
        }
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
    fn new(pt: u8, map: Option<&str>) -> Option<Self> {
        let mut fields = map
            .unwrap_or(match pt {
                0 => "PCMU/8000",
                8 => "PCMA/8000",
                10 => "L16/44100/2",
                11 => "L16/44100",
                _ => "",
            })
            .split('/');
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
    Control(Control),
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
impl Stream {
    pub(crate) fn open(url: &str) -> Result<Media> {
        let (source, format, params) = if let Some(bind) = url.strip_prefix("rtp://") {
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
            let socket = if let std::net::IpAddr::V4(group) = addr.ip()
                && group.is_multicast()
            {
                let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, addr.port()))
                    .map_err(|e| e.to_string())?;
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
            (Source::Socket(socket), fmt, String::new())
        } else {
            let (control, format, params) = Control::connect(url)?;
            (Source::Control(control), Some(format), params)
        };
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
            let mut v = Box::<video::Video>::default();
            v.setup(&params).ok_or("Invalid RTP H.264 parameters")?;
            stream.video = Some(v);
            if let Source::Control(c) = &stream.source
                && let Some((_, rx)) = &c.audio
            {
                m.rate = rx.format.unwrap().rate as u32;
            }
            if !stream.picture(&mut m)? {
                return Err("No RTP keyframe".into());
            }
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
    fn receive(&mut self, start: Instant) -> Result<Option<Vec<u8>>> {
        loop {
            index::active().ok_or("Open cancelled")?;
            if start.elapsed() > Duration::from_secs(12) {
                return Err("Timed out waiting for RTP media".into());
            }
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
            let data = match &mut self.source {
                Source::Control(c) => match c.receive()? {
                    Some(v) => v,
                    None => return Ok(None),
                },
                Source::Socket(socket) => {
                    let mut buf = vec![0; 65536];
                    match socket.recv_from(&mut buf) {
                        Ok((n, _)) => buf.truncate(n),
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) =>
                        {
                            continue;
                        }
                        Err(e) => return Err(e.to_string()),
                    }
                    buf
                }
            };
            if let Source::Socket(socket) = &self.source
                && let Some(last) = self.rx.last
            {
                let Some((_, _, seq, _, _)) = self.rx.payload(&data) else {
                    continue;
                };
                if seq != last.wrapping_add(1) {
                    if self.reorder.pending.is_empty() {
                        socket
                            .set_read_timeout(Some(Duration::from_millis(5)))
                            .map_err(|e| e.to_string())?;
                    }
                    self.reorder.push(seq, data, Instant::now());
                    continue;
                }
            }
            return Ok(Some(data));
        }
    }
}
impl Receiver {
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
    pub fn has_rtp_audio(&self) -> bool {
        self.rtp
            .as_ref()
            .is_some_and(|s| matches!(&s.source,Source::Control(c) if c.audio.is_some()))
    }
    pub fn rtp_audio(&mut self, frames: usize) -> Result<Vec<[f32; 2]>> {
        if let Some(s) = self.rtp.as_mut()
            && let Source::Control(c) = &mut s.source
            && c.audio.is_some()
        {
            return c.samples(frames);
        }
        Ok(vec![])
    }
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

#[test]
fn reorder_wrap_duplicate_timeout_and_capacity() {
    let mut q = Reorder::default();
    let now = Instant::now();
    q.push(1, vec![1], now);
    q.push(1, vec![9], now);
    assert_eq!(q.ready(65535, now), None);
    q.push(0, vec![0], now);
    assert_eq!(q.ready(65535, now), Some(vec![0]));
    assert_eq!(q.ready(0, now), Some(vec![1]));
    assert!(q.pending.is_empty());
    q.push(5, vec![5], now);
    q.push(3, vec![3], now + GAP_WAIT / 2);
    assert_eq!(q.ready(1, now + GAP_WAIT), Some(vec![3]));
    assert_eq!(q.ready(3, now + GAP_WAIT), Some(vec![5]));
    for i in 0..MAX_PENDING {
        q.push(10 + i as u16, vec![i as u8], now);
    }
    assert_eq!(q.ready(5, now), Some(vec![0]));
}

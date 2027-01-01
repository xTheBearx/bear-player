//! RTSP session negotiation and interleaved transport setup.
use super::*;
fn field<'a>(header: &'a str, key: &str) -> Option<&'a str> {
    header
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
}

fn authority(url: &str) -> Result<&str> {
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
    Ok(name)
}
fn socket(name: &str) -> Result<TcpStream> {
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
    Ok(socket)
}
fn control_path(url: &str, name: &str, base: &str, track: &str) -> Result<String> {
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
    Ok(path)
}
fn transport(h: &str) -> Result<(u8, String)> {
    let transport = field(h, "Transport").ok_or("Missing RTSP transport")?;
    let channel: u8 = transport
        .split("interleaved=")
        .nth(1)
        .and_then(|v| v.split('-').next()?.parse().ok())
        .ok_or("RTSP requires interleaved TCP")?;
    let id = field(h, "Session")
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
    Ok((channel, session))
}

struct Track<'a> {
    format: Format,
    control: &'a str,
    params: &'a str,
}

fn mapped_payload<'a>(
    part: &'a str,
    control: &'a str,
    kind: Option<&str>,
    items: impl Iterator<Item = &'a str>,
) -> Option<Track<'a>> {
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
            return Some(Track {
                format,
                control,
                params,
            });
        }
    }
    None
}
fn track(part: &str) -> Option<Track<'_>> {
    let part = part.trim_end_matches('\r');
    let mut lines = part.lines();
    let mut items = lines.next().unwrap_or_default().split_whitespace();
    let kind = items.next();
    if !matches!(kind, Some("audio" | "video")) {
        return None;
    }
    items.next();
    if items.next() != Some("RTP/AVP") {
        return None;
    }
    let control = lines
        .find_map(|s| s.strip_prefix("a=control:"))
        .unwrap_or("*");
    mapped_payload(part, control, kind, items)
}
fn tracks(sdp: &str) -> Result<(Track<'_>, Option<Track<'_>>)> {
    let mut video = None;
    let mut audio = None;
    for t in sdp.split("\nm=").skip(1).filter_map(track) {
        let slot = if t.format.tag == 264 {
            &mut video
        } else {
            &mut audio
        };
        slot.get_or_insert(t);
    }
    let primary = video
        .or_else(|| audio.take())
        .ok_or("Expected H.264, PCMA, PCMU or L16")?;
    Ok((primary, audio))
}

fn response(socket: &mut impl Read, seq: u32) -> Result<(String, String)> {
    let mut bytes = vec![];
    while !bytes.ends_with(b"\r\n\r\n") {
        if bytes.len() > 32768 {
            return Err("RTSP headers too large".into());
        }
        let mut byte = [0];
        socket.read_exact(&mut byte).map_err(|e| e.to_string())?;
        bytes.push(byte[0])
    }
    let header = String::from_utf8(bytes).map_err(|_| "Invalid RTSP response")?;
    if !header.starts_with("RTSP/1.0 200 ")
        || field(&header, "CSeq").and_then(|v| v.parse::<u32>().ok()) != Some(seq)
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
    socket.read_exact(&mut body).map_err(|e| e.to_string())?;
    Ok((
        header,
        String::from_utf8(body).map_err(|_| "Invalid session description")?,
    ))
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
        response(&mut self.socket, self.seq)
    }

    fn new(socket: TcpStream, url: &str) -> Self {
        Self {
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
        }
    }
    fn setup(&mut self, path: &str, i: usize, fmt: Format) -> Result<()> {
        let (h, _) = self.request(
            "SETUP",
            path,
            &format!(
                "Transport: RTP/AVP/TCP;unicast;interleaved={}-{}\r\n",
                2 * i,
                2 * i + 1
            ),
        )?;
        let (channel, session) = transport(&h)?;
        if i == 0 {
            self.channel = channel;
            self.primary = Some(fmt);
            self.session = session;
        } else {
            if self.session != session || channel.abs_diff(self.channel) < 2 {
                return Err("Conflicting RTSP session or channels".into());
            }
            self.audio = Some((
                channel,
                Receiver {
                    format: Some(fmt),
                    ..Default::default()
                },
            ));
        }
        Ok(())
    }

    pub(super) fn connect(url: &str) -> Result<(Self, Format, String)> {
        let name = authority(url)?;
        let mut c = Self::new(socket(name)?, url);
        let (h, sdp) = c.request("DESCRIBE", url, "Accept: application/sdp\r\n")?;
        let (primary, audio) = tracks(&sdp)?;
        let base = field(&h, "Content-Base").unwrap_or(url);
        for (i, t) in std::iter::once(&primary).chain(audio.iter()).enumerate() {
            let path = control_path(url, name, base, t.control)?;
            c.setup(&path, i, t.format)?;
        }
        c.request("PLAY", url, "Range: npt=0.000-\r\n")?;
        Ok((c, primary.format, primary.params.to_owned()))
    }
}

#[test]
fn negotiated_tracks_prefer_video_and_keep_first_supported_audio() {
    let sdp = "v=0\nm=audio 0 RTP/AVP 95 8\na=control:audio\nm=video 0 RTP/AVP 96\n";
    let sdp =
        format!("{sdp}a=rtpmap:96 H264/90000\na=fmtp:96 packetization-mode=1\nm=audio 0 RTP/AVP 0");
    let (picture, audio) = tracks(&sdp).unwrap();
    assert_eq!(picture.format.pt, 96);
    assert_eq!(picture.params, "packetization-mode=1");
    assert_eq!(picture.control, "*");
    let audio = audio.unwrap();
    assert_eq!((audio.format.pt, audio.control), (8, "audio"));
    let (primary, secondary) = tracks("v=0\nm=audio 0 RTP/AVP 0").unwrap();
    assert_eq!(primary.format.pt, 0);
    assert!(secondary.is_none());
}

#[test]
fn interleaved_setup_requires_a_session_and_channel_pair() {
    let response = "Transport: RTP/AVP/TCP;interleaved=2-3\r\nSession: abc;timeout=20\r\n";
    assert_eq!(
        transport(response).unwrap(),
        (2, "Session: abc\r\n".to_owned())
    );
    assert!(transport(&response.replace("2-3", "255-256")).is_err());
    assert!(transport(&response.replace("abc", "")).is_err());
}

// Open remote media and stream radio packets through bounded buffers.
#[path = "dash.rs"]
mod dash;
// curl provides HTTP and TLS transport only. All media parsing, indexing
// and decoding stays within the player. No shell, config file or URL globbing.
use crate::{Media, aac, ac3, index, mp2, mp3};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    time::Duration,
};
static BUFFER: AtomicUsize = AtomicUsize::new(256);
/// Set the process-wide network buffer target in KiB, clamped to 32 through
/// 8,192.
pub fn set_buffer(kib: usize) {
    BUFFER.store(kib.clamp(32, 8192), Ordering::Relaxed)
}
/// Recognise supported URL prefixes without opening a connection. This only
/// identifies a transport and does not validate the address.
pub fn remote(p: &Path) -> bool {
    p.to_str().is_some_and(|s| {
        s.starts_with("https://")
            || s.starts_with("http://")
            || s.starts_with("radio+https://")
            || s.starts_with("radio+http://")
            || s.starts_with("rtp://")
            || s.starts_with("rtsp://")
    })
}
fn check(url: &str) -> Result<(), String> {
    let host = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .and_then(|s| s.split(['/', '?', '#']).next())
        .ok_or("Use an HTTP or HTTPS address")?;
    if host.is_empty()
        || host.contains('@')
        || url.len() > 8192
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err("Invalid media address".into());
    }
    Ok(())
}
struct Transfer {
    child: Child,
    rx: Receiver<Result<Vec<u8>, String>>,
}
impl Drop for Transfer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Transfer {
    fn curl(url: &str) -> std::process::Command {
        let mut request = crate::system::program("curl");
        let redirects = if url.starts_with("https:") {
            "=https"
        } else {
            "=http,https"
        };
        request.args(["--disable", "--globoff", "--silent", "--fail", "--location"]);
        request.args([
            "--max-redirs",
            "5",
            "--proto",
            "=http,https",
            "--proto-redir",
            redirects,
        ]);
        request.args([
            "--connect-timeout",
            "12",
            "--speed-limit",
            "1",
            "--speed-time",
            "25",
        ]);
        request.args(["--no-buffer", "--url", url]);
        request
    }
    fn start(url: &str) -> Result<Self, String> {
        check(url)?;
        let mut child = Self::curl(url)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Cannot start curl: {e}"))?;
        let stdout = child.stdout.take().ok_or("Missing curl output")?;
        let (tx, rx) = mpsc::sync_channel(BUFFER.load(Ordering::Relaxed) / 16);
        let transfer = Self { child, rx };
        std::thread::Builder::new()
            .name("bear-http".into())
            .spawn(move || Self::pump(stdout, tx))
            .map_err(|e| e.to_string())?;
        Ok(transfer)
    }
    fn pump(mut stdout: impl Read, tx: mpsc::SyncSender<Result<Vec<u8>, String>>) {
        let mut buf = [0; 16384];
        loop {
            match stdout.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(Ok(buf[..n].to_vec())).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                    break;
                }
            }
        }
    }
    fn chunk(&mut self) -> Result<Option<Vec<u8>>, String> {
        loop {
            index::active().ok_or("Open cancelled")?;
            match self.rx.recv_timeout(Duration::from_millis(100)) {
                Ok(r) => return r.map(Some),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    let status = self.child.wait().map_err(|e| e.to_string())?;
                    if !status.success() {
                        return Err(format!("Media transfer failed ({status})"));
                    }
                    return Ok(None);
                }
            }
        }
    }
    fn copy(url: &str, dest: &mut impl Write, limit: u64) -> Result<u64, String> {
        let mut t = Self::start(url)?;
        let mut size = 0;
        while let Some(chunk) = t.chunk()? {
            size += chunk.len() as u64;
            if size > limit {
                return Err("Media transfer exceeds the configured limit".into());
            }
            dest.write_all(&chunk).map_err(|e| e.to_string())?
        }
        if size == 0 {
            return Err("Server returned no media".into());
        }
        Ok(size)
    }
}
/// Owner of a temporary download. Dropping it attempts to delete the file.
pub struct Temp(PathBuf);
impl Temp {
    /// Borrow the local path while the temporary download is alive.
    pub fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn create() -> Result<(Temp, File), String> {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    for _ in 0..64 {
        let path = std::env::temp_dir().join(format!(
            "bear-net-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let mut opt = File::options();
        opt.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opt.mode(0o600);
        }
        match opt.open(&path) {
            Ok(file) => return Ok((Temp(path), file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Unable to reserve a temporary file".into())
}
fn resolve(base: &str, path: &str) -> Result<String, String> {
    if path.starts_with("//") || path.contains("://") && !path.starts_with("http") {
        return Err("Unsupported playlist address".into());
    }
    let base = base.split(['?', '#']).next().unwrap();
    let authority = base
        .split_once("://")
        .ok_or("Invalid playlist")?
        .1
        .split('/')
        .next()
        .unwrap();
    let prefix = &base[..base.find("://").unwrap() + 3 + authority.len()];
    let url = if path.contains("://") {
        path.to_owned()
    } else if path.starts_with('/') {
        format!("{prefix}{path}")
    } else if base == prefix {
        format!("{prefix}/{path}")
    } else {
        format!("{}/{path}", base.rsplit_once('/').unwrap().0)
    };
    check(&url)?;
    if !url.strip_prefix(prefix).is_some_and(|s| s.starts_with('/')) {
        return Err("Cross-origin segment URL".into());
    }
    Ok(url)
}
#[path = "hls.rs"]
pub(crate) mod hls;
/// Fetch finite resources in the network-capable parent, then pass a
/// read-only descriptor to the same worker used for a local file.
pub enum Source {
    /// Complete local download. Keep the owner alive until the reader opens it.
    File(Temp),
    /// Live media that retains its streaming state.
    Live(Box<Media>),
}
/// With scanning requested, a stream must resolve to a complete download.
/// In particular, wait to start a decoder until we know whether HLS is live.
pub fn fetch(
    path: &Path,
    track: usize,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    require_file: bool,
) -> Result<Source, String> {
    index::interruptible(cancel, || {
        let url = path.to_str().ok_or("Invalid network path")?;
        let unscannable = "Scan before playback needs a complete file";
        if url.starts_with("rtp://") || url.starts_with("rtsp://") || url.starts_with("radio+") {
            if require_file {
                return Err(unscannable.into());
            }
            return open(path, track).map(Box::new).map(Source::Live);
        }
        let (guard, live) = download(url)?;
        if live.is_none() {
            return Ok(Source::File(guard));
        }
        if require_file {
            return Err(unscannable.into());
        }
        let mut m = Media::playback_track(&guard.0, track)?;
        m.hls = live;
        m.temporary = Some(guard);
        Ok(Source::Live(Box::new(m)))
    })
}

#[test]
fn complete_files_only_disallows_live_transports_before_open() {
    for address in ["radio+http://", "radio+https://", "rtp://", "rtsp://"] {
        let result = fetch(Path::new(address), 0, Default::default(), true);
        assert!(matches!(result, Err(reason) if reason.contains("complete file")));
    }
}
fn download(url: &str) -> Result<(Temp, Option<hls::Live>), String> {
    check(url)?;
    let limit = std::env::var("BEAR_NETWORK_MIB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(8192)
        .clamp(1, 1048576)
        << 20;
    let (guard, mut file) = create()?;
    let name = url.split(['?', '#']).next().unwrap().to_ascii_lowercase();
    let mut live = None;
    if name.ends_with(".mpd") {
        dash::fetch(url, &mut file, limit)?
    } else if name.ends_with(".m3u8") {
        live = hls::open(url, &mut file, limit)?
    } else {
        Transfer::copy(url, &mut file, limit)?;
    }
    drop(file);
    Ok((guard, live))
}
pub(crate) fn open(path: &Path, track: usize) -> Result<Media, String> {
    let url = path.to_str().ok_or("Invalid network path")?;
    if url.starts_with("rtp://") || url.starts_with("rtsp://") {
        return crate::rtp::Stream::open(url);
    }
    if let Some(url) = url.strip_prefix("radio+") {
        return Radio::open(url);
    }
    let (guard, live) = download(url)?;
    let mut m = Media::playback_track(&guard.0, track)
        .map_err(|_| "Unsupported or invalid network media")?;
    m.hls = live;
    m.temporary = Some(guard);
    Ok(m)
}

pub(crate) struct Radio {
    input: Transfer,
    bytes: Vec<u8>,
    pos: usize,
    mp: mp3::Decoder,
    layer2: mp2::Decoder,
    aac: aac::Decoder,
    ac: ac3::Decoder,
    rate: u32,
}
impl Radio {
    fn open(url: &str) -> Result<Media, String> {
        let mut radio = Self {
            input: Transfer::start(url)?,
            bytes: vec![],
            pos: 0,
            mp: Default::default(),
            layer2: Default::default(),
            aac: Default::default(),
            ac: Default::default(),
            rate: 0,
        };
        radio.ensure(10)?;
        if radio.bytes.starts_with(b"ID3") {
            let len = mp3::offset(&radio.bytes)
                .filter(|&v| v < 16 << 20)
                .ok_or("Invalid radio metadata")?;
            radio.ensure(len)?;
            radio.pos = len;
        }
        let first = radio.read()?.ok_or("Empty radio stream")?;
        Ok(Media {
            rate: radio.rate,
            samples: first,
            radio: Some(Box::new(radio)),
            ..Media::default()
        })
    }
    fn ensure(&mut self, n: usize) -> Result<bool, String> {
        while self.bytes.len() - self.pos < n {
            match self.input.chunk()? {
                Some(chunk) => self.bytes.extend_from_slice(&chunk),
                None => return Ok(false),
            }
        }
        Ok(true)
    }
    fn radio_packet(&mut self) -> Result<(usize, usize), String> {
        let h = &self.bytes[self.pos..];
        let (rate, mut len) = mp3::header(h)
            .or_else(|| ac3::header(h))
            .or_else(|| mp2::header(h).map(|(r, n, _)| (r, n)))
            .or_else(|| aac::header(h).map(|(i, _, _, len)| (aac::RATES[i], len)))
            .ok_or("Expected an MP3, MP2, ADTS AAC or AC-3 radio stream")?;
        if ac3::header(h).is_some() {
            let samples = ac3::unit(h).ok_or("Invalid Dolby frame")?;
            let mut id = 0;
            while self.ensure(len + 7)? {
                let next = &self.bytes[self.pos + len..];
                if !ac3::dependent(next) {
                    break;
                }
                len += ac3::extension_size(next, id, rate, samples)
                    .ok_or("Invalid E-AC-3 extension")?;
                id += 1;
            }
        }
        Ok((rate, len))
    }
    fn decode_radio(
        &mut self,
        len: usize,
        mut rate: usize,
    ) -> Result<(crate::surround::Pcm, usize), String> {
        let data = &self.bytes[self.pos..self.pos + len];
        self.pos += len;
        let mut pcm = crate::surround::Pcm::default();
        if let Some((i, n, start, _)) = aac::header(data) {
            self.aac
                .packet(&data[start..], i, n, &mut pcm)
                .ok_or("Invalid AAC radio packet")?;
            if self.aac.enhanced {
                rate *= 2
            }
        } else if mp2::header(data).is_some() {
            self.layer2
                .frame(data, &mut pcm)
                .ok_or("Invalid MP2 radio packet")?;
        } else if ac3::header(data).is_some() {
            self.ac
                .frame(data, &mut pcm)
                .ok_or("Invalid AC-3 radio packet")?;
        } else {
            self.mp
                .frame(data, &mut pcm)
                .ok_or("Invalid MP3 radio packet")?
        }
        Ok((pcm, rate))
    }
    fn read(&mut self) -> Result<Option<crate::surround::Pcm>, String> {
        if self.pos >= 32768 {
            self.bytes.drain(..self.pos);
            self.pos = 0
        }
        if !self.ensure(7)? {
            return Ok(None);
        }
        let (rate, len) = self.radio_packet()?;
        if !self.ensure(len)? {
            return Err("Truncated radio packet".into());
        }
        let (pcm, rate) = self.decode_radio(len, rate)?;
        if self.rate != 0 && rate as u32 != self.rate {
            return Err("Radio sample rate changed".into());
        }
        self.rate = rate as u32;
        Ok(Some(pcm))
    }
}
impl Media {
    /// Return whether the media has an internet radio or RTP stream.
    pub fn is_radio(&self) -> bool {
        self.radio.is_some() || self.rtp.is_some()
    }
    /// Take buffered audio first, then read the next radio or RTP packet.
    /// Returns decoded PCM, `None` at stream end or an error message when the
    /// stream is closed or fails.
    pub fn radio_packet(&mut self) -> Result<Option<crate::surround::Pcm>, String> {
        if !self.samples.is_empty() {
            return Ok(Some(std::mem::take(&mut self.samples)));
        }
        if let Some(s) = &mut self.rtp {
            return Ok(s.read()?.map(crate::surround::Pcm::from));
        }
        self.radio.as_mut().ok_or("Radio closed")?.read()
    }
}

// UPnP AV control point, IPv4 SSDP + ContentDirectory Browse.
use std::{
    net::{Ipv4Addr, UdpSocket},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};
const TYPE: &str = "urn:schemas-upnp-org:service:ContentDirectory:";
type Page = Vec<(String, Target)>;
#[derive(Clone)]
enum Target {
    Server(String, Ipv4Addr),
    Folder(String, Ipv4Addr, String, u32),
    Media(String),
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn decode(s: &str) -> String {
    let s = s.trim();
    if let Some(inner) = s
        .strip_prefix("<![CDATA[")
        .and_then(|x| x.strip_suffix("]]>"))
    {
        return inner.into();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}
fn elements<'a>(mut xml: &'a str, key: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
    std::iter::from_fn(move || {
        loop {
            let (_, tail) = xml.split_once('<')?;
            let (tag, rest) = tail.split_once('>')?;
            xml = rest;
            let name = tag.split_ascii_whitespace().next().unwrap_or_default();
            if name.starts_with('/') || tag.ends_with('/') || name.rsplit(':').next() != Some(key) {
                continue;
            }
            let (body, tail) = rest.split_once(&format!("</{name}>"))?;
            xml = tail;
            return Some((tag, body));
        }
    })
}
fn field(xml: &str, key: &str) -> Option<String> {
    elements(xml, key).next().map(|x| decode(x.1))
}
fn url(base: &str, path: &str, ip: Ipv4Addr) -> Option<String> {
    if path.len() > 8192
        || path.contains(['\\', '@', '#'])
        || path.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let s = if path.starts_with('/') && !path.starts_with("//") {
        format!(
            "http://{}{path}",
            base.strip_prefix("http://")?.split('/').next()?
        )
    } else if !path.contains(':')
        && !path.starts_with('/')
        && base.strip_prefix("http://")?.contains('/')
    {
        format!("{}/{path}", base.rsplit_once('/')?.0)
    } else {
        path.into()
    };
    let host = s.strip_prefix("http://")?.split('/').next()?;
    let (host, port) = host.split_once(':').unwrap_or((host, "80"));
    (host == ip.to_string() && port.parse::<u16>().ok()? > 0).then_some(s)
}

const SERVER: &str = "urn:schemas-upnp-org:device:MediaServer:1";

fn discover(addr: &str) -> Result<UdpSocket, String> {
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    socket
        .set_read_timeout(Some(Duration::from_millis(200)))
        .map_err(|e| e.to_string())?;
    let query = format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {addr}\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\n\
         ST: {SERVER}\r\n\r\n"
    );
    socket
        .send_to(query.as_bytes(), addr)
        .map_err(|e| e.to_string())?;
    Ok(socket)
}

fn server(data: &[u8], peer: std::net::IpAddr) -> Option<(String, Target)> {
    let std::net::IpAddr::V4(ip) = peer else {
        return None;
    };
    if !(ip.is_private() || ip.is_link_local() || ip.is_loopback()) {
        return None;
    }
    let reply = std::str::from_utf8(data).ok()?;
    if !reply.starts_with("HTTP/1.1 200 ") {
        return None;
    }
    let header = |key: &str| {
        reply
            .lines()
            .filter_map(|x| x.split_once(':'))
            .find(|x| x.0.eq_ignore_ascii_case(key))
            .map(|x| x.1.trim())
    };
    if header("st") != Some(SERVER) {
        return None;
    }

    let location = url("", header("location")?, ip)?;
    let label = location.trim_start_matches("http://").to_owned();
    Some((label, Target::Server(location, ip)))
}

fn locate(addr: &str) -> Result<Page, String> {
    let socket = discover(addr)?;
    let start = Instant::now();
    let mut out = Page::new();
    let mut buf = [0; 8192];
    while start.elapsed() < Duration::from_millis(1500) && out.len() < 64 {
        let (n, peer) = match socket.recv_from(&mut buf) {
            Ok(v) => v,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };

        if let Some((label, target)) = server(&buf[..n], peer.ip())
            && !out.iter().any(|e| e.0 == label)
        {
            out.push((label, target));
        }
    }
    Ok(out)
}

fn curl_command(body: Option<String>) -> std::process::Command {
    let mut curl = bear_player::system::program("curl");
    curl.args([
        "--disable",
        "--globoff",
        "--silent",
        "--fail",
        "--noproxy",
        "*",
        "--max-time",
        "6",
        "--max-filesize",
        "2097152",
    ]);
    if let Some(b) = body {
        curl.args([
            "-H",
            "Content-Type: text/xml; charset=utf-8",
            "-H",
            &format!("SOAPAction: \"{TYPE}1#Browse\""),
            "--data-binary",
            &b,
        ]);
    }
    curl
}

fn request(location: &str, body: Option<String>) -> Result<String, String> {
    use std::io::Read;
    let mut child = curl_command(body)
        .arg(location)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    let ok = child
        .stdout
        .take()
        .unwrap()
        .take(2097153)
        .read_to_end(&mut data)
        .is_ok()
        && data.len() <= 2097152;
    if !ok {
        let _ = child.kill();
    }
    if !child.wait().map_err(|e| e.to_string())?.success() || !ok {
        return Err("Media server request failed".into());
    }
    String::from_utf8(data).map_err(|_| "Server requires UTF-8".into())
}

fn content_directory(loc: String, ip: Ipv4Addr) -> Result<String, String> {
    let xml = request(&loc, None)?;
    let base = field(&xml, "URLBase")
        .and_then(|s| url(&loc, &s, ip))
        .unwrap_or(loc);
    let control = elements(&xml, "service")
        .find_map(|(_, svc)| {
            field(svc, "serviceType")?
                .strip_prefix(TYPE)?
                .parse::<u32>()
                .ok()?;
            url(&base, &field(svc, "controlURL")?, ip)
        })
        .ok_or("No local ContentDirectory")?;
    Ok(control)
}

fn browse_body(id: &str, offset: u32) -> String {
    format!(
        concat!(
            r#"<?xml version="1.0"?>"#,
            r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" "#,
            r#"s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">"#,
            r#"<s:Body><u:Browse xmlns:u="{}1"><ObjectID>{}</ObjectID>"#,
            "<BrowseFlag>BrowseDirectChildren</BrowseFlag><Filter>*</Filter>",
            "<StartingIndex>{}</StartingIndex><RequestedCount>100</RequestedCount>",
            "<SortCriteria/></u:Browse></s:Body></s:Envelope>",
        ),
        TYPE,
        escape(id),
        offset
    )
}

fn entries(didl: &str, control: &str, ip: Ipv4Addr) -> Page {
    let mut out = Page::new();
    for (tag, entry) in elements(didl, "container").take(100) {
        let Some(value) = tag.split_once(" id=").map(|x| x.1) else {
            continue;
        };
        let Some(q @ ('\'' | '"')) = value.chars().next() else {
            continue;
        };
        if let Some((key, _)) = value[1..].split_once(q).filter(|x| x.0.len() < 1024) {
            out.push((
                format!("[{}]", field(entry, "title").unwrap_or_default()),
                Target::Folder(control.into(), ip, decode(key), 0),
            ))
        }
    }
    for (_, entry) in elements(didl, "item").take(100) {
        if let Some(path) = elements(entry, "res").find_map(|(_, s)| url(control, &decode(s), ip)) {
            out.push((
                field(entry, "title").unwrap_or_else(|| path.clone()),
                Target::Media(path),
            ))
        }
    }
    out
}

fn browse(target: Target) -> Result<Page, String> {
    let (control, ip, id, offset) = match target {
        Target::Server(loc, ip) => (content_directory(loc, ip)?, ip, "0".into(), 0),
        Target::Folder(c, ip, id, n) => (c, ip, id, n),
        _ => return Err("Expected a folder".into()),
    };
    let body = browse_body(&id, offset);
    let xml = request(&control, Some(body))?;
    let didl = field(&xml, "Result").ok_or("Missing directory listing")?;
    let mut out = entries(&didl, &control, ip);
    let number = |k| {
        field(&xml, k)
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0)
    };
    let next = offset.saturating_add(number("NumberReturned"));
    if next > offset && next < number("TotalMatches") {
        out.push(("More…".into(), Target::Folder(control, ip, id, next)))
    }
    Ok(out)
}

#[derive(Default)]
pub(super) struct Browser {
    page: Page,
    stack: Vec<Page>,
    pending: Option<Receiver<Result<Page, String>>>,
    message: String,
}
impl Browser {
    pub fn titles(&self) -> impl Iterator<Item = &str> {
        self.page.iter().map(|e| e.0.as_str())
    }
    pub fn status(&self) -> &str {
        &self.message
    }
    pub fn back(&self) -> bool {
        !self.stack.is_empty()
    }
    pub fn open(&mut self, index: Option<usize>) -> Option<String> {
        if self.pending.is_some() {
            return None;
        }
        let target = if let Some(i) = index {
            let t = self.page.get(i)?.1.clone();
            if let Target::Media(s) = t {
                return Some(s);
            }
            if self.stack.len() >= 32 {
                self.message = "Go back before opening more folders".into();
                return None;
            }
            self.stack.push(std::mem::take(&mut self.page));
            Some(t)
        } else {
            self.stack.clear();
            self.page.clear();
            None
        };

        self.start(target);
        None
    }

    fn start(&mut self, target: Option<Target>) {
        self.message = "Looking for media…".into();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(match target {
                None => locate("239.255.255.250:1900"),
                Some(t) => browse(t),
            });
        });
    }
    pub fn up(&mut self) {
        if self.pending.is_none()
            && let Some(page) = self.stack.pop()
        {
            self.page = page;
            self.message.clear()
        }
    }
    pub fn poll(&mut self) {
        let Some(rx) = &self.pending else { return };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            _ => Err("Server disconnected".into()),
        };
        self.pending = None;
        match result {
            Ok(page) => {
                self.message = if page.is_empty() {
                    "No media found".into()
                } else {
                    String::new()
                };
                self.page = page
            }
            Err(e) => self.message = e,
        }
    }
}

#[cfg(test)]
mod fixture;

#[test]
fn directory_lists_folders_before_local_media_and_decodes_ids() {
    let ip = Ipv4Addr::LOCALHOST;
    let control = "http://127.0.0.1/api/browse";
    let didl = concat!(
        "<item><res>track.mp3</res></item>",
        "<container id='a&amp;b'><title>Music</title></container>",
        "<item><res>http://192.168.1.99/track.mp3</res></item>"
    );
    let page = entries(didl, control, ip);
    assert_eq!(page.len(), 2);
    assert_eq!(page[0].0, "[Music]");
    assert!(matches!(&page[0].1,Target::Folder(_,_,id,0) if id=="a&b"));
    assert!(matches!(&page[1].1,Target::Media(s) if s=="http://127.0.0.1/api/track.mp3"));
}

#[test]
fn loopback_directory() {
    use std::net::TcpListener;
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let addr = udp.local_addr().unwrap();
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", tcp.local_addr().unwrap());
    let expected = format!("{base}/track.mp3?a=1&b=2");
    let worker = std::thread::spawn(move || fixture::serve(udp, tcp, base));
    let mut servers = locate(&addr.to_string()).unwrap();
    assert_eq!(servers.len(), 1);
    let mut root = browse(servers.pop().unwrap().1).unwrap();
    assert_eq!(root[0].0, "[Music]");
    let page = browse(root.pop().unwrap().1).unwrap();
    assert_eq!(page.len(), 2);
    assert!(matches!(&page[0].1,Target::Media(s) if s==&expected));
    worker.join().unwrap();
}

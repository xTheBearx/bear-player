// Only the public Bear Player repository may supply updates. Ignore asset URLs
// from JSON and construct our own from validated tags and fixed package names.
use super::signature;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "xTheBearx/bear-player";
const BAD: &str = "Invalid release details";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Debug)]
struct Release {
    tag: String,
    name: String,
    size: u64,
    digest: String,
}
fn version(s: &str) -> Result<[u32; 3]> {
    let mut parts = s.split('.');
    let mut nums = [0; 3];
    for n in &mut nums {
        let p = parts.next().ok_or(BAD)?;
        *n = p.parse().map_err(|_| BAD)?;
        if n.to_string() != p {
            return Err(BAD);
        }
    }
    if parts.next().is_some() {
        return Err(BAD);
    }
    Ok(nums)
}
fn package(v: &str) -> Result<String> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok("bear-player-setup.exe".into()),
        ("linux", "x86_64") => Ok(format!("bear-player_{v}_amd64.deb")),
        ("linux", "aarch64") => Ok(format!("bear-player_{v}_arm64.deb")),
        _ => Err("No package for this platform"),
    }
}
fn parse(bytes: &[u8], current: &str) -> Result<Option<Release>> {
    let json: Value = serde_json::from_slice(bytes).map_err(|_| BAD)?;
    if json["draft"] != false || json["prerelease"] != false {
        return Err(BAD);
    }
    let tag = json["tag_name"].as_str().ok_or(BAD)?;
    let v = tag.strip_prefix('v').unwrap_or(tag);
    if version(v)? <= version(current)? {
        return Ok(None);
    }
    let name = package(v)?;
    let assets = json["assets"].as_array().ok_or(BAD)?;
    let find = |name: &str| {
        assets
            .iter()
            .find(|a| a["name"] == name && a["state"] == "uploaded")
    };
    let asset = find(&name).ok_or("Installer not published yet")?;
    find(signature::NAME).ok_or("The update has no signature")?;
    let size = asset["size"]
        .as_u64()
        .filter(|s| (1..=256 * 1024 * 1024).contains(s))
        .ok_or(BAD)?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|d| d.len() == 64 && d.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or("Missing SHA-256 checksum")?;
    Ok(Some(Release {
        tag: tag.into(),
        name,
        size,
        digest: digest.into(),
    }))
}
fn fetch(url: &str, limit: u64) -> Result<Vec<u8>> {
    let mut child = bear_player::system::program("curl")
        .args([
            "--disable",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "-fsSL",
            "--write-out",
            "%{http_code}",
            "--max-redirs",
            "5",
            "--connect-timeout",
            "10",
            "--max-time",
            "120",
            "--user-agent",
            concat!("Bear-Player/", env!("CARGO_PKG_VERSION")),
            url,
        ])
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "Cannot start curl")?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(limit + 4)
        .read_to_end(&mut bytes);
    let status = child.wait().map_err(|_| "GitHub request failed")?;
    if status.code() == Some(22) && bytes == b"404" && url.ends_with("/releases/latest") {
        return Err("No stable release published");
    }
    if !status.success()
        || read.is_err()
        || bytes.len() as u64 > limit + 3
        || !bytes.ends_with(b"200")
    {
        return Err("GitHub request failed");
    }
    bytes.truncate(bytes.len() - 3);
    Ok(bytes)
}
impl Release {
    fn verify(&self, bytes: &[u8]) -> Result<()> {
        if bytes.len() as u64 != self.size
            || !self
                .digest
                .eq_ignore_ascii_case(&format!("{:x}", Sha256::digest(bytes)))
        {
            return Err("Installer verification failed");
        }
        Ok(())
    }
    /// GitHub and the publisher have to agree on the installer. Whoever can
    /// change the files of a release does not have the key of the publisher.
    fn vouched(&self, list: &[u8], certificate: &[u8]) -> Result<()> {
        let v = self.tag.strip_prefix('v').unwrap_or(&self.tag);
        signature::digest(list, certificate, v, &self.name)
            .filter(|d| self.digest.eq_ignore_ascii_case(d))
            .map(|_| ())
            .ok_or("Wrong signature. The update was not installed")
    }
    fn install(self) -> Result<Event> {
        let get = |name: &str, limit| {
            fetch(
                &format!(
                    "https://github.com/{REPO}/releases/download/{}/{name}",
                    self.tag
                ),
                limit,
            )
        };
        let list = get(signature::NAME, 64 * 1024)?;
        self.vouched(&list, signature::PUBLISHER)?;
        let bytes = get(&self.name, self.size)?;
        self.verify(&bytes)?;
        let dir = tempfile::Builder::new()
            .prefix("bear-update-")
            .tempdir()
            .map_err(|_| "Cannot create update folder")?;
        let path = dir.path().join(&self.name);
        std::fs::File::create_new(&path)
            .and_then(|mut f| f.write_all(&bytes))
            .map_err(|_| "Cannot save installer")?;
        #[cfg(windows)]
        Command::new(&path)
            .spawn()
            .map_err(|_| "Cannot start installer")?;
        #[cfg(not(windows))]
        if !Command::new("gio")
            .arg("open")
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success())
        {
            return Err("Cannot open package manager");
        }
        // The external installer still needs the file after we exit.
        let _ = dir.keep();
        Ok(Event::Started)
    }
}
enum Event {
    Checked(Option<Release>),
    Started,
}
#[derive(Default)]
pub(super) struct Updates {
    pub message: String,
    offer: Option<Release>,
    pending: Option<Receiver<Result<Event>>>,
}
impl Updates {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn tag(&self) -> Option<&str> {
        self.offer.as_ref().map(|r| r.tag.as_str())
    }
    fn start(&mut self, f: impl FnOnce() -> Result<Event> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
    }
    pub fn check(&mut self) {
        if self.busy() {
            return;
        }
        self.offer = None;
        self.message = "Checking GitHub…".into();
        self.start(|| {
            let bytes = fetch(
                &format!("https://api.github.com/repos/{REPO}/releases/latest"),
                2 * 1024 * 1024,
            )?;
            parse(&bytes, CURRENT).map(Event::Checked)
        })
    }
    pub fn install(&mut self) {
        if let Some(r) = self.offer.take() {
            self.message = "Downloading and verifying…".into();
            self.start(move || r.install())
        }
    }
    pub fn poll(&mut self) -> Option<bool> {
        let result = match self.pending.as_ref()?.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return None,
            Err(_) => Err("Update interrupted"),
        };
        self.pending = None;
        self.message = match result {
            Ok(Event::Checked(Some(release))) => {
                let msg = format!("Available   {}", release.tag);
                self.offer = Some(release);
                msg
            }
            Ok(Event::Checked(None)) => "Bear Player is up to date".into(),
            Ok(Event::Started) => return Some(true),
            Err(e) => e.into(),
        };
        Some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn fixture() -> Value {
        json!({"tag_name":"v0.10.0","draft":false,"prerelease":false,
            "assets":[{"name":package("0.10.0").unwrap(),"state":"uploaded","size":3,
                "digest":format!("sha256:{:x}",Sha256::digest(b"abc"))},
                {"name":signature::NAME,"state":"uploaded"}]})
    }
    #[test]
    fn only_the_publisher_supplies_updates() {
        let list = include_bytes!("../../tests/fixtures/update.txt");
        let certificate = include_bytes!("../../tests/fixtures/update.cer");
        let offer = |j: Value| parse(j.to_string().as_bytes(), "0.1.0");
        let r = offer(fixture()).unwrap().unwrap();
        assert!(r.vouched(list, certificate).is_ok());
        // The key of someone else.
        assert!(r.vouched(list, signature::PUBLISHER).is_err());
        assert!(r.vouched(b"", certificate).is_err());
        // Another installer with a checksum of its own.
        let mut j = fixture();
        j["assets"][0]["digest"] = json!(format!("sha256:{:x}", Sha256::digest(b"abd")));
        let r = offer(j).unwrap().unwrap();
        assert!(r.verify(b"abd").is_ok() && r.vouched(list, certificate).is_err());
        // An old release under a new number.
        let mut j = fixture();
        j["tag_name"] = json!("v0.11.0");
        j["assets"][0]["name"] = json!(package("0.11.0").unwrap());
        let r = offer(j).unwrap().unwrap();
        assert!(r.vouched(list, certificate).is_err());
        let mut j = fixture();
        j["assets"].as_array_mut().unwrap().pop();
        assert_eq!(offer(j).unwrap_err(), "The update has no signature");
    }
    #[test]
    fn stable_updates_only() {
        let bytes = fixture().to_string();
        let r = parse(bytes.as_bytes(), "0.9.9").unwrap().unwrap();
        assert!(r.verify(b"abc").is_ok());
        assert!(r.verify(b"abd").is_err());
        assert!(r.verify(b"ab").is_err());
        for current in ["0.10.0", "1.0.0"] {
            assert!(parse(bytes.as_bytes(), current).unwrap().is_none())
        }
        for tag in [
            "v1.0.0-beta",
            "v01.2.3",
            "1.2.3/other",
            "v1.2",
            "latest",
            "1.2.3.4",
        ] {
            let mut j = fixture();
            j["tag_name"] = json!(tag);
            assert!(parse(j.to_string().as_bytes(), "0.1.0").is_err())
        }
    }
    #[test]
    fn incomplete_or_untrusted_metadata() {
        for field in ["draft", "prerelease", "tag_name", "assets"] {
            let mut j = fixture();
            j[field] = json!(true);
            assert!(parse(j.to_string().as_bytes(), "0.1.0").is_err())
        }
        for field in ["digest", "size", "name", "state"] {
            let mut j = fixture();
            j["assets"][0][field] = json!("not valid");
            assert!(parse(j.to_string().as_bytes(), "0.1.0").is_err())
        }
    }
    #[test]
    fn check_only_makes_an_offer() {
        let mut u = Updates::default();
        u.install();
        assert!(!u.busy());
        let (tx, rx) = mpsc::channel();
        u.pending = Some(rx);
        tx.send(Ok(Event::Checked(
            parse(fixture().to_string().as_bytes(), "0.1.0").unwrap(),
        )))
        .unwrap();
        assert_eq!(u.poll(), Some(false));
        assert_eq!(u.tag(), Some("v0.10.0"));
        assert!(!u.busy());
    }
}

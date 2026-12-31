// Only the public Bear Player repository may supply updates. Ignore asset URLs
// from JSON and construct our own from validated tags and fixed package names.
use super::signature;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Write;
#[cfg(windows)]
use std::process::Command;
use std::sync::mpsc::Sender;
mod delivery;
mod manifest;
mod transfer;
use transfer::{Task, Worker};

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
    sums: manifest::Sums,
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
// An installed release candidate can move to its final version. Remote
// releases still have to pass the stricter stable-only tag and metadata checks.
fn newer_stable(remote: &str, installed: &str) -> Result<bool> {
    let Some((core, number)) = installed.split_once("-rc.") else {
        return Ok(version(remote)? > version(installed)?);
    };
    let n = number.parse::<u32>().map_err(|_| BAD)?;
    if n == 0 || n.to_string() != number {
        return Err(BAD);
    }
    Ok(version(remote)? >= version(core)?)
}

fn parse(bytes: &[u8], current: &str) -> Result<Option<Release>> {
    let json: Value = serde_json::from_slice(bytes).map_err(|_| BAD)?;
    if json["draft"] != false || json["prerelease"] != false {
        return Err(BAD);
    }
    let tag = json["tag_name"].as_str().ok_or(BAD)?;
    let v = tag.strip_prefix('v').unwrap_or(tag);
    if !newer_stable(v, current)? {
        return Ok(None);
    }
    let name = package(v)?;
    let assets = json["assets"].as_array().ok_or(BAD)?;
    manifest::file(tag, name, assets).map(Some)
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
    fn download(&self, worker: &Worker) -> Result<Event> {
        let get = |name: &str, limit| {
            worker.fetch(
                &format!(
                    "https://github.com/{REPO}/releases/download/{}/{name}",
                    self.tag
                ),
                limit,
            )
        };
        let list = get(signature::NAME, 64 * 1024)?;
        self.vouched(&list, signature::PUBLISHER)?;
        let sums = get(manifest::NAME, self.sums.size)?;
        self.checksums(&list, &sums)?;
        worker.report(Event::Downloading(self.size))?;
        let bytes = get(&self.name, self.size)?;
        worker.report(Event::Verifying)?;
        self.verify(&bytes)?;
        worker.handoff()?;
        self.launch(&bytes)
    }

    fn launch(&self, bytes: &[u8]) -> Result<Event> {
        let dir = tempfile::Builder::new()
            .prefix("bear-update-")
            .tempdir()
            .map_err(|_| "Cannot create update folder")?;
        let path = dir.path().join(&self.name);
        std::fs::File::create_new(&path)
            .and_then(|mut f| f.write_all(bytes))
            .map_err(|_| "Cannot save installer")?;
        #[cfg(windows)]
        Command::new(&path)
            .spawn()
            .map_err(|_| "Cannot start installer")?;
        #[cfg(not(windows))]
        if !bear_player::system::program("/usr/bin/gio")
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
    Manual,
    Opened,
    Downloading(u64),
    Verifying,
    Ready(Sender<()>),
    Started,
}

#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    Checking,
    Offered(Release),
    Manual,
    Preparing,
    Downloading(u64),
    Verifying,
    Ready(Sender<()>),
    Installing,
}

#[derive(Default)]
pub(super) struct Updates {
    pub message: String,
    stage: Stage,
    pending: Option<Task>,
}

impl Updates {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn tag(&self) -> Option<&str> {
        match &self.stage {
            Stage::Offered(r) => Some(&r.tag),
            _ => None,
        }
    }
    pub fn manual(&self) -> bool {
        matches!(self.stage, Stage::Manual)
    }
    fn page(&mut self) {
        if self.manual() {
            let task = Task::start(delivery::open_page);
            self.begin(Stage::Checking, "Opening download page…", task);
        }
    }
    pub fn ready(&self) -> bool {
        matches!(self.stage, Stage::Ready(_))
    }
    pub fn installing(&self) -> bool {
        matches!(self.stage, Stage::Installing)
    }
    pub fn percent(&self) -> Option<usize> {
        let Stage::Downloading(total) = self.stage else {
            return None;
        };
        let received = self.pending.as_ref()?.bytes() as u64;
        Some((100 * received / total).min(100) as usize)
    }
    pub fn cancel(&mut self) {
        if !self.installing() {
            *self = Self::default();
        }
    }
    fn begin(&mut self, stage: Stage, label: &str, task: Result<Task>) {
        match task {
            Ok(job) => {
                self.pending = Some(job);
                self.stage = stage;
                self.message = label.into();
            }
            Err(e) => self.message = e.into(),
        }
    }
    pub fn check(&mut self) {
        if self.busy() {
            return;
        }
        self.cancel();
        let task = Task::start(|worker| {
            if !delivery::managed() {
                return Ok(Event::Manual);
            }
            let bytes = worker.fetch(
                &format!("https://api.github.com/repos/{REPO}/releases/latest"),
                2 * 1024 * 1024,
            )?;
            parse(&bytes, CURRENT).map(Event::Checked)
        });
        self.begin(Stage::Checking, "Checking for updates…", task);
    }
    pub fn download(&mut self) {
        if self.busy() || self.tag().is_none() {
            return;
        }
        if let Stage::Offered(r) = std::mem::take(&mut self.stage) {
            let task = Task::start(move |worker| r.download(worker));
            self.begin(Stage::Preparing, "Checking signature…", task);
        }
    }
    pub fn install(&mut self) {
        if let Stage::Ready(decision) = &self.stage {
            if decision.send(()).is_ok() {
                self.stage = Stage::Installing;
                self.message = "Opening installer…".into();
            } else {
                self.cancel();
                self.message = "Update interrupted".into();
            }
        }
    }
    pub fn poll(&mut self) -> Option<bool> {
        let event = self.pending.as_ref()?.receive()?;
        match event {
            Ok(Event::Downloading(total)) => {
                self.stage = Stage::Downloading(total);
                self.message = "Downloading update…".into();
            }
            Ok(Event::Verifying) => {
                self.stage = Stage::Verifying;
                self.message = "Verifying download…".into();
            }
            Ok(Event::Ready(decision)) => {
                self.stage = Stage::Ready(decision);
                self.message = "Verified. Ready to install.".into();
            }
            completed => return Some(self.finish(completed)),
        }
        Some(false)
    }
    fn finish(&mut self, event: Result<Event>) -> bool {
        let started = matches!(event, Ok(Event::Started));
        let installed = self.installing() && started;
        *self = Self::default();
        self.message = match event {
            Ok(Event::Manual) => {
                self.stage = Stage::Manual;
                "Get updates from the download page.".into()
            }
            Ok(Event::Opened) => "Download page opened".into(),
            Ok(Event::Checked(Some(release))) => {
                let msg = format!("Available   {}", release.tag);
                self.stage = Stage::Offered(release);
                msg
            }
            Ok(Event::Checked(None)) => "Bear Player is up to date".into(),
            Ok(Event::Started) if installed => "Installer opened".into(),
            Err(e) => e.into(),
            _ => "Unexpected update reply".into(),
        };
        installed
    }
}

impl super::Player {
    pub(super) fn update_action(&mut self, action: super::Action) {
        use super::Action::{CheckUpdate, DownloadUpdate, InstallUpdate};
        self.ui.menu = Some(super::Menu::Updates);
        match action {
            CheckUpdate => self.ui.updates.check(),
            DownloadUpdate => self.ui.updates.download(),
            InstallUpdate => self.request_install(),
            super::Action::ReleasePage => self.ui.updates.page(),
            _ => unreachable!("expected an update command"),
        }
    }

    pub(super) fn request_install(&mut self) {
        if self.ui.updates.ready() && self.confirm_exit(true) {
            self.ui.updates.install();
        }
    }

    pub(super) fn poll_update(&mut self) -> Option<bool> {
        use super::Menu::{Unsaved, Updates};
        if !matches!(self.ui.menu, Some(Updates | Unsaved)) {
            self.ui.updates.cancel();
        }
        self.ui.updates.poll()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn fixture() -> Value {
        let file = b"test checksums";
        let name = package("0.10.0").unwrap();
        json!({"tag_name":"v0.10.0","draft":false,"prerelease":false,
            "assets":[{"name":name,"state":"uploaded","size":3,
                "digest":format!("sha256:{:x}",Sha256::digest(b"abc"))},
                {"name":"SHA256SUMS","state":"uploaded","size":file.len(),
                 "digest":format!("sha256:{:x}",Sha256::digest(file))},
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
        let sha = Sha256::digest(b"abd");
        j["assets"][0]["digest"] = json!(format!("sha256:{sha:x}"));
        let r = offer(j).unwrap().unwrap();
        assert!(r.verify(b"abd").is_ok());
        assert!(r.vouched(list, certificate).is_err());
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
    fn candidates_upgrade_to_final_without_joining_a_preview_channel() {
        let bytes = fixture().to_string();
        let check = |installed| parse(bytes.as_bytes(), installed);
        assert!(check("0.10.0-rc.1").unwrap().is_some());
        assert!(check("0.10.1-rc.2").unwrap().is_none());
        assert!(check("0.10.0-rc.01").is_err());
        let mut candidate = fixture();
        candidate["prerelease"] = json!(true);
        assert!(parse(candidate.to_string().as_bytes(), "0.9.0").is_err());
        assert!(newer_stable("0.10.0-rc.1", "0.9.0").is_err());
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
        let reply = parse(fixture().to_string().as_bytes(), "0.1.0").unwrap();
        let job = Task::start(move |_| Ok(Event::Checked(reply)));
        u.pending = Some(job.unwrap());
        assert!(!next(&mut u));
        assert_eq!(u.tag(), Some("v0.10.0"));
        assert!(!u.busy());
    }

    fn next(u: &mut Updates) -> bool {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(v) = u.poll() {
                return v;
            }
            assert!(std::time::Instant::now() < end);
            std::thread::yield_now();
        }
    }

    fn fake(u: &mut Updates) -> std::sync::mpsc::Receiver<()> {
        let (tx, rx) = std::sync::mpsc::channel();
        let task = Task::start(move |worker| {
            worker.report(Event::Downloading(3))?;
            worker.report(Event::Verifying)?;
            worker.handoff()?;
            tx.send(()).unwrap();
            Ok(Event::Started)
        });
        u.begin(Stage::Checking, "Checking…", task);
        rx
    }

    #[test]
    fn closing_at_each_stage_drops_every_late_reply() {
        let limit = std::time::Duration::from_secs(5);
        for n in 0..=3 {
            let mut u = Updates::default();
            let old = fake(&mut u);
            for _ in 0..n {
                assert!(!next(&mut u));
            }
            assert_eq!(u.ready(), n == 3);
            u.cancel();
            u.install();
            assert_eq!(u.poll(), None);
            assert_eq!(
                old.recv_timeout(limit),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
            );
        }
    }

    #[test]
    fn only_an_explicit_final_handoff_can_exit() {
        let mut u = Updates::default();
        let started = fake(&mut u);
        for _ in 0..3 {
            u.install();
            assert!(!next(&mut u));
        }
        assert!(u.ready());
        u.install();
        u.install();
        assert!(u.installing());
        assert!(next(&mut u));
        assert_eq!(started.into_iter().count(), 1);
        assert_eq!(u.poll(), None);
    }
}

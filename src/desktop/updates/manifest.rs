//! The public checksum file, signed update list and GitHub metadata must
//! all refer to the same installer and the same release.
use super::config::{BAD, Result};
use crate::desktop::signature;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub(super) const NAME: &str = "SHA256SUMS";
const ERROR: &str = "Invalid SHA256SUMS. Nothing was installed";

#[derive(Debug)]
pub(super) struct Release {
    pub(super) tag: String,
    pub(super) name: String,
    pub(super) size: u64,
    digest: String,
    pub(super) sums: Sums,
}

#[derive(Debug)]
pub(super) struct Sums {
    pub size: u64,
    digest: String,
}

fn asset<'a>(assets: &'a [Value], name: &str) -> Option<&'a Value> {
    let mut matches = assets.iter().filter(|item| item["name"] == name);
    let item = matches.next()?;
    (matches.next().is_none() && item["state"] == "uploaded").then_some(item)
}

fn metadata(item: &Value, limit: u64) -> Result<Sums> {
    let size = item["size"]
        .as_u64()
        .filter(|s| (1..=limit).contains(s))
        .ok_or(BAD)?;
    let digest = item["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|d| valid(d))
        .ok_or("Missing SHA-256 checksum")?;
    Ok(Sums {
        size,
        digest: digest.into(),
    })
}

fn valid(digest: &str) -> bool {
    digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn file(tag: &str, name: String, list: &[Value]) -> Result<Release> {
    asset(list, signature::NAME).ok_or("The update has no signature")?;
    let hashes = asset(list, NAME).ok_or("Missing SHA256SUMS")?;
    let installer = asset(list, &name).ok_or("Installer not published yet")?;
    let package = metadata(installer, 256 * 1024 * 1024)?;
    Ok(Release {
        tag: tag.into(),
        name,
        digest: package.digest,
        size: package.size,
        sums: metadata(hashes, 64 * 1024)?,
    })
}

fn index(bytes: &[u8]) -> Result<HashMap<&str, &str>> {
    let text = std::str::from_utf8(bytes).map_err(|_| ERROR)?;
    let mut sums = HashMap::new();
    for line in text.lines() {
        let (digest, name) = line.split_once("  ").ok_or(ERROR)?;
        let allowed = |c: u8| c.is_ascii_alphanumeric() || b"._-".contains(&c);
        if name.is_empty() || !name.bytes().all(allowed) || !valid(digest) {
            return Err(ERROR);
        }
        if sums.insert(name, digest).is_some() {
            return Err(ERROR);
        }
    }
    Ok(sums)
}

impl Release {
    pub(super) fn verify(&self, bytes: &[u8]) -> Result<()> {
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
    pub(super) fn vouched(&self, list: &[u8], certificate: &[u8]) -> Result<()> {
        let v = self.tag.strip_prefix('v').unwrap_or(&self.tag);
        signature::digest(list, certificate, v, &self.name)
            .filter(|d| self.digest.eq_ignore_ascii_case(d))
            .map(|_| ())
            .ok_or("Wrong signature. The update was not installed")
    }

    pub(super) fn checksums(&self, list: &[u8], bytes: &[u8]) -> Result<()> {
        let digest = |b: &[u8]| format!("{:x}", Sha256::digest(b));
        if bytes.len() as u64 != self.sums.size
            || !self.sums.digest.eq_ignore_ascii_case(&digest(bytes))
        {
            return Err(ERROR);
        }
        let sums = index(bytes)?;
        let installer = sums.get(self.name.as_str()).ok_or(ERROR)?;
        let signed = sums.get(signature::NAME).ok_or(ERROR)?;
        if !signed.eq_ignore_ascii_case(&digest(list))
            || !installer.eq_ignore_ascii_case(&self.digest)
        {
            return Err(ERROR);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const LIST: &[u8] = include_bytes!("../../../tests/fixtures/update.txt");
    const CERT: &[u8] = include_bytes!("../../../tests/fixtures/update.cer");
    const SETUP: &str = "bear-player-setup.exe";

    fn digest(body: &[u8]) -> String {
        format!("{:x}", Sha256::digest(body))
    }

    fn checksums() -> String {
        let package = digest(b"abc");
        let list = digest(LIST);
        format!("{package}  {SETUP}\n{list}  {}\n", signature::NAME)
    }

    fn metadata_for(text: &str) -> Vec<Value> {
        let asset = |name: &str, bytes: &[u8]| {
            json!({
                "state": "uploaded", "name": name, "size": bytes.len(),
                "digest": format!("sha256:{}", digest(bytes)),
            })
        };
        vec![
            asset(SETUP, b"abc"),
            asset(signature::NAME, LIST),
            asset(NAME, text.as_bytes()),
        ]
    }

    fn validate(text: &str) -> Result<()> {
        let assets = metadata_for(text);
        let release = file("v0.10.0", SETUP.into(), &assets)?;
        release.vouched(LIST, CERT)?;
        release.checksums(LIST, text.as_bytes())?;
        release.verify(b"abc")
    }

    #[test]
    fn all_three_sources_must_agree() {
        let good = checksums();
        validate(&good).unwrap();
        let bad = digest(b"wrong");
        for wrong in [
            good.replace(SETUP, "another.exe"),
            good.replace(&digest(b"abc"), &bad),
            good.replace(&digest(LIST), &bad),
            good.replace("  ", " "),
            good.replace(SETUP, "../installer"),
            format!("{good}{good}"),
            String::new(),
        ] {
            assert!(validate(&wrong).is_err());
        }
    }

    #[test]
    fn reject_missing_duplicate_or_changed_checksum_files() {
        let mut assets = metadata_for(&checksums());
        let offer = |entries: &[Value]| file("0.10.0", SETUP.into(), entries);
        let release = offer(&assets).unwrap();
        let changed = checksums().to_uppercase();
        assert!(release.checksums(LIST, changed.as_bytes()).is_err());
        assert!(release.checksums(LIST, b"").is_err());
        let item = assets.pop().unwrap();
        assert!(offer(&assets).is_err());
        assets.extend([item.clone(), item]);
        assert!(offer(&assets).is_err());
    }
}

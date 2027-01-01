//! The signed list of the installers of a release.
//!
//! GitHub gives the installers as well as their checksums, so a checksum
//! alone does not tell who made them. The list is signed with the key of the
//! certificate that also signs the Windows programs:
//!
//! ```text
//! Bear Player update 1.2.3
//! SHA-256 in lower case, two spaces, name of the file (one line each)
//! signature RSA PKCS #1 v1.5 with SHA-256 over all lines above, in base64
//! ```
//!
//! The version is part of it, so that an old installer cannot pass for a new
//! one. packaging/update.ps1 writes the list.
use sha2::{Digest, Sha256};

/// The certificate of the publisher. It holds the public key only.
pub const PUBLISHER: &[u8] = include_bytes!("../../packaging/Bear-Windows.cer");
/// The name of the list among the files of a release.
pub const NAME: &str = "bear-player-update.txt";

pub(super) fn fingerprint() -> &'static str {
    static PRINT: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| format!("{:X}", Sha256::digest(PUBLISHER)));
    &PRINT
}

/// The SHA-256 that the publisher vouches for, or None if the list is not
/// theirs, is for another version or does not name the file.
pub fn digest(list: &[u8], certificate: &[u8], version: &str, name: &str) -> Option<String> {
    let text = std::str::from_utf8(list).ok()?;
    const MARK: &str = "\nsignature ";
    let at = text.rfind(MARK)? + 1;
    let (signed, last) = text.split_at(at);
    let signature = base64(last[MARK.len() - 1..].trim_end())?;
    if !Key::of(certificate)?.signed(signed.as_bytes(), &signature) {
        return None;
    }
    let mut lines = signed.lines();
    if lines.next()? != format!("Bear Player update {version}") {
        return None;
    }
    let mut found = lines
        .filter_map(|l| l.split_once("  "))
        .filter(|l| l.1 == name);
    let sum = found.next()?.0;
    let fine = sum.len() == 64 && sum.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    (fine && found.next().is_none()).then(|| sum.to_owned())
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let body = s.trim_end_matches('=');
    if !s.len().is_multiple_of(4) || s.len() - body.len() > 2 {
        return None;
    }
    let (mut value, mut bits, mut out) = (0u32, 0, vec![]);
    for c in body.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        value = value << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((value >> bits) as u8)
        }
    }
    Some(out)
}

/// Take one element of ASN.1 with the given tag from the front of `data`.
/// Returns its contents.
fn element<'a>(data: &mut &'a [u8], tag: u8) -> Option<&'a [u8]> {
    let (&[t, n], mut rest) = data.split_first_chunk::<2>()?;
    if t != tag {
        return None;
    }
    let mut size = n as usize;
    if n >= 128 {
        let (bytes, after) = rest.split_at_checked(n as usize - 128)?;
        if !(1..=3).contains(&bytes.len()) {
            return None;
        }
        size = bytes.iter().fold(0, |a, &b| a << 8 | b as usize);
        rest = after
    }
    let (inside, after) = rest.split_at_checked(size)?;
    *data = after;
    Some(inside)
}

const SEQUENCE: u8 = 48;
const INTEGER: u8 = 2;

/// Read the X.509 subject public key info field.
fn subject_key(mut certificate: &[u8]) -> Option<&[u8]> {
    let mut whole = element(&mut certificate, SEQUENCE)?;
    let mut body = element(&mut whole, SEQUENCE)?;
    element(&mut body, 160)?;
    element(&mut body, INTEGER)?;
    // Algorithm, issuer, validity and subject.
    for _ in 0..4 {
        element(&mut body, SEQUENCE)?;
    }
    element(&mut body, SEQUENCE)
}

/// A public RSA key. Numbers have 32 bits per element, the lowest first.
struct Key {
    modulus: Vec<u32>,
    exponent: u32,
    /// Length of the modulus and of signatures in bytes.
    size: usize,
}
impl Key {
    /// The key in an X.509 certificate.
    fn of(certificate: &[u8]) -> Option<Self> {
        let mut info = subject_key(certificate)?;
        let mut kind = element(&mut info, SEQUENCE)?;
        if element(&mut kind, 6)? != [42, 134, 72, 134, 247, 13, 1, 1, 1] {
            return None;
        }
        let mut bits = element(&mut info, 3)?.strip_prefix(&[0])?;
        let mut key = element(&mut bits, SEQUENCE)?;
        let modulus = element(&mut key, INTEGER)?;
        let modulus = modulus.strip_prefix(&[0]).unwrap_or(modulus);
        let exponent = element(&mut key, INTEGER)?;
        let size = modulus.len();
        if !(256..=1024).contains(&size) || modulus[0] < 128 || exponent.len() > 4 {
            return None;
        }
        let exponent = exponent.iter().fold(0, |a, &b| a << 8 | b as u32);
        if exponent < 65537 || exponent.is_multiple_of(2) {
            return None;
        }
        Some(Self {
            modulus: number(modulus),
            exponent,
            size,
        })
    }
    /// Whether the owner of the key signed the text.
    fn signed(&self, text: &[u8], signature: &[u8]) -> bool {
        let given = number(signature);
        if signature.len() != self.size || !less(&given, &self.modulus) {
            return false;
        }
        let mut power = given.clone();
        for bit in (0..self.exponent.ilog2()).rev() {
            power = self.product(&power, &power);
            if self.exponent >> bit & 1 != 0 {
                power = self.product(&power, &given)
            }
        }
        // What was signed is known in full, so nothing is left to interpret.
        const SHA256: [u8; 19] = [
            48, 49, 48, 13, 6, 9, 96, 134, 72, 1, 101, 3, 4, 2, 1, 5, 0, 4, 32,
        ];
        let mut expected = vec![255; self.size];
        expected[..2].copy_from_slice(&[0, 1]);
        let end = self.size - 32;
        expected[end - 20] = 0;
        expected[end - 19..end].copy_from_slice(&SHA256);
        expected[end..].copy_from_slice(&Sha256::digest(text));
        power == number(&expected)
    }
    /// The product of two numbers below the modulus, reduced. The key is
    /// public, so the time this takes gives nothing away.
    fn product(&self, a: &[u32], b: &[u32]) -> Vec<u32> {
        let mut sum = vec![0; self.modulus.len()];
        for word in a.iter().rev() {
            for bit in (0..32).rev() {
                let twice = sum.clone();
                self.add(&mut sum, &twice);
                if word >> bit & 1 != 0 {
                    self.add(&mut sum, b)
                }
            }
        }
        sum
    }
    /// Add numbers below the modulus and reduce the sum.
    fn add(&self, sum: &mut [u32], other: &[u32]) {
        let mut carry = 0;
        for (a, &b) in sum.iter_mut().zip(other) {
            carry += *a as u64 + b as u64;
            *a = carry as u32;
            carry >>= 32
        }
        if carry != 0 || !less(sum, &self.modulus) {
            let mut borrow = false;
            for (a, &m) in sum.iter_mut().zip(&self.modulus) {
                let (v, first) = a.overflowing_sub(m);
                let (v, second) = v.overflowing_sub(borrow as u32);
                *a = v;
                borrow = first | second
            }
        }
    }
}
/// A number from its bytes, the highest first.
fn number(bytes: &[u8]) -> Vec<u32> {
    bytes
        .rchunks(4)
        .map(|c| c.iter().fold(0, |a, &b| a << 8 | b as u32))
        .collect()
}
/// Compare numbers of the same length.
fn less(a: &[u32], b: &[u32]) -> bool {
    a.iter().rev().lt(b.iter().rev())
}

#[cfg(test)]
mod tests {
    use super::*;
    // Made with a key that was thrown away. See tests/fixtures/update.txt.
    const CERTIFICATE: &[u8] = include_bytes!("../../tests/fixtures/update.cer");
    const LIST: &str = include_str!("../../tests/fixtures/update.txt");

    #[test]
    fn the_certificate_is_the_published_one() {
        let sum = format!("{:X}", Sha256::digest(PUBLISHER));
        assert_eq!(
            sum,
            "160C2F72951DE003913995F9FFCA72054886BE70D5067376BACDC0DE1D62304A"
        );
        assert!(include_str!("../../README.md").contains(&sum));
        // It is signed with its own key, which tests that key as well.
        let mut data = PUBLISHER;
        let mut whole = element(&mut data, 48).unwrap();
        let before = whole;
        element(&mut whole, 48).unwrap();
        let body = &before[..before.len() - whole.len()];
        element(&mut whole, 48).unwrap();
        let signature = &element(&mut whole, 3).unwrap()[1..];
        let key = Key::of(PUBLISHER).unwrap();
        assert_eq!((key.size, key.exponent), (384, 65537));
        assert!(key.signed(body, signature));
        assert!(!key.signed(&body[1..], signature));
    }
    #[test]
    fn only_what_was_signed() {
        let get = |list: &str, version, name| digest(list.as_bytes(), CERTIFICATE, version, name);
        let sum = format!("{:x}", Sha256::digest(b"abc"));
        assert_eq!(get(LIST, "0.10.0", "bear-player-setup.exe"), Some(sum));
        // Another version, an unknown file, another publisher.
        assert_eq!(get(LIST, "0.10.1", "bear-player-setup.exe"), None);
        assert_eq!(get(LIST, "0.10.0", "bear-player.exe"), None);
        let name = "bear-player-setup.exe";
        assert_eq!(digest(LIST.as_bytes(), PUBLISHER, "0.10.0", name), None);
        // No byte may change, apart from white space at the very end.
        for i in 0..LIST.trim_end().len() {
            let mut bad = LIST.as_bytes().to_vec();
            bad[i] ^= 1;
            assert_eq!(digest(&bad, CERTIFICATE, "0.10.0", name), None, "{i}");
            assert_eq!(digest(&bad[..i], CERTIFICATE, "0.10.0", name), None);
        }
        // Lines after the signature or a second one do not help.
        let line = format!("{}  {name}\n", "0".repeat(64));
        assert_eq!(get(&format!("{LIST}{line}"), "0.10.0", name), None);
        assert_eq!(get(&format!("{line}{LIST}"), "0.10.0", name), None);
    }
    #[test]
    fn signatures_out_of_range() {
        let key = Key::of(CERTIFICATE).unwrap();
        for fill in [0, 1, 255] {
            for size in [0, 1, key.size - 1, key.size, key.size + 1] {
                assert!(!key.signed(b"", &vec![fill; size]))
            }
        }
        for n in 0..CERTIFICATE.len() {
            let _ = Key::of(&CERTIFICATE[..n]);
        }
    }
    /// Check a list from packaging/update.ps1 or a release.
    #[test]
    #[ignore]
    fn list_from_outside() {
        let get = |k: &str| std::env::var(k).unwrap();
        let certificate = std::fs::read(get("BEAR_CERT")).unwrap();
        let list = std::fs::read(get("BEAR_LIST")).unwrap();
        let file = get("BEAR_FILE");
        let name = std::path::Path::new(&file).file_name().unwrap();
        let sum = digest(
            &list,
            &certificate,
            &get("BEAR_VERSION"),
            name.to_str().unwrap(),
        );
        let data = std::fs::read(&file).unwrap();
        assert_eq!(sum, Some(format!("{:x}", Sha256::digest(data))));
    }
}

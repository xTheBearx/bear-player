// Small video streams whose samples have to match FFmpeg exactly.
// vp8 changes its size at the second key frame, vp9-realtime has a width that
// is no multiple of 8, and av1-svt is the default output of SVT-AV1. warped is
// Xvid with global motion and quarter samples, packed has B pictures in the
// packets of others, fields is interlaced with matrices, parts has video packets
// with their data partitioned, and plus uses extensions of H.263+.
use bear_player::Media;
use sha2::{Digest, Sha256};

fn base64(text: &str) -> Vec<u8> {
    let digits = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let values: Vec<u32> = text
        .bytes()
        .filter_map(|c| digits.iter().position(|&d| d == c))
        .map(|v| v as u32)
        .collect();
    let mut out = vec![];
    for v in values.chunks(4) {
        let n = v.iter().fold(0, |n, v| n << 6 | v) << (6 * (4 - v.len()));
        out.extend_from_slice(&n.to_be_bytes()[1..v.len()]);
    }
    out
}
fn fixture(name: &str) -> Vec<u8> {
    let source = format!("{}/tests/fixtures/{name}.b64", env!("CARGO_MANIFEST_DIR"));
    base64(&std::fs::read_to_string(source).unwrap())
}
#[test]
fn fixtures_match_the_reference() {
    bear_player::native_pictures(true);
    // Pictures, and a digest of their digests.
    for (name, count, expected) in [
        ("av1-superres.ivf", 6, "2919dade0b818d67"),
        ("av1-svt.ivf", 40, "6db758e0f8a2c36d"),
        ("av1-tiles.ivf", 4, "8705359562977530"),
        ("div3.mkv", 9, "0726b849870dc1c8"),
        ("fields.m4v", 9, "5cf32bf7b09f6a2b"),
        ("h263.3gp", 9, "ad678abe07209791"),
        ("mp42.mkv", 9, "b26c230f1cdf181b"),
        ("packed.avi", 8, "8ecd6aa67df968f4"),
        ("parts.mp4", 9, "d80a8e43550acbd9"),
        ("plus.mkv", 9, "6e7d9a3b080317f8"),
        ("spark.flv", 9, "319dce76ff2a458d"),
        ("vp8.ivf", 10, "70e69d9afe8ce73b"),
        ("vp9-440.ivf", 5, "99af4d22b9428a0b"),
        ("vp9-realtime.ivf", 10, "6918446b5648fad4"),
        ("warped.mkv", 8, "a25100f2f6ed2f98"),
        ("wmv1.mkv", 9, "9cc4be0fef2f75ca"),
        ("wmv2.mkv", 9, "b681ff148d670cd9"),
    ] {
        let data = fixture(name);
        let path = std::env::temp_dir().join(format!("bear-{}-{name}", std::process::id()));
        std::fs::write(&path, data).unwrap();
        let mut m = Media::playback(&path).unwrap();
        let mut all = Sha256::new();
        for i in 0..count {
            m.prepare(i).unwrap();
            let at = i.saturating_sub(m.origin()).min(m.frames.len() - 1);
            all.update(Sha256::digest(&m.frames[at]));
        }
        drop(m);
        std::fs::remove_file(&path).unwrap();
        let digest: String = all.finalize()[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(digest, expected, "{name}");
    }
}
/// Whatever happens to the data, there are pictures or an error.
#[test]
fn damage_is_survived() {
    bear_player::native_pictures(true);
    let mut seed = 7u32;
    let mut random = move |n: usize| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize % n
    };
    for name in [
        "div3.mkv",
        "fields.m4v",
        "h263.3gp",
        "mp42.mkv",
        "packed.avi",
        "parts.mp4",
        "plus.mkv",
        "spark.flv",
        "warped.mkv",
        "wmv1.mkv",
        "wmv2.mkv",
    ] {
        let good = fixture(name);
        let path = std::env::temp_dir().join(format!("bear-bad-{}-{name}", std::process::id()));
        for round in 0..24 {
            let mut data = good.clone();
            for _ in 0..1 + round / 2 {
                // The front of the file is left for the container.
                let at = data.len() / 4 + random(data.len() * 3 / 4);
                data[at] ^= 1 << random(8)
            }
            if round % 4 == 0 {
                data.truncate(good.len() / 3 + random(good.len() / 2))
            }
            std::fs::write(&path, data).unwrap();
            let Ok(mut m) = Media::playback(&path) else {
                continue;
            };
            for i in 0..9 {
                let _ = m.prepare(i);
            }
        }
        std::fs::remove_file(&path).unwrap();
    }
}

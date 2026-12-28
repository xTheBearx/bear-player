// Small VP8, VP9 and AV1 streams whose samples have to match FFmpeg exactly.
// vp8 changes its size at the second key frame, vp9-realtime has a width that
// is no multiple of 8, and av1-svt is the default output of SVT-AV1.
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
#[test]
fn fixtures_match_the_reference() {
    bear_player::native_pictures(true);
    // Pictures, and a digest of their digests.
    for (name, count, expected) in [
        ("av1-superres.ivf", 6, "2919dade0b818d67"),
        ("av1-svt.ivf", 40, "6db758e0f8a2c36d"),
        ("av1-tiles.ivf", 4, "8705359562977530"),
        ("vp8.ivf", 10, "70e69d9afe8ce73b"),
        ("vp9-440.ivf", 5, "99af4d22b9428a0b"),
        ("vp9-realtime.ivf", 10, "6918446b5648fad4"),
    ] {
        let source = format!("{}/tests/fixtures/{name}.b64", env!("CARGO_MANIFEST_DIR"));
        let data = base64(&std::fs::read_to_string(source).unwrap());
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

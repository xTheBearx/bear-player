// Exact pictures of small H.264 streams. The digests come from FFmpeg. All
// streams are encoded from synthetic patterns with x264.
use base64::decode;
use bear_player::Media;
use sha2::{Digest, Sha256};

mod base64 {
    pub fn decode(text: &str) -> Vec<u8> {
        let code = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let digits: Vec<usize> = text
            .bytes()
            .filter_map(|c| code.iter().position(|&v| v == c))
            .collect();
        let mut out = vec![];
        for c in digits.chunks(4) {
            let v = c.iter().fold(0, |v, d| v << 6 | d) << (6 * (4 - c.len()));
            out.extend(
                [v >> 16, v >> 8, v]
                    .map(|v| v as u8)
                    .iter()
                    .take(c.len() - 1),
            )
        }
        out
    }
}
/// Name, stream and the start of the SHA-256 digest of every picture.
type Case = (&'static str, &'static str, &'static [&'static str]);
const CASES: [Case; 6] = [
    // Mixed frame and field pairs, temporal direct, implicit weights and
    // the default scaling lists, two slices per picture.
    (
        "mixed",
        include_str!("fixtures/mixed.h264.b64"),
        &[
            "a1b403b7351c0857",
            "4fc6f2fc7f10f0d4",
            "6cfc94a7dccba7b4",
            "e173debe1f156e8a",
            "66301754f2097fbb",
        ],
    ),
    // Mixed pairs with bottom field first, spatial direct, CAVLC.
    (
        "spatial",
        include_str!("fixtures/spatial.h264.b64"),
        &[
            "129d41c4ff059ca6",
            "3a36beb815735565",
            "c47df250b6229818",
            "e8b1e3cbfddf0791",
            "893d2cfc6f05e9bd",
        ],
    ),
    // 4:2:2 with ten bits and weighted prediction.
    (
        "deep",
        include_str!("fixtures/deep.h264.b64"),
        &[
            "70395fe0074de98b",
            "4a66490b8756c3d6",
            "0d190909d291b267",
            "d343705427b795b3",
            "1210b56269b15589",
        ],
    ),
    // 4:4:4 with constrained intra prediction.
    (
        "full",
        include_str!("fixtures/full.h264.b64"),
        &[
            "12afdba773f6c451",
            "bb99972ec3e54099",
            "39c69b7a74a2e6df",
            "fd3e512989e3befd",
            "4880e1a9be9f6acb",
        ],
    ),
    // 4:4:4 without loss.
    (
        "exact",
        include_str!("fixtures/exact.h264.b64"),
        &["05892b834444a364", "05892b834444a364"],
    ),
    // Monochrome with open groups of pictures.
    (
        "gray",
        include_str!("fixtures/gray.h264.b64"),
        &[
            "2dcc9b910ab69551",
            "32fb302bd3095392",
            "589b506f8e89282f",
            "d7638ee44fcfd4f2",
            "a05905bdfb2aacae",
        ],
    ),
];

#[test]
fn exact_pictures() {
    bear_player::native_pictures(true);
    for (name, text, expected) in CASES {
        let m = Media::decode(&decode(text)).expect(name);
        let digests: Vec<String> = m
            .frames
            .iter()
            .map(|f| {
                Sha256::digest(f)[..8]
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect()
            })
            .collect();
        assert_eq!(digests, expected, "{name}")
    }
}

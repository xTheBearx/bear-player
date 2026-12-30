// Load and decode the shared binary test vectors stored as Base64.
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
pub fn fixture(name: &str) -> Vec<u8> {
    let source = format!("{}/tests/fixtures/{name}.b64", env!("CARGO_MANIFEST_DIR"));
    base64(&std::fs::read_to_string(source).unwrap())
}

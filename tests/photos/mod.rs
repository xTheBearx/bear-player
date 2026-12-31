//! Read synthetic images shared by the decoder and isolated worker tests.

use std::path::Path;

pub fn fixture(name: &str) -> Vec<u8> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/photos");
    let path = root.join(format!("{name}.hex"));
    let hex = std::fs::read_to_string(path).unwrap();
    let mut data = Vec::new();
    for line in hex.lines() {
        assert!(line.len().is_multiple_of(2));
        for i in (0..line.len()).step_by(2) {
            data.push(u8::from_str_radix(&line[i..i + 2], 16).unwrap());
        }
    }
    data
}

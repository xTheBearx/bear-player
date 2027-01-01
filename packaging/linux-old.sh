#!/bin/bash
# Build for the oldest supported Linux system in Docker. Use the host Rust
# toolchain and sources. Link SDL into the binary.
# Needs Docker and Rust 1.93. The result is target/release/bear-player_*.deb.
set -euo pipefail
cd "$(dirname "$0")/.."
rust=$(rustc +1.93.0 --print sysroot)
cargo +1.93.0 fetch --locked
docker build --network host -t bear-player-linux \
    -f packaging/linux.Dockerfile packaging
mkdir -p target/old target/release
docker run --rm --network none --user "$(id -u):$(id -g)" \
    -v "$PWD:/src:ro" -v "$PWD/target/old:/out" -v "$rust:/rust:ro" \
    -v "${CARGO_HOME:-$HOME/.cargo}/registry:/cargo/registry:ro" \
    -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/out \
    -e PATH=/rust/bin:/usr/bin:/bin -w /src \
    bear-player-linux cargo build --release --locked --offline \
    --bin bear-player --features own-sdl
python3 packaging/linux.py target/old/release/bear-player

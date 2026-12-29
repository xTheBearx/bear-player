"""Build and unpack-check a Debian package from the locked release binary."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

root = Path(__file__).resolve().parents[1]
target = root / "target/release"
version = tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"]
arch = subprocess.check_output(["dpkg", "--print-architecture"], text=True).strip()
dest = target / f"bear-player_{version}_{arch}.deb"
with tempfile.TemporaryDirectory() as tmp:
    staging = Path(tmp) / "stage"
    for name in ("DEBIAN", "usr/bin", "usr/share/applications", "usr/share/icons/hicolor/256x256/apps", "usr/share/doc/bear-player"):
        (staging / name).mkdir(parents=True)
    (staging / "DEBIAN/control").write_text(f"""Package: bear-player
Version: {version}
Architecture: {arch}
Maintainer: Bear Player project <noreply@github.com>
Section: video
Priority: optional
Depends: libsdl2-2.0-0 (>= 2.0.16), fonts-dejavu-core, libglib2.0-0, libglib2.0-bin, shared-mime-info, curl, ca-certificates, libc6, libgcc-s1
Recommends: zenity | kdialog
Description: Rust desktop media player with local playlists and captions
""")
    (staging / "usr/share/applications/bear-player.desktop").write_text("""[Desktop Entry]
Type=Application
Name=Bear Player
Comment=Play local video, music and slideshows
Exec=bear-player %F
Icon=bear-player
Terminal=false
Categories=AudioVideo;Player;
MimeType=video/mp4;video/x-matroska;audio/mpeg;audio/flac;audio/x-wav;audio/x-mpegurl;
""")
    shutil.copy(root / "packaging/icon.png", staging / "usr/share/icons/hicolor/256x256/apps/bear-player.png")
    binary = target / "bear-player"
    shutil.copy2(binary, staging / "usr/bin/bear-player")
    for file in ("README.md", "DECODERS.md", "STANDARDS.md", "ROADMAP.md", "LICENSE", "THIRD-PARTY.txt", "packaging/bindings.txt"):
        shutil.copy(root / file, staging / "usr/share/doc/bear-player")
    (staging / "usr/share/doc/bear-player/copyright").write_text("""Bear Player
Copyright (C) 2026 xTheBearx and contributors
Source: https://github.com/xTheBearx/bear-player

Licensed under the GNU General Public License, version 3 or later, whose text
is in /usr/share/common-licenses/GPL-3. The notices of others are in
THIRD-PARTY.txt beside this file.
""")
    subprocess.run(["dpkg-deb", "--build", "--root-owner-group", staging, dest], check=True)
    check = Path(tmp) / "verify"
    subprocess.run(["dpkg-deb", "--extract", dest, check], check=True)
    assert (check / "usr/bin/bear-player").read_bytes() == binary.read_bytes()
    assert (check / "usr/share/applications/bear-player.desktop").exists()
    assert (check / "usr/share/icons/hicolor/256x256/apps/bear-player.png").exists()

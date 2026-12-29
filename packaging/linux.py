"""Build and unpack-check a Debian package from the locked release binary."""
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib

root = Path(__file__).resolve().parents[1]
target = root / "target/release"
version = tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"]
arch = subprocess.check_output(["dpkg", "--print-architecture"], text=True).strip()
dest = target / f"bear-player_{version}_{arch}.deb"
binary = target / "bear-player"
# The program starts only with a C library that has all versions it names, even
# if weak symbols alone use one. Only a version that is itself weak may be missing.
versions = subprocess.check_output(["readelf", "--version-info", "--wide", binary], text=True)
needs = [tuple(map(int, v.split("."))) for v, flags in
         re.findall(r"Name: GLIBC_([0-9.]+)\s+Flags: (.*?)\s+Version:", versions) if "WEAK" not in flags]
libc = ".".join(map(str, max(needs)))
if max(needs) > (2, 39):
    raise SystemExit(f"The package would need glibc {libc}. Build it on Ubuntu 24.04 or older.")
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
Depends: libsdl2-2.0-0 (>= 2.0.16), fonts-dejavu-core, libglib2.0-0, libglib2.0-bin, shared-mime-info, curl, ca-certificates, libc6 (>= {libc}), libgcc-s1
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

"""Build and unpack-check a Debian package from a release binary.

python3 packaging/linux.py          # Native release build
python3 packaging/linux.py PROGRAM  # Old Linux build"""

from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib

root = Path(__file__).resolve().parents[1]
target = root / "target/release"
version = tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"]
arch = subprocess.check_output(
    ["dpkg", "--print-architecture"], text=True
).strip()
dest = target / f"bear-player_{version}_{arch}.deb"
binary = Path(sys.argv[1]) if sys.argv[1:] else target / "bear-player"
# The program starts only with a C library that has all versions it names, even
# if only weak symbols use it. A weak version itself may be missing.
versions = subprocess.check_output(
    ["readelf", "--version-info", "--wide", binary], text=True
)
needs = [
    tuple(map(int, v.split(".")))
    for v, flags in re.findall(
        r"Name: GLIBC_([0-9.]+)\s+Flags: (.*?)\s+Version:", versions
    )
    if "WEAK" not in flags
]
libc = ".".join(map(str, max(needs)))
if sys.argv[1:] and max(needs) > (2, 19):
    raise SystemExit(f"The package for old systems would need glibc {libc}")
if "libSDL2" in subprocess.check_output(
    ["readelf", "--dynamic", binary], text=True
):
    if sys.argv[1:]:
        raise SystemExit(
            "The package for old systems needs SDL inside the player"
        )
    screen = "libsdl2-2.0-0 (>= 2.28)"
    more = ""
else:
    # What SDL opens when the player starts. It uses Wayland only if asked to
    # or
    # if there is no X11, and the graphics card if it can. The libXi of Ubuntu
    # 14.04 never gives back a lock, which stops the player at its first window.
    screen = (
        "libx11-6, libxext6, libxcursor1, libxi6 (>= 2:1.7.4), libxfixes3, "
        "libxrandr2, libxss1, "
        "libasound2 | libasound2t64, libpulse0"
    )
    more = (
        ", libgl1 | libgl1-mesa-glx, libwayland-client0, "
        "libwayland-cursor0, libwayland-egl1, libxkbcommon0"
    )
with tempfile.TemporaryDirectory() as tmp:
    staging = Path(tmp) / "stage"
    for name in (
        "DEBIAN",
        "usr/bin",
        "usr/share/applications",
        "usr/share/icons/hicolor/256x256/apps",
        "usr/share/doc/bear-player",
    ):
        (staging / name).mkdir(parents=True)
    (staging / "DEBIAN/control").write_text(f"""Package: bear-player
Version: {version.replace("-rc.", "~rc.")}
Architecture: {arch}
Maintainer: Bear Player project <noreply@github.com>
Section: video
Priority: optional
Depends: {screen}, fonts-dejavu-core, libglib2.0-bin, shared-mime-info, curl, \
ca-certificates, xdg-utils, libc6 (>= {libc}), libgcc-s1 | libgcc1
Recommends: zenity | kdialog{more}
Description: Rust desktop media player with local playlists and captions
""")
    (staging / "usr/share/applications/bear-player.desktop").write_text(
        """[Desktop Entry]
Type=Application
Name=Bear Player
Comment=Play local video, music and slideshows
Exec=bear-player %F
Icon=bear-player
Terminal=false
Categories=AudioVideo;Player;
MimeType=video/mp4;video/x-matroska;audio/mpeg;audio/flac;audio/x-wav;\
audio/x-mpegurl;
"""
    )
    shutil.copy(
        root / "packaging/icon.png",
        staging / "usr/share/icons/hicolor/256x256/apps/bear-player.png",
    )
    shutil.copy2(binary, staging / "usr/bin/bear-player")
    manual = Path("usr/share/doc/bear-player")
    documents = [
        "README.md",
        "docs/DECODERS.md",
        "docs/STANDARDS.md",
        "docs/ROADMAP.md",
        "docs/HELP.md",
        "docs/images/player-dark.png",
        "packaging/icon.png",
        "LICENSE",
        "THIRD-PARTY.txt",
    ]
    for name in documents:
        target_file = staging / manual / name
        target_file.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(root / name, target_file)
    shutil.copy(root / "packaging/bindings.txt", staging / manual)
    (staging / "usr/share/doc/bear-player/copyright").write_text("""Bear Player
Copyright (C) 2026 xTheBearx and contributors
Source: https://github.com/xTheBearx/bear-player

Licensed under the GNU General Public License, version 3, whose text
is in /usr/share/common-licenses/GPL-3. The notices of others are in
THIRD-PARTY.txt beside this file.
""")
    # Older systems cannot read what newer ones write by themselves.
    subprocess.run(
        [
            "dpkg-deb",
            "--root-owner-group",
            "-Zxz",
            "--no-uniform-compression",
            "--build",
            staging,
            dest,
        ],
        check=True,
    )
    check = Path(tmp) / "verify"
    subprocess.run(["dpkg-deb", "--extract", dest, check], check=True)
    assert (check / "usr/bin/bear-player").read_bytes() == binary.read_bytes()
    assert (check / "usr/share/applications/bear-player.desktop").exists()
    icons = check / "usr/share/icons/hicolor/256x256/apps"
    assert (icons / "bear-player.png").exists()
    for name in documents:
        installed = check / manual / name
        assert installed.read_bytes() == (root / name).read_bytes()

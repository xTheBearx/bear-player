"""Minimal unencrypted VMG and VTS tables with a split VOB and two chapters."""

import struct


def _title_table(root):
    vmg = bytearray(4096)
    vmg[:12] = b"DVDVIDEO-VMG"
    struct.pack_into(">I", vmg, 0xC4, 1)
    # Disc title one is missing. A valid JumpTT must still reach title two.
    struct.pack_into(">H2xI", vmg, 2048, 2, 31)
    vmg[2062:2064] = bytes([99, 1])
    vmg[2074:2076] = bytes([1, 1])
    (root / "VIDEO_TS.IFO").write_bytes(vmg)


def _menu(root, vts):
    # First menu language, one chain. Copy PTTN into GPRM0 and
    # branch to the return jump when the current chapter exceeds one.
    struct.pack_into(">I", vts, 0xD0, 3)
    menu = bytearray(2048)
    struct.pack_into(">H2xI2sBBI", menu, 0, 1, 2047, b"en", 0, 128, 16)
    struct.pack_into(">H2xI4xI", menu, 16, 1, 2031, 16)
    struct.pack_into(">H", menu, 32 + 0xE4, 236)
    commands = bytes.fromhex(
        "61 00 00 00 00 87 00 00 "
        "00 d1 00 00 00 01 00 04 "
        "30 05 00 02 00 01 00 00 "
        "30 05 00 01 00 01 00 00"
    )
    struct.pack_into(">H4xH", menu, 268, 4, 39)
    menu[276:308] = commands
    vts.extend(menu)
    (root / "VTS_01_0.IFO").write_bytes(vts)


def _navigation(root):
    nav = bytearray(2048)
    nav[38:45] = bytes([0, 0, 1, 0xBF, 3, 0xD4, 0])
    nav[0x8E] = 1
    nav[0x9E] = 4
    nav[0xBB + 10 : 0xBB + 18] = bytes([0x30, 5, 0, 2, 0, 1, 0, 0])
    # Chapter > title-in-set enables a return button in chapter two.
    # An unknown GPRM must not make a != comparison succeed.
    nav[0xBB + 28 : 0xBB + 36] = bytes([0x30, 0x55, 0, 1, 0, 1, 0x87, 0x85])
    nav[0xBB + 46 : 0xBB + 54] = bytes([0x30, 0x35, 0, 1, 0, 1, 0x87, 0])
    nav[0xBB + 64 : 0xBB + 72] = bytes([0x20, 4, 0, 0, 0, 0, 0, 1])
    (root / "VTS_01_0.VOB").write_bytes(nav)
    nav[0x9E] = 2
    nav[0xBB + 10 : 0xBB + 18] = bytes([0x30, 2, 0, 0, 0, 1, 0, 0])
    nav[0xBB + 28 : 0xBB + 36] = bytes([0x30, 0x52, 0, 0, 0, 2, 0x84, 0x85])
    (root / "VIDEO_TS.VOB").write_bytes(nav)


def make_disc(root):
    video = (root / "audio.vob").read_bytes()
    sectors, rem = divmod(len(video), 2048)
    assert not rem and sectors >= 4
    cut = sectors // 2
    (root / "VTS_01_1.VOB").write_bytes(video[: 2048 * cut])
    (root / "VTS_01_2.VOB").write_bytes(video[2048 * cut :])
    _title_table(root)
    vts = bytearray(6144)
    vts[:12] = b"DVDVIDEO-VTS"
    struct.pack_into(">II", vts, 0xC8, 1, 2)
    struct.pack_into(">H2xIIHHHH", vts, 2048, 1, 19, 12, 1, 1, 1, 2)
    struct.pack_into(">H2xI4xI", vts, 4096, 1, 511, 16)
    pgc = 4112
    struct.pack_into(">BB", vts, pgc + 2, 2, 2)
    struct.pack_into(">HH", vts, pgc + 0xE6, 236, 238)
    vts[pgc + 236 : pgc + 238] = bytes([1, 2])
    for k, (start, end) in enumerate([(0, cut), (cut, sectors)]):
        struct.pack_into(
            ">4xII8xI", vts, pgc + 238 + 24 * k, 0x45, start, end - 1
        )
    _menu(root, vts)
    _navigation(root)


def _angle_files(root):
    first = (root / "audio.vob").read_bytes()
    second = (root / "second.vob").read_bytes()
    assert len(second) % 2048 == 0
    (root / "VTS_01_1.VOB").write_bytes(first)
    (root / "VTS_01_2.VOB").write_bytes(second)
    manager = root / "VIDEO_TS.IFO"
    vmg = bytearray(manager.read_bytes())
    vmg[2069] = 2
    manager.write_bytes(vmg)
    return first, second


def make_angles(root):
    """Two chapters each contain two independently stored camera angles."""
    make_disc(root)
    first, second = _angle_files(root)
    path = root / "VTS_01_0.IFO"
    vts = bytearray(path.read_bytes())
    pgc = 4112
    vts[pgc + 3] = 4
    vts[pgc + 237] = 3
    # Entry sets GPRM1 to 2. On completion link to chapter 2 only if
    # the activated menu program copied chapter 2 into GPRM0.
    struct.pack_into(">H", vts, pgc + 0xE4, 352)
    struct.pack_into(">HHHH", vts, pgc + 352, 1, 1, 0, 23)
    vts[pgc + 360 : pgc + 376] = bytes.fromhex(
        "71 00 00 01 00 02 00 00 20 25 00 00 00 01 00 02"
    )
    a, b = len(first) // 2048, len(second) // 2048
    for k, (start, end) in enumerate(
        [(0, a // 2), (a, a + b // 2), (a // 2, a), (a + b // 2, a + b)]
    ):
        struct.pack_into(
            ">B3xII8xI",
            vts,
            pgc + 238 + 24 * k,
            [0x50, 0xD0][k % 2],
            0x45,
            start,
            end - 1,
        )
    path.write_bytes(vts)


def _camera_units(root):
    units = []
    for name in ("audio.vob", "second.vob"):
        data = (root / name).read_bytes()
        starts = [
            i
            for i in range(0, len(data), 2048)
            if data[i + 1024 : i + 1031] == bytes.fromhex("000001bf03fa01")
        ]
        assert len(starts) >= 4 and starts[0] == 0
        units.append(
            [
                bytearray(data[a:b])
                for a, b in zip(starts, starts[1:] + [len(data)])
            ]
        )
    return units


def _append_unit(output, vts, position, unit):
    chapter, i, angle = position
    cell = 2 * chapter + angle
    offset = 4112 + 238 + 24 * cell
    vts[offset] |= 4
    sector = len(output) // 2048
    if i == 0:
        struct.pack_into(">I", vts, offset + 8, sector)
    struct.pack_into(
        ">II", unit, 1031 + 4, sector, len(unit) // 2048 - 1
    )
    struct.pack_into(
        ">HBB", unit, 1031 + 24, angle + 1, 0, chapter + 1
    )
    output.extend(unit)
    struct.pack_into(
        ">I", vts, offset + 20, len(output) // 2048 - 1
    )


def _interleaved_video(units, output, vts):
    for chapter in range(2):
        pieces = [
            u[: len(u) // 2] if chapter == 0 else u[len(u) // 2 :]
            for u in units
        ]
        for i, angle, unit in _angle_order(pieces):
            _append_unit(output, vts, (chapter, i, angle), unit)


def _angle_order(pieces):
    for i in range(max(map(len, pieces))):
        for angle, group in enumerate(pieces):
            if i < len(group):
                yield i, angle, group[i]


def _highlight(backdrop, menu):
    backdrop[0xBB] |= 0x40
    backdrop[0xA3:0xA7] = bytes.fromhex("001000f0")
    spu = bytes.fromhex(
        "001e0006 9090 00000006 01 033210 040000 05010011008009 0600040005 ff"
    )
    assert len(spu) == 30
    packet = bytes.fromhex("000001bd002280000020") + spu
    padding = 2048 - 14 - len(packet) - 6
    pack = (
        backdrop[:14]
        + packet
        + bytes.fromhex("000001be")
        + struct.pack(">H", padding)
    )
    backdrop[2048:2048] = pack + bytes([255]) * padding
    menu.write_bytes(backdrop)


def _interleaved_menu(root, path, vts):
    # Give the interleaved fixture an authored MPEG menu picture. The
    # second and third commands are hidden at playback time zero.
    menu = root / "VTS_01_0.VOB"
    backdrop = bytearray((root / "audio.vob").read_bytes())
    backdrop[0x8E : 0xBB + 72] = menu.read_bytes()[0x8E : 0xBB + 72]
    for i in range(4):
        offset = 0xBB + 18 * i
        backdrop[offset : offset + 3] = ((16 << 12) | 143).to_bytes(3, "big")
        y = 8 + 26 * i
        backdrop[offset + 3 : offset + 6] = ((y << 12) | (y + 19)).to_bytes(
            3, "big"
        )
    # Two interlaced rows of index 1 at (16, 8). Transparent normally,
    # white when the first button is highlighted using color group 1.
    palette = 3 * 2048 + 32 + 0xA4 + 4
    vts[palette : palette + 4] = bytes([0, 235, 128, 128])
    path.write_bytes(vts)
    _highlight(backdrop, menu)


def _title_branch(root, vts, output, cut):
    # Separate title set with two chapter maps. Its post-command jumps
    # to chapter two of the second title using JumpVTS_PTT.
    branch = bytearray(vts)
    struct.pack_into(
        ">H2xIII8H", branch, 2048, 2, 31, 16, 24, 1, 1, 1, 2, 1, 1, 1, 2
    )
    branch[4112 + 368 : 4112 + 376] = bytes.fromhex("30 05 00 02 00 02 00 00")
    (root / "VTS_02_0.IFO").write_bytes(branch)
    (root / "VTS_02_1.VOB").write_bytes(output[:cut])
    (root / "VTS_02_2.VOB").write_bytes(output[cut:])


def interleave(root):
    """Patch the DVD muxer's empty DSI fields and alternate camera units."""
    make_angles(root)
    units = _camera_units(root)
    path = root / "VTS_01_0.IFO"
    vts = bytearray(path.read_bytes())
    output = bytearray()
    _interleaved_video(units, output, vts)
    cut = len(output) // 4096 * 2048
    (root / "VTS_01_1.VOB").write_bytes(output[:cut])
    (root / "VTS_01_2.VOB").write_bytes(output[cut:])
    path.write_bytes(vts)
    _interleaved_menu(root, path, vts)
    _title_branch(root, vts, output, cut)

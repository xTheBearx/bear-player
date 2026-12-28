"""Minimal unencrypted VMG and VTS tables with a split VOB and two chapters."""
import struct


def make_disc(root):
    video = (root / "audio.vob").read_bytes()
    sectors, rem = divmod(len(video), 2048)
    assert not rem and sectors >= 4
    cut = sectors // 2
    (root / "VTS_01_1.VOB").write_bytes(video[:2048*cut])
    (root / "VTS_01_2.VOB").write_bytes(video[2048*cut:])
    vmg = bytearray(4096)
    vmg[:12] = b"DVDVIDEO-VMG"
    struct.pack_into(">I", vmg, 0xc4, 1)
    struct.pack_into(">H2xI", vmg, 2048, 1, 19)
    vmg[2062:2064] = bytes([1, 1])
    (root / "VIDEO_TS.IFO").write_bytes(vmg)
    vts = bytearray(6144)
    vts[:12] = b"DVDVIDEO-VTS"
    struct.pack_into(">II", vts, 0xc8, 1, 2)
    struct.pack_into(">H2xIIHHHH", vts, 2048, 1, 19, 12, 1, 1, 1, 2)
    struct.pack_into(">H2xI4xI", vts, 4096, 1, 511, 16)
    pgc = 4112
    struct.pack_into(">BB", vts, pgc+2, 2, 2)
    struct.pack_into(">HH", vts, pgc+0xe6, 236, 238)
    vts[pgc+236:pgc+238] = bytes([1, 2])
    for k, (start, end) in enumerate([(0, cut), (cut, sectors)]):
        struct.pack_into(">4xII8xI", vts, pgc+238+24*k, 0x45, start, end-1)
    (root / "VTS_01_0.IFO").write_bytes(vts)
    nav = bytearray(2048)
    nav[38:45] = bytes([0, 0, 1, 0xbf, 3, 0xd4, 0])
    nav[0x8e] = nav[0x9e] = 1
    nav[0xbb+10:0xbb+18] = bytes([0x30, 5, 0, 2, 0, 1, 0, 0])
    (root / "VTS_01_0.VOB").write_bytes(nav)


def make_angles(root):
    """Two chapters each contain two independently stored camera angles."""
    make_disc(root)
    first = (root / "audio.vob").read_bytes()
    second = (root / "second.vob").read_bytes()
    assert len(second) % 2048 == 0
    (root / "VTS_01_1.VOB").write_bytes(first)
    (root / "VTS_01_2.VOB").write_bytes(second)
    manager = root / "VIDEO_TS.IFO"
    vmg = bytearray(manager.read_bytes())
    vmg[2057] = 2
    manager.write_bytes(vmg)
    path = root / "VTS_01_0.IFO"
    vts = bytearray(path.read_bytes())
    pgc = 4112
    vts[pgc+3] = 4
    vts[pgc+237] = 3
    a, b = len(first)//2048, len(second)//2048
    for k,(start,end) in enumerate([(0,a//2),(a,a+b//2),(a//2,a),(a+b//2,a+b)]):
        struct.pack_into(">B3xII8xI", vts, pgc+238+24*k, [0x50,0xd0][k%2], 0x45, start, end-1)
    path.write_bytes(vts)

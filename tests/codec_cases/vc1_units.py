"""Generate VC-1 bitstreams and compare their decoded frames."""

def compare_avi(rig, name, movie, count):
    (rig.root / (name + ".avi")).write_bytes(movie)
    rig.ff(
        "-i", name + ".avi", "-c", "copy", "-packet_size", "512", name + ".wmv"
    )
    rig.compare_video(name + ".wmv", count)
    rig.example("seek", name + ".wmv")


def unit(kind,bits):
    bits+="1"
    payload = int(bits.ljust((len(bits) + 7) // 8 * 8, "0"), 2).to_bytes(
        (len(bits) + 7) // 8, "big"
    )
    out=bytearray([0,0,1,kind])
    for byte in payload:
        if out[-2:]==bytes(2) and byte<4:
            out.append(3)
        out.append(byte)
    return out


def entry_point():
    return unit(14,"0100010000011000")


def _remux(rig, name, stream, count):
    (rig.root / (name + ".vc1")).write_bytes(stream)
    rig.ff(
        "-r", "25", "-f", "vc1", "-i", name + ".vc1", "-c", "copy",
        "-packet_size", "512", name + ".wmv",
    )
    rig.compare_video(name + ".wmv", count)


def compare_stream(rig, name, stream, count):
    """Remux an advanced profile vector and exercise decoding and seeking."""
    _remux(rig, name, stream, count)
    rig.example("seek", name + ".wmv")


def compare_both(rig, name, stream, count):
    """Check the raw elementary stream as well as the container."""
    _remux(rig, name, stream, count)
    rig.compare_video(name + ".vc1", count)
    rig.example("seek", name + ".wmv")

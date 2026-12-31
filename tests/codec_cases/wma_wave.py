"""Generate WMA packet streams for Professional and Lossless tests."""

from struct import pack


def wave_bytes(fmt, data):
    """Wrap the exact format descriptor and encoded packets in a RIFF file."""
    wave = (
        b"WAVEfmt "
        + pack("<I", len(fmt))
        + fmt
        + b"data"
        + pack("<I", len(data))
        + data
    )
    return b"RIFF" + pack("<I", len(wave)) + wave


def padded_frames(rig, stem,channels,stride,bodies,tag=0x162,rate=44100):
    width=(stride*8).bit_length()
    capacity=stride*8-6-width
    data=bytearray()
    for body in bodies:
        length=width+len(body)
        assert length<1<<width
        frame=f"{length:0{width}b}"+body
        for pos in range(0,length,capacity):
            payload=frame[pos:pos+capacity]
            carry=len(payload) if pos else 0
            packet=f"{len(data)//stride%16:04b}00{carry:0{width}b}"+payload
            data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    fmt=pack("<HHIIHHHHIIII",tag,channels,rate,16000*channels,stride,16,18,16,
             4 if channels==1 else 3,0,0,64)
    wave = wave_bytes(fmt, data)
    (rig.root/(stem+".wav")).write_bytes(wave)
    rig.ff("-i",stem+".wav","-c","copy","-packet_size","512",stem+".wma")
    raw=rig.example("pcm",stem+".wav")
    assert raw==rig.example("pcm",stem+".wma")
    rig.example("seek",stem+".wav",stem+".wma")
    return raw


def write_frames(rig,stem,fmt,frames,stride):
    width=(stride*8).bit_length()
    data=bytearray()
    for i,body in enumerate(frames):
        packet=(
            f"{i%16:04b}00"+"0"*width
            +format(width+len(body),f"0{width}b")+body
        )
        assert len(packet)<=stride*8
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    wave = wave_bytes(fmt, data)
    (rig.root/f"{stem}.wav").write_bytes(wave)

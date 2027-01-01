"""Generate WMA packet streams and compare PCM samples across profiles."""

from dataclasses import dataclass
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


@dataclass(frozen=True)
class WmaFormat:
    channels: int
    stride: int
    tag: int = 0x162
    rate: int = 44100

    def descriptor(self):
        return pack(
            "<HHIIHHHHIIII", self.tag, self.channels, self.rate,
            16000 * self.channels, self.stride, 16, 18, 16,
            4 if self.channels == 1 else 3, 0, 0, 64,
        )


def padded_frames(rig, stem, profile, bodies):
    stride = profile.stride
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
    mux_wma(rig, stem, wave_bytes(profile.descriptor(), data))
    raw=rig.example("pcm",stem+".wav")
    assert raw==rig.example("pcm",stem+".wma")
    rig.example("seek",stem+".wav",stem+".wma")
    return raw


def framed_packets(frames, stride):
    width=(stride*8).bit_length()
    data=bytearray()
    for i,body in enumerate(frames):
        packet=(
            f"{i%16:04b}00"+"0"*width
            +format(width+len(body),f"0{width}b")+body
        )
        assert len(packet) <= stride * 8, (i, len(packet), stride * 8)
        data+=int(packet.ljust(stride*8,"0"),2).to_bytes(stride,"big")
    return data


def block_alignment(fmt):
    """Use the encoded WAVEFORMATEX nBlockAlign as the packet stride."""
    return int.from_bytes(fmt[12:14], "little")


def write_frames(rig, stem, fmt, frames):
    wave = wave_bytes(fmt, framed_packets(frames, block_alignment(fmt)))
    (rig.root/f"{stem}.wav").write_bytes(wave)


def mux_wma(rig, stem, wave, packet_size="512"):
    """Send identical encoded frames to the WAV and ASF readers."""
    (rig.root / (stem + ".wav")).write_bytes(wave)
    rig.ff(
        "-i", stem + ".wav", "-c", "copy",
        "-packet_size", packet_size, stem + ".wma",
    )


def peak_error(samples, reference, channels):
    """Expand mono to stereo when comparing the player's PCM."""
    return max(
        abs(x - reference[i // 2 * channels + i % channels])
        for i, x in enumerate(samples)
    )


def spectral_indices(j):
    """Vary all ten quantized LSP indices across the frames."""
    return "".join(
        format((j * (2 * k + 1) + k * k) % (1 << width), f"0{width}b")
        for k, width in enumerate([3] + [4] * 7 + [3] * 2)
    )


def spectral_frames(rate, ch, bands, stride):
    """Use identical LSP indices and noise bands for WMA1 and WMA2."""
    frames = bytearray()
    for j in range(10):
        packet = ("1" if ch == 1 else "010") + "0111100"
        if bands:
            packet += "1" + "0" * (bands - 1) + "0101111"
        packet += spectral_indices(j)
        packet += "000" * 5 + ("011110" if rate < 32000 else "111101")
        frames += int(packet.ljust(8 * stride, "0"), 2).to_bytes(stride, "big")
    return frames


def replace_frames(wave, frames, *, pad=False):
    """Keep RIFF's overall size distinct from the unpadded data length."""
    start = wave.index(b"data") + 8
    wave[start:] = frames
    if pad and len(frames) % 2:
        wave.append(0)
    wave[start - 4 : start] = len(frames).to_bytes(4, "little")
    wave[4:8] = (len(wave) - 8).to_bytes(4, "little")

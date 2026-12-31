"""WMA Standard noise, seeking and window changes."""

import array
from dataclasses import dataclass
from struct import pack

from .wma_wave import (
    mux_wma,
    peak_error,
    replace_frames,
    spectral_frames,
    spectral_indices,
    wave_bytes,
)


@dataclass(frozen=True)
class WindowFrames:
    """A WMA1 block sequence in either contiguous or split packets."""

    fmt: bytes
    full: int
    sizes: list
    width: int
    packets: list

    def _records(self, group):
        sizes, width, packets = self.sizes, self.width, self.packets
        # Start the last frame of each group just before a packet boundary.
        # Vary the break inside the window codes, gain and exponents.
        records = []
        for i in range(0, len(packets), group):
            prefix = (
                ""
                if i == 0
                else f"{sizes[i - 1]:0{width}b}{sizes[i]:0{width}b}"
            )
            data = prefix + "".join(packets[i : i + group])
            tail = packets[i + group - 1]
            cut = (
                len(data)
                - len(tail)
                + min(len(tail) - 1, [1, 3, 7, 17, 39][(i // group) % 5])
            )
            records.append((data[:cut], data[cut:]))
        return records

    def split_wave(self, group):
        fmt, full = self.fmt, self.full
        records = self._records(group)
        rate = int.from_bytes(fmt[4:8], "little")
        avg = int.from_bytes(fmt[8:12], "little")
        offset_bits = ((avg * full + rate // 2) // rate).bit_length() + 4
        stride = int.from_bytes(fmt[12:14], "little") * group
        capacity = stride * 8 - 8 - offset_bits
        data = bytearray()
        carry = ""
        for i, (head, rest) in enumerate(records + [("0", "")]):
            length = capacity - len(head)
            assert len(carry) <= length < 1 << offset_bits
            count = group if i < len(records) else 1
            packet = (
                f"{i % 16:04b}{count:04b}{length:0{offset_bits}b}"
                + carry.ljust(length, "0")
                + head
            )
            data += int(packet, 2).to_bytes(stride, "big")
            carry = rest
        split = bytearray(fmt)
        split[12:14] = pack("<H", stride)
        split[20] |= 2
        return wave_bytes(split, data)


def _check_split(rig, name, wave, raw):
    mux_wma(rig, name, wave)
    assert (
        raw
        == rig.example("pcm", name + ".wav")
        == rig.example("pcm", name + ".wma")
    ), name
    rig.example("seek", name + ".wav", name + ".wma")


def noise(rig):
    # Noise flags measured with low-rate WMA2 line spectral pairs.
    # The sample rate controls the grid, even when the noise cutoff
    # comes from a neighboring rate.
    for rate,kbps,ch,bands in [
            (8000,8,1,0),(8000,10,2,4),(8000,11,2,3),(8000,13,2,0),
            (11025,8,1,2),(12000,8,1,3),(16000,8,1,7),(16000,9,1,4),
            (16000,16,2,7),(16000,17,2,4),(22050,12,1,3),(22050,16,1,2),
            (24000,14,1,3),(24000,18,1,2),(32000,8,1,2),(32000,20,1,2),
            (44100,8,1,4),(48000,8,1,3),(48000,28,1,3)]:
        name=f"low-v2-{rate}-{kbps}-{ch}"
        n=512 if rate<=16000 else 1024 if rate==22050 else 2048
        stride=kbps*125*n//rate
        fmt=pack("<HHIIHHH",0x161,ch,rate,kbps*125,stride,16,10)+bytes(10)
        frames = spectral_frames(rate, ch, bands, stride)
        (rig.root / (name + ".wav")).write_bytes(wave_bytes(fmt, frames))
        ref=array.array("f",rig.ff("-i",name+".wav","-f","f32le","-"))
        samples=array.array("f",rig.example("pcm",name+".wav"))
        assert len(samples)==18*n and len(ref)==9*n*ch and max(ref)>0.00001
        assert peak_error(samples, ref, ch) < 0.000002, name
        rig.ff("-i",name+".wav","-c","copy",name+".wma")
        assert rig.example("pcm",name+".wma")==samples.tobytes()
        rig.example("seek",name+".wav",name+".wma")
    print("WMA2 low-rate noise substitution and indexed seeks OK")


def _repeated_indices(pos):
    return "".join(
        format(pos % 8, f"0{width}b") for width in [3] + [4] * 7 + [3] * 2
    )


def _seek_levels(packet, ch):
    for channel in range(ch):
        packet += ("000" if channel == 0 else "001") * 12 + "011110"
        if ch == 2:
            packet += "0" * (-len(packet) % 8)
    return packet


def _seek_frames(ch, stride):
    sequence = [0, 1, 2, 1, 0] * 27
    sizes = [s for s in sequence for _ in range(1 << s)] + [0]
    frames = bytearray()
    pos = 0
    packet = "0000"  # Initial previous and current window sizes.
    for shift in sequence:
        for sub in range(1 << shift):
            packet += (
                f"{sizes[pos + 1]:02b}"
                + ("1" if ch == 1 else "011")
                + "0110000"
            )
            if shift:
                packet += "1" if sub == 0 else "0"
            if sub == 0:
                packet += ch * _repeated_indices(pos)
            packet = _seek_levels(packet, ch)
            pos += 1
        frames += int(packet.ljust(8 * stride, "0"), 2).to_bytes(stride, "big")
        packet = ""
    return frames


def seeking(rig):
    # Cross the seek checkpoint with three window sizes at 8 kHz.
    for kb, ch in [(8, 1), (12, 1), (16, 1), (20, 1), (13, 2), (23, 2)]:
        name = f"speech-variable-{kb}"
        wave = bytearray((rig.root / "audio-v1-8000-1-24.wav").read_bytes())
        wave[22] = ch
        stride = kb * 8
        wave[28:32] = (kb * 125).to_bytes(4, "little")
        wave[32:34] = stride.to_bytes(2, "little")
        wave[40] = 12
        frames = _seek_frames(ch, stride)
        replace_frames(wave, frames)
        mux_wma(rig, name, wave)
        ref = array.array("f", rig.ff("-i", name + ".wav", "-f", "f32le", "-"))
        samples = array.array("f", rig.example("pcm", name + ".wma"))
        assert (
            len(samples) == 2 * len(ref) // ch == 2 * 134 * 512
            and max(ref) > 0.001
        )
        assert peak_error(samples, ref, ch) < 0.000002, name
        assert samples.tobytes() == rig.example("pcm", name + ".wav")
        rig.example("seek", name + ".wav", name + ".wma")
    print("WMA1 low-rate mixed windows and indexed seek OK")


def _window_sequence(rate, deltas):
    pattern = list(range(len(deltas))) + [1, 0]
    # At 44.1 kHz both one- and two-frame reservoir packets exceed
    # the 256-packet startup budget before any channel is active.
    lead = 514 if rate == 44100 else 40 if rate == 16000 else 0
    # At 44.1 kHz the first 32 audible frames fit both layouts.
    # The ordinary grid interprets 102 zero deltas as 34 coefficients.
    flat = 32 if rate == 44100 else 0
    sequence = [0] * (lead + flat) + pattern * (
        24 if rate in (16000, 44100, 48000) else 4
    )
    return sequence, lead, flat


def _window_block(i, j, k, layout):
    noise, deltas, lead, flat = layout
    if i < lead:
        return "0"
    content = "1" + f"{46 + i % 7:07b}"
    coefficients = ("000" if (i + j) % 2 else "001") * 40 + "011110"
    if k == 0:
        content += "0" * noise
    elif j % 2:
        return content + "0" + coefficients
    else:
        content += "1"
    if i < lead + flat:
        content += "01010" + "0" * deltas[k]
    else:
        step = (7 * i + 13 * j) % deltas[k]
        content += "01010" + "0" * step + "1010" + "0" * (deltas[k] - 1 - step)
    return content + coefficients


def _window_packets(sequence, width, layout):
    packets = []
    for i, k in enumerate(sequence):
        size = f"{k:0{width}b}"
        packet = size * 2 if i == 0 else ""
        for j in range(1 << k):
            nxt = k if j + 1 < (1 << k) else sequence[(i + 1) % len(sequence)]
            packet += f"{nxt:0{width}b}" + _window_block(i, j, k, layout)
        packets.append(packet)
    return packets


def _check_windows(rig, stem, frames):
    fmt, packets = frames.fmt, frames.packets
    stride = int.from_bytes(fmt[12:14], "little")
    data = b"".join(
        int(p.ljust(stride * 8, "0"), 2).to_bytes(stride, "big")
        for p in packets
    )
    mux_wma(rig, stem, wave_bytes(fmt, data))
    raw = rig.example("pcm", stem + ".wav")
    assert raw == rig.example("pcm", stem + ".wma")
    rig.example("seek", stem + ".wav", stem + ".wma")
    actual = array.array("f", raw)[::2]
    ref = array.array(
        "f",
        rig.ff(
            "-i", stem + ".wav", "-af", "asetpts=N/SR/TB", "-f", "f32le", "-"
        ),
    )
    return raw, actual, ref


def windows(rig):
    # Measured WMA1 alternate VLC layout. Each row specifies the full
    # frame size, full-frame noise flags, and exponent delta counts for
    # successively shorter transforms. Mix the sizes to disambiguate
    # packets which can be parsed under both layouts in isolation.
    for rate,full,noise,deltas in [
            (8000,512,0,[113,63,31]),(11025,512,2,[115,63,31]),
            (12000,512,2,[115,63,31]),(16000,512,4,[117,63,31]),
            (22050,1024,0,[126,101,63,31]),(24000,1024,2,[126,101,63,31]),
            (32000,1024,1,[126,101,63,31]),(44100,2048,0,[126,101,76,51,26]),
            (48000,2048,1,[126,101,76,51,26])]:
        stem=f"alternate-vlc-{rate}"
        stride=round(full*32000/rate)
        width=3 if full==2048 else 2
        fmt=pack("<HHIIHHHHH",0x160,1,rate,32000,stride,16,4,0,13)
        sequence, lead, flat = _window_sequence(rate, deltas)
        packets = _window_packets(sequence, width, (noise, deltas, lead, flat))
        frames = WindowFrames(fmt, full, sequence, width, packets)
        raw, actual, ref = _check_windows(rig, stem, frames)
        assert len(actual)==len(ref)==(len(sequence)-1)*full
        error=max(abs(a-b) for a,b in zip(actual,ref))
        print(stem,"peak error",error,"signal",max(ref))
        assert error<0.000001 and max(ref)>0.01
        for group in (1,2):
            name = f"{stem}-split-{group}"
            _check_split(rig, name, frames.split_wave(group), raw)
    rig.check_modes(stem+"-split-2.wma", "wma1-short-vlc",
                    "wma1-alternate-vlc", "wma1-compact-noise")


def _compact_lead(rate, shift):
    # Delay the first useful layout evidence past packet 16.
    lead = (
        255
        if rate == 16000 and shift == 1
        else 40
        if rate == 12000 and shift == 1
        else 2
    )
    return lead


def _compact_blocks(rate, flags, shift, width):
    lead = _compact_lead(rate, shift)
    size = f"{shift:0{width}b}"
    silent = (size + "0") * (1 << shift)
    packets = [size * 2 + silent] + [silent] * (lead - 1)
    sizes = [shift] * lead
    for i in range(65 if shift == 1 else 7):
        lsp = "".join(
            format((i * (2 * j + 1) + j * j) % (1 << w), f"0{w}b")
            for j, w in enumerate([3] + [4] * 7 + [3] * 2)
        )
        block = size + "10101000" + "1" + lsp + "000" * 8 + "011110"
        short = block + (size + "0") * ((1 << shift) - 1)
        sizes.extend([shift, 0 if i % 5 == 2 else shift])
        if i % 5 == 2:
            # Signal a full block next, then return to short windows.
            packets.extend(
                [
                    short[: -width - 1] + "0" * (width + 1),
                    size
                    + "10101000"
                    + "0" * flags
                    + lsp
                    + "000" * 8
                    + "011110",
                ]
            )
        else:
            packets.extend([short, silent])
    return packets, sizes


def flags(rig):
    # WMA1 LSP short blocks can omit the high-band flags and stop the
    # dither sequence early. Full-size blocks still use the normal grid.
    for rate,full,flags in [(11025,512,2),(12000,512,2),(16000,512,4),
                            (24000,1024,2),(32000,1024,1),(48000,2048,1)]:
        stride=round(full*16000/rate)
        width=3 if full==2048 else 2
        fmt=pack(
            "<HHIIHHHHH",0x160,1,rate,16000,stride,
            16,4,0,20 if width==3 else 12
        )
        for shift in range(1,full.bit_length()-7):
            stem=f"compact-noise-{rate}-{shift}"
            packets, sizes = _compact_blocks(rate, flags, shift, width)
            frames = WindowFrames(fmt, full, sizes, width, packets)
            raw, actual, ref = _check_windows(rig, stem, frames)
            assert len(actual)==len(ref)==(len(packets)-1)*full
            error=max(abs(a-b) for a,b in zip(actual,ref))
            print(stem,"peak error",error,"signal",max(ref))
            assert max(ref)>0.00001 and error<0.000002
            _check_split(rig, stem + "-split-1", frames.split_wave(1), raw)
    rig.check_modes(stem+"-split-1.wma", "wma1-short-lsp", "wma1-compact-noise")
    _check_normalization(rig)


def _check_normalization(rig):
    # Exercise WMA1 normalization with a selected noise band at 75% of Nyquist.
    wave=bytearray((rig.root/"audio-v1-48000-1.wav").read_bytes())
    start=wave.index(b"data")+8
    stride=int.from_bytes(wave[32:34],"little")
    packet="10101000"+"1"+"1011010"+"01010"+"0"*24+"011110"
    wave[start + 2 * stride : start + 3 * stride] = int(
        packet.ljust(stride * 8, "0"), 2
    ).to_bytes(stride, "big")
    (rig.root/"wma1-band.wav").write_bytes(wave)
    expected=array.array("f",rig.ff("-i","wma1-band.wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","wma1-band.wav"))
    assert len(actual)==2*len(expected)
    assert max(abs(x-y) for x,y in zip(actual[::2],expected))<0.00002
    # A nonzero high-band gain distinguishes the exact 60% cutoff
    # from other cutoffs that use the same number of flags.
    wave=bytearray((rig.root/"audio-v1-32000-1-24.wav").read_bytes())
    start=wave.index(b"data")+8
    stride=int.from_bytes(wave[32:34],"little")
    packet="10101000"+"10"+"1011010"+"01010"+"0"*24+"011110110"
    wave[start + 2 * stride : start + 3 * stride] = int(
        packet.ljust(stride * 8, "0"), 2
    ).to_bytes(stride, "big")
    (rig.root/"wma1-band32.wav").write_bytes(wave)
    expected=array.array("f",rig.ff("-i","wma1-band32.wav","-f","f32le","-"))
    actual=array.array("f",rig.example("pcm","wma1-band32.wav"))
    assert len(actual)==2*len(expected)
    assert max(abs(x-y) for x,y in zip(actual[::2],expected))<0.00002


def _basic_windows(rig, stem, wave, samples):
    expected, actual = samples
    # No private header means fixed LSP windows without a reservoir.
    for length in (16, 18):
        basic = (
            wave[: 20 + length]
            + wave[20 + int.from_bytes(wave[16:20], "little") :]
        )
        basic[16:20] = length.to_bytes(4, "little")
        if length == 18:
            basic[36:38] = bytes(2)
        basic[4:8] = (len(basic) - 8).to_bytes(4, "little")
        name = f"{stem}-{length}"
        (rig.root / (name + ".wav")).write_bytes(basic)
        rig.ff("-i", name + ".wav", "-c", "copy", name + ".wma")
        for ext in (".wav", ".wma"):
            pcm = array.array("f", rig.ff("-i", name + ext, "-f", "f32le", "-"))
            assert (
                pcm == expected
                and rig.example("pcm", name + ext) == actual.tobytes()
            ), name
        rig.example("seek", name + ".wav", name + ".wma")


def _short_frames(stride):
    # The short-block LSP curve uses the full-frame frequency grid.
    # Alternate new envelopes with reuse through the smallest windows.
    sequence = [0, 1, 2, 3, 4, 1, 0] * 4
    sizes = [s for s in sequence for _ in range(1 << s)] + [0]
    frames = bytearray()
    pos = 0
    for shift in sequence:
        packet = "000000" if pos == 0 else ""
        for sub in range(1 << shift):
            packet += f"{sizes[pos + 1]:03b}" + "10110000"
            if shift:
                packet += "1" if sub == 0 else "0"
            if sub == 0:
                packet += _repeated_indices(pos)
            packet += "000" * 32 + "011110"
            pos += 1
        frames += int(packet.ljust(8 * stride, "0"), 2).to_bytes(stride, "big")
    return frames


def _compare_pairs(rig, stem, wave, tolerance):
    mux_wma(rig, stem, wave)
    expected = array.array("f", rig.ff("-i", stem + ".wav", "-f", "f32le", "-"))
    actual = array.array("f", rig.example("pcm", stem + ".wma"))
    assert len(actual) == 2 * len(expected) and max(expected) > 0.00001
    error = max(abs(x - y) for x, y in zip(actual[::2], expected))
    assert error < tolerance, stem
    rig.example("seek", stem + ".wav", stem + ".wma")
    return expected, actual


def _short_pairs(rig, stem, wave, version):
    stride = int.from_bytes(wave[32:34], "little")
    wave[40 if version == 1 else 42] = 20
    replace_frames(wave, _short_frames(stride))
    stem += "-short"
    expected, actual = _compare_pairs(rig, stem, wave, 0.000002)
    # Flags 12 and 20 both reach the 128-sample minimum at
    # this bitrate. Check the whole hierarchy against FFmpeg.
    wave[40 if version == 1 else 42] = 12
    name = stem + "-12.wav"
    (rig.root / name).write_bytes(wave)
    assert rig.ff("-i", name, "-f", "f32le", "-") == expected.tobytes()
    assert rig.example("pcm", name) == actual.tobytes()
    rig.example("seek", name)


def _pair_frames(rate, stride):
    frames = bytearray()
    for i in range(40):
        indices = spectral_indices(i)
        noise = (
            ("1000" + "0101111" if i % 2 else "0000") if rate == 16000 else ""
        )
        packet = "10111100" + noise + indices + "000" * 120 + "011110"
        frames += int(packet.ljust(8 * stride, "0"), 2).to_bytes(stride, "big")
    return frames


def pairs(rig):
    # Line spectral pairs. Feed all ten indices, varying the envelope
    # independently of the coefficients. Also select a noise band at 16 kHz.
    for version in (1,2):
        for rate in (16000,44100):
            stem = f"lsp-{version}-{rate}"
            rig.ff(
                "-f", "lavfi", "-i", f"anullsrc=r={rate}:cl=mono:d=0.3",
                "-c:a", f"wmav{version}", "-b:a", "128k", stem + "-base.wav",
            )
            wave = bytearray((rig.root / (stem + "-base.wav")).read_bytes())
            stride = int.from_bytes(wave[32:34], "little")
            wave[40 if version == 1 else 42] = 0
            replace_frames(wave, _pair_frames(rate, stride))
            samples = _compare_pairs(rig, stem, wave, 0.00002)
            _basic_windows(rig, stem, wave, samples)
            if rate == 44100:
                _short_pairs(rig, stem, wave, version)
    print("WMA1 and WMA2 line spectral pairs and indexed seeks OK")

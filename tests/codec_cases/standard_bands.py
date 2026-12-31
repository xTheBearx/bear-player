"""WMA Standard coding bands, transitions, dither and payloads."""

import array
import math

from .standard_payload import payload as payload
from .wma_wave import mux_wma, replace_frames


def _band_frames(n, shift, stride):
    frames = bytearray()
    size = format(shift, "03b" if shift == 4 else "02b")
    for i in range(8):
        packet = size * 2 if i == 0 else ""
        for block in range(1 << shift):
            packet += size + "1" + "0111011"
            # At 128 samples three adjacent band boundaries coincide.
            packet += (
                ("1" + "01010" + "1010" + "0" * (20 if n == 128 else 23))
                if block == 0
                else "0"
            )
            packet += "000" * 6 + "011110"
        frames += int(packet.ljust(8 * stride, "0"), 2).to_bytes(stride, "big")
    return frames


def _band_period(n):
    edge = {1024: 5, 512: 2, 256: 1, 128: 1}[n]

    def sample(t):
        phase = math.pi * (t + 0.5) / n
        value = sum(
            (10 ** (-1 / 16) if j < edge else 1)
            * math.cos((phase + math.pi / 2) * (j + 3.5))
            for j in range(6)
        )
        return value * math.sin(phase / 2) * 1000 * math.sqrt(2 / n) / 32768

    return [sample(i) + sample(i + n) for i in range(n)]


def band(rig):
    # WMA1 uses single-bin band boundaries. Check the first boundary
    # directly using the cosine sum, independent of the FFT implementation.
    for shift in (1, 2, 3, 4):
        n = 2048 >> shift
        stem = f"v1-vlc-{n}"
        wave = bytearray((rig.root / "lsp-1-44100-base.wav").read_bytes())
        stride = int.from_bytes(wave[32:34], "little")
        wave[40] = 13 if shift == 4 else 5
        replace_frames(wave, _band_frames(n, shift, stride))
        mux_wma(rig, stem, wave)
        pcm = array.array("f", rig.example("pcm", stem + ".wav"))
        assert len(pcm) == 7 * 2048 * 2 and pcm.tobytes() == rig.example(
            "pcm", stem + ".wma"
        )
        period = _band_period(n)
        assert (
            max(
                abs(x - period[(i - 1024 + n // 2) % n])
                for i, x in enumerate(pcm[::2][: 6 * 2048])
            )
            < 1e-7
        )
        rig.example("seek", stem + ".wav", stem + ".wma")
    print("WMA1 variable VLC blocks and direct IMDCT comparison OK")


def _transition_frames(sizes, stride):
    frames = bytearray()
    indices = ["01" if n == 1024 else "10" for n in sizes]
    split_frames = []
    for i in range(132):
        packet = indices[-1] + indices[0] if i == 0 else ""
        for j in range(3):
            packet += indices[(j + 1) % 3] + "10111011"
            packet += ("1010101010" + "0" * 23) if j == 0 and i == 0 else "0"
            packet += "000" * 6 + "011110"
        split_frames.append((indices[-1] + indices[0] if i else "") + packet)
        frames += int(packet.ljust(8 * stride, "0"), 2).to_bytes(stride, "big")
    return frames, split_frames


def _period(sizes):
    period = [0.0] * 2048
    for j, n in enumerate(sizes):
        edge = (5 if sizes[0] == 1024 else 2) * n / sizes[0]
        center = 1024 + sum(sizes[:j]) + n // 2
        for t in range(-n, n):
            width = min(n, sizes[j - 1 if t < 0 else (j + 1) % 3])
            ramp = max(
                0.0, min(1.0, (n + width - abs(2 * t + 1)) / (2 * width))
            )
            phase = math.pi * (1.5 + (t + 0.5) / n)
            value = sum(
                (10 ** (-1 / 16) if k < edge else 1)
                * math.cos(phase * (k + 3.5))
                for k in range(6)
            )
            period[(center + t) % 2048] += (
                value
                * math.sin(math.pi * ramp / 2)
                * 1000
                * math.sqrt(2 / n)
                / 32768
            )
    return period


def _check_seams(rig, stem, pcm, frames):
    wave, split_frames = frames
    stride = int.from_bytes(wave[32:34], "little")
    # Split inside each of the three size indices, the gain, the
    # first exponent and the coefficient payload. Checkpoint 128
    # must still use the envelope from the very first packet.
    wave[40] = 7
    for prefix in (1, 3, 5, 13, 18, 52):
        carry = 8 * stride - 22 - prefix
        output = bytearray()
        tail = "0" * carry
        for i, frame in enumerate(split_frames + ["0" * prefix]):
            packet = f"{i % 16:04b}0001{carry:014b}" + tail + frame[:prefix]
            output += int(packet, 2).to_bytes(stride, "big")
            tail = frame[prefix:].ljust(carry, "0")
        replace_frames(wave, output, pad=True)
        name = f"{stem}-split-{prefix}"
        mux_wma(rig, name, wave)
        assert (
            pcm.tobytes()
            == rig.example("pcm", name + ".wav")
            == rig.example("pcm", name + ".wma")
        )
        rig.example("seek", name + ".wav", name + ".wma")


def transitions(rig):
    # Change size twice within a packet, reusing the first envelope across
    # both transitions. The first band covers 5/1024 or 2/512 of the grid.
    for sizes in ((1024, 512, 512), (512, 1024, 512)):
        stem = f"v1-transition-{sizes[0]}"
        wave = bytearray((rig.root / "lsp-1-44100-base.wav").read_bytes())
        stride = int.from_bytes(wave[32:34], "little")
        wave[40] = 5
        frames, split_frames = _transition_frames(sizes, stride)
        replace_frames(wave, frames)
        mux_wma(rig, stem, wave)
        period = _period(sizes)
        pcm = array.array("f", rig.example("pcm", stem + ".wav"))
        assert len(pcm) == 131 * 2048 * 2 and pcm.tobytes() == rig.example(
            "pcm", stem + ".wma"
        )
        assert (
            max(
                abs(x - period[i % 2048])
                for i, x in enumerate(pcm[::2][:-2048])
            )
            < 1e-7
        )
        rig.example("seek", stem + ".wav", stem + ".wma")
        _check_seams(rig, stem, pcm, (wave, split_frames))
    print("WMA1 mixed windows across split packets and checkpoint seeks OK")


def _check_dither(pcm, n):
    seed = 1
    spectrum = []
    for j in range(n):
        seed = (314159 * seed + 1) % 2**32
        value = -(seed if seed < 2**31 else seed - 2**32) * math.sqrt(3) / 2**31
        gain = 100 if n // 2 <= j < round(n * 0.55) else 0.02 * 10 ** (41 / 20)
        spectrum.append(value * gain * math.sqrt(2 / n) / 32768)
    for t in range(2 * n):
        phase = math.pi * (t + 0.5) / n
        expected = math.sin(phase / 2) * sum(
            v * math.cos((phase + math.pi / 2) * (j + 0.5))
            for j, v in enumerate(spectrum)
        )
        assert abs(pcm[512 - n + 2 * t] - expected) < 1e-8, (
            n,
            t,
            pcm[512 - n + 2 * t],
            expected,
        )


def _dither_frames(shift, stride):
    size = f"{shift:02b}"
    silence = (size + "0") * (1 << shift)
    # 22 bands, flags at 4, 4.4, 5.3 and 6.4 kHz.
    active = (
        size
        + "10101000"
        + "1000"
        + "0111011"
        + "1"
        + "01010"
        + "0" * 21
        + "011110"
    )
    packet = active + (size + "0") * ((1 << shift) - 1)
    frames = [size * 2 + silence, silence, packet, silence, silence]
    return b"".join(
        int(p.ljust(stride * 8, "0"), 2).to_bytes(stride, "big")
        for p in frames
    )


def dither(rig):
    # Isolate one WMA1 short transform between silent blocks. Compare
    # dither and a replaced band against a direct cosine sum, including
    # the three omitted coefficients and the high-frequency tail.
    for shift in (1, 2):
        n = 512 >> shift
        stem = f"noise-v1-{n}"
        wave = bytearray((rig.root / "audio-v1-16000-1.wav").read_bytes())
        stride = int.from_bytes(wave[32:34], "little")
        wave[40] = 5
        frames = _dither_frames(shift, stride)
        replace_frames(wave, frames)
        mux_wma(rig, stem, wave)
        pcm = array.array("f", rig.example("pcm", stem + ".wav"))
        assert len(pcm) == 4096 and pcm.tobytes() == rig.example(
            "pcm", stem + ".wma"
        )
        _check_dither(pcm, n)
        rig.example("seek", stem + ".wav", stem + ".wma")
    print("WMA1 short-block noise and direct IMDCT comparison OK")


def _cutoff_frames(stride, kbps, bands, flags):
    short, count = flags
    frames = bytearray()
    for i in range(12):
        header = "1" + f"{40 + i:07b}" + str(i % 2) * count
        if i % 2:
            header += f"{54 + i:07b}" + "0011" * (count - 1)
        envelope = "01010" + "0" * short + "1010" + "0" * (bands - 2 - short)
        packet = header + ("1" if short else "") + envelope
        if short:
            packet = (
                ("0101" if i == 0 else "")
                + "01001"
                + packet
                + "0" * (25 - bands)
            )
        else:
            frames += bytes(stride)
        packet += "000" * 12 + ("111101" if short and kbps == 16 else "011110")
        frames += int(packet.ljust(8 * stride, "0"), 2).to_bytes(stride, "big")
    return frames


def _check_cutoff(rig, stem, n):
    rig.ff(
        "-i", stem + ".wav", "-c", "copy", "-packet_size", "512", stem + ".wma"
    )
    ref = array.array(
        "f", rig.ff("-i", stem + "-fixed.wav", "-f", "f32le", "-")
    )
    # Two discarded packets and the half-window centering offset.
    expected = ref[3 * n // 2 :] + array.array("f", [0]) * (n // 2)
    actual = array.array("f", rig.example("pcm", stem + ".wav"))
    assert actual.tobytes() == rig.example("pcm", stem + ".wma")
    assert len(actual) == 2 * len(expected) and max(expected) > 0.005
    assert max(abs(x - y) for x, y in zip(actual[::2], expected)) < 1e-7, stem
    rig.example("seek", stem + ".wav", stem + ".wma")


def cutoff(rig):
    # Match the transform length and noise cutoff at two different rates.
    # Step the envelope at 100 Hz in the control and 200 Hz in the short
    # block so both change at the same bin. Alternate no substitution and
    # complete substitution with equal gains (0011 encodes a zero delta).
    for rate, n, kbps, bands, control_flags, short_flags in [
        (16000, 512, 16, 22, 4, 3),
        (24000, 1024, 128, 23, 2, 1),
    ]:
        stem = f"legacy-noise-{rate * 2}"
        rig.ff(
            "-f", "lavfi", "-i", f"anullsrc=r={rate}:cl=mono:d=0.3",
            "-c:a", "wmav1", "-b:a", "128k", stem + "-base.wav",
        )
        wave = bytearray((rig.root / (stem + "-base.wav")).read_bytes())
        stride = kbps * 125 * n // rate
        wave[28:32] = (kbps * 125).to_bytes(4, "little")
        wave[32:34] = stride.to_bytes(2, "little")
        for short in (False, True):
            flags = short_flags if short else control_flags
            frames = _cutoff_frames(stride, kbps, bands, (short, flags))
            wave[24:28] = (rate << short).to_bytes(4, "little")
            wave[40] = (13 if kbps == 16 else 5) if short else 1
            replace_frames(wave, frames)
            name = stem + (".wav" if short else "-fixed.wav")
            (rig.root / name).write_bytes(wave)
        _check_cutoff(rig, stem, n)
    print("WMA1 short-window VLC and noise against fixed-window PCM OK")


def _full_windows(wave):
    start = wave.index(b"data") + 8
    length = int.from_bytes(wave[start - 4 : start], "little")
    stride = int.from_bytes(wave[32:34], "little")
    assert wave[40] == 1 and length % stride == 0
    wave[40] = 5
    wave[32:34] = (stride + 1).to_bytes(2, "little")
    frames = bytearray()
    # Two bits each for previous, current and next in the first
    # packet. Only the next size is needed in following packets.
    for i in range(start, start + length, stride):
        body = int.from_bytes(wave[i : i + stride], "big")
        frames += (body << (2 if i == start else 6)).to_bytes(stride + 1, "big")
    replace_frames(wave, frames, pad=True)


def fixed(rig):
    # Preserve real encoder VLC payloads under variable window headers.
    # Compare against decoding the original fixed-window streams, since
    # the reference decoder disagrees on variable WMA1 band layouts.
    for rate in (8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000):
        stem = f"legacy-vlc-{rate}"
        source = stem + "-fixed.wav"
        rig.ff(
            "-f", "lavfi", "-i", f"anoisesrc=seed=31:r={rate}:d=0.6:a=0.2",
            "-c:a", "wmav1", "-b:a", "128k", source,
        )
        wave = bytearray((rig.root / source).read_bytes())
        _full_windows(wave)
        mux_wma(rig, stem, wave)
        expected = array.array("f", rig.ff("-i", source, "-f", "f32le", "-"))
        actual = array.array("f", rig.example("pcm", stem + ".wma"))
        assert len(actual) == 2 * len(expected) and max(expected) > 0.01
        error = max(abs(x - y) for x, y in zip(actual[::2], expected))
        assert error < 0.00002, stem
        assert (
            actual.tobytes()
            == rig.example("pcm", stem + ".wav")
            == rig.example("pcm", source)
        )
        rig.example("seek", stem + ".wav", stem + ".wma")
    print("WMA1 encoder VLC payloads in full-size variable windows OK")

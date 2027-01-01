"""Packed ASF audio, WMA Standard windows and low bit rates."""

import array
import math
import subprocess as sp

from .wma_wave import mux_wma, peak_error, spectral_frames


def _packed_audio(rig):
    # Force both fragmented and multi-object ASF packets.
    for codec in ("pcm_s16le", "pcm_mulaw", "mp2", "mp3", "ac3"):
        name = f"audio-{codec}.asf"
        rig.ff(
            "-f", "lavfi", "-i",
            "sine=frequency=901:duration=2:sample_rate=48000",
            "-ac", "2", "-c:a", codec, "-packet_size", "512", name,
        )
        actual = array.array("f", rig.example("pcm", name))
        ref = array.array("f", rig.ff("-i", name, "-f", "f32le", "-"))
        assert len(actual) == len(ref) > 180000, (name, len(actual), len(ref))
        rms = math.sqrt(
            sum((a - b) ** 2 for a, b in zip(actual, ref)) / len(ref)
        )
        assert rms < 0.0001, (name, rms)
        rig.example("seek", name)
    print("ASF fragmented and packed audio, PCM comparison and seek OK")


def _wma_cases():
    # Fixed-size WMA Standard frames. Cross multiple indexed read windows
    # with two distinct channels, fragmented payloads and mono noise.
    fixed = [
        (1, 8000, 1), (1, 22050, 2), (1, 44100, 2), (2, 22050, 1),
        (1, 11025, 1), (1, 12000, 2), (1, 16000, 1),
        (1, 24000, 2), (1, 32000, 2), (1, 48000, 1),
        (2, 11025, 2), (2, 12000, 1), (2, 16000, 2), (2, 24000, 1),
        (2, 32000, 2), (2, 44100, 2), (2, 48000, 1), (2, 48000, 2),
    ]
    low = [
        (1, r, c, k)
        for r in (8000, 11025, 12000, 16000, 22050, 24000, 44100, 48000)
        for c in (1, 2)
        for k in (24, 28)
    ] + [(1, 22050, 2, 32), (1, 24000, 2, 40)]
    low.extend(
        (1, 32000, c, k)
        for c in (1, 2)
        for k in (24, 28, 32, 38, 39, 40, 48, 51, 52, 56)
    )
    low.extend(
        (2, r, c, k)
        for r in (8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000)
        for c in (1, 2)
        for k in (24, 28)
    )
    return [(v, r, c, 128) for v, r, c in fixed] + low


def _fixed_windows(rig):
    for version, rate, ch, k in _wma_cases():
        name = f"audio-v{version}-{rate}-{ch}" + (f"-{k}" if k != 128 else "")
        source = (
            f"anoisesrc=seed=53:r={rate}:d=1.1:a=0.2"
            if ch == 1
            else (
                "aevalsrc=0.1*sin(2*PI*410*t)|"
                f"0.12*sin(2*PI*620*t):s={rate}:d=1.1"
            )
        )
        rig.ff(
            "-f", "lavfi", "-i", source, "-c:a", f"wmav{version}",
            "-b:a", f"{k}k", name + ".wav",
        )
        rig.ff(
            "-i", name + ".wav", "-c", "copy",
            "-packet_size", "512", name + ".wma",
        )
        actual = array.array("f", rig.example("pcm", name + ".wma"))
        ref = array.array("f", rig.ff("-i", name + ".wma", "-f", "f32le", "-"))
        assert len(actual) == 2 * len(ref) // ch and len(ref) > rate // 2
        assert peak_error(actual, ref, ch) < 0.00002, name
        assert actual.tobytes() == rig.example("pcm", name + ".wav")
        rig.example("seek", name + ".wav", name + ".wma")
    print("WMA Standard v1/v2 PCM, ASF fragments and indexed seeking OK")


def _reference_pcm(rig):
    # Repeatable test for externally supplied reference PCM exports.
    for version in (1, 2):
        encoded = f"audio-v{version}-44100-2.wma"
        reference = f"reference-v{version}.wav"
        rig.ff("-i", encoded, "-c:a", "pcm_s16le", reference)
        rig.example("compare_pcm", encoded, reference)
        data = bytearray((rig.root / reference).read_bytes())
        data[data.index(b"data") + 8 + 12345 * 4 + 1] ^= 32
        (rig.root / reference).write_bytes(data)
        exe = rig.binary("compare_pcm")
        mismatch = sp.run(
            [exe, rig.root / encoded, rig.root / reference], capture_output=True
        )
        assert (
            mismatch.returncode and b"frame 12345, channel 1" in mismatch.stderr
        )
    print("PCM reference comparison and mismatch location OK")


def audio(rig):
    _packed_audio(rig)
    _fixed_windows(rig)
    _reference_pcm(rig)


def _speech_wave(wave, case):
    rate, kbps, ch, bands = case
    start = wave.index(b"data") + 8
    n = 512 if rate <= 16000 else 1024 if rate <= 32000 else 2048
    stride = kbps * 125 * n // rate
    wave[22] = ch
    wave[28:32] = (kbps * 125).to_bytes(4, "little")
    wave[32:34] = stride.to_bytes(2, "little")
    wave[40] = 0
    frames = spectral_frames(rate, ch, bands, stride)
    wave[start:] = frames
    wave[4:8] = (len(wave) - 8).to_bytes(4, "little")
    wave[start - 4 : start] = len(frames).to_bytes(4, "little")
    return n


def spectral(rig):
    # WMA1 below the test encoder's 24 kb/s floor. Use explicit LSP
    # indices, one active noise band and five run/level coefficients.
    for rate,kbps,ch,bands in [
        (8000,8,1,0),(8000,10,2,4),(8000,11,2,3),(8000,12,2,3),(8000,13,2,0),
        (11025,8,1,2),(12000,8,1,4),(12000,10,1,2),(16000,8,1,7),
        (16000,9,1,4),(16000,16,2,7),(16000,17,2,4),(22050,12,1,3),
        (22050,16,1,2),(24000,14,1,4),(24000,15,1,3),(24000,20,1,2),
        (32000,8,1,3),(32000,20,1,2),(44100,8,1,4),(48000,8,1,2),
        (48000,28,1,2),(48000,29,1,2)]:
        name = f"speech-rate-{rate}-{kbps}-{ch}"
        template = rig.root / f"audio-v1-{rate}-1-24.wav"
        wave = bytearray(template.read_bytes())
        n = _speech_wave(wave, (rate, kbps, ch, bands))
        mux_wma(rig, name, wave)
        ref = array.array("f", rig.ff("-i", name + ".wav", "-f", "f32le", "-"))
        samples = array.array("f", rig.example("pcm", name + ".wma"))
        assert len(samples) == 18 * n and len(ref) == 9 * n * ch
        assert max(ref) > 0.001 and peak_error(samples, ref, ch) < 0.00002, name
        rig.example("seek", name + ".wav", name + ".wma")
    print("WMA1 low-rate noise boundaries and indexed seek OK")

"""Compare encoder coefficients under fixed and variable WMA1 windows."""

import array
from dataclasses import dataclass
from pathlib import Path

from .wma_wave import replace_frames


@dataclass(frozen=True)
class Window:
    rate: int
    n: int
    shift: int
    bands: int
    target: int
    kbps: int
    stereo: bool

    def _widen_runs(self, codes, payload, gain):
        n, shift = self.n, self.shift
        mag_bits = 13 - sum(gain >= threshold for threshold in (15, 32, 40, 45))
        run_bits = n.bit_length() - 1
        pos = 0
        k = 3
        result = ""
        while k < n - n * 9 // 100:
            start = pos
            while payload[start:pos] not in codes:
                pos += 1
                if pos > len(payload):
                    raise ValueError("truncated WMA1 coefficient code")
            symbol = codes[payload[start:pos]]
            result += payload[start:pos]
            if symbol == 0:
                break
            if symbol == 1:
                result += payload[pos : pos + mag_bits] + "0" * shift
                pos += mag_bits
                run = payload[pos : pos + run_bits]
                k += int(run, 2)
                result += run
                pos += run_bits
            else:
                k += (symbol - 1) >> 8
            result += payload[pos]
            pos += 1
            k += 1
        return result

    def _envelope_end(self, body):
        bands = self.bands
        # Verify the encoder's flat VLC envelope before extending
        # it to the destination grid.
        end = 13 + bands - 1
        assert (
            body[0] == "1"
            and body[1:8] != "1111111"
            and body[13:end] == "0" * (bands - 1)
        )
        return end

    def packet(self, codes, raw, first):
        stereo = self.stereo
        target_bands = 23 if self.target == 22050 else 25
        body = format(int.from_bytes(raw, "big"), f"0{len(raw) * 8}b")
        end = self._envelope_end(body)
        size = format(self.shift, "01b" if self.kbps < 32 else "02b")
        silent = (1 << self.shift) - 1
        packet = (
            (size * 2 if first else "")
            + (size + ("000" if stereo else "0")) * silent
            + size
        )
        packet += (
            ("001" if stereo else "1")
            + body[1:8]
            + "1"
            + body[8:end]
            + "0" * (target_bands - self.bands)
        )
        if stereo:
            # Silent left channel still ends at the next byte boundary.
            packet += "0" * (-len(packet) % 8)
        return packet + self._widen_runs(
            codes, body[end:], 1 + int(body[1:8], 2)
        )

    def repack(self, wave, codes):
        start = wave.index(b"data") + 8
        length = int.from_bytes(wave[start - 4 : start], "little")
        stride = int.from_bytes(wave[32:34], "little")
        assert length % stride == 0
        fixed = bytearray()
        packets = []
        silent = (1 << self.shift) - 1
        for i in range(start, start + length, stride):
            raw = wave[i : i + stride]
            fixed += bytes(stride * silent) + raw
            packets.append(self.packet(codes, raw, i == start))
        return fixed, packets, stride

    def write_pair(self, rig, wave, codes):
        fixed, packets, stride = self.repack(wave, codes)
        stem = self.stem
        dest_stride = (max(map(len, packets)) + 7) // 8
        variable = b"".join(
            int(p.ljust(8 * dest_stride, "0"), 2).to_bytes(dest_stride, "big")
            for p in packets
        )
        for name, frames, hz, width, flags in [
            (stem + "-control.wav", fixed, self.rate, stride, 1),
            (stem + ".wav", variable, self.target, dest_stride, 5),
        ]:
            if self.stereo and flags == 5:
                wave[22:24] = (2).to_bytes(2, "little")
                wave[28:32] = (self.kbps * 250).to_bytes(4, "little")
            wave[24:28] = hz.to_bytes(4, "little")
            wave[32:34] = width.to_bytes(2, "little")
            wave[40] = flags
            replace_frames(wave, frames, pad=True)
            (rig.root / name).write_bytes(wave)

    @property
    def stem(self):
        return f"encoded-short-{self.n}-{self.kbps}-{1 + self.stereo}"

    def check(self, rig):
        stem, n, stereo = self.stem, self.n, self.stereo
        full = 1024 if self.target == 22050 else 2048
        rig.ff(
            "-i", stem + ".wav", "-c", "copy",
            "-packet_size", "512", stem + ".wma",
        )
        reference = array.array(
            "f", rig.ff("-i", stem + "-control.wav", "-f", "f32le", "-")
        )
        actual = array.array("f", rig.example("pcm", stem + ".wma"))
        assert actual.tobytes() == rig.example("pcm", stem + ".wav")
        # Account for two discarded frames and the centered short window.
        pad = (full - n) // 2
        expected = (
            reference[2 * (full - n) - pad :] + array.array("f", [0]) * pad
        )
        assert len(expected) * 2 == len(actual) and max(expected) > 0.01
        assert (
            max(abs(x - y) for x, y in zip(actual[int(stereo) :: 2], expected))
            < 0.00002
        )
        if stereo:
            assert not any(actual[::2])
        rig.example("seek", stem + ".wav", stem + ".wma")


def payload(rig):
    # Repack the fixed run/level payload without changing its coefficients.
    # Only escape positions need extra leading zeroes in a larger frame.
    entries = Path("src/vlc.txt").read_text().splitlines()[89].split()
    codes = {
        bin(int(key, 16))[3:]: int(value, 16)
        for key, value in (entry.split(":") for entry in entries)
    }
    # Compare short windows with independently decoded fixed transforms
    # of the same length. Each source packet follows silent transforms.
    for case in [
        Window(22050, 1024, 1, 23, 44100, 128, False),
        Window(8000, 512, 2, 18, 44100, 128, False),
        Window(8000, 512, 1, 18, 22050, 28, False),
        Window(8000, 512, 1, 18, 22050, 28, True),
    ]:
        # Below 32 kb/s flag 5 uses a one-bit window index. At 22.05 kHz
        # the full transform spans 1024 samples and has 23 exponent bands.
        source = case.stem + "-source.wav"
        rig.ff(
            "-f", "lavfi", "-i", f"anoisesrc=seed=97:r={case.rate}:d=1.2:a=0.2",
            "-c:a", "wmav1", "-b:a", f"{case.kbps}k", source,
        )
        wave = bytearray((rig.root / source).read_bytes())
        case.write_pair(rig, wave, codes)
        case.check(rig)
    print("WMA1 short-window encoder payload comparisons OK")

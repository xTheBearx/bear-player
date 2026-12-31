"""Verify bit-level boundaries used by the independent codec fixtures."""

import struct
import unittest

from codec_cases import asf, avc_vectors, reference, standard, standard_bands
from codec_cases import voice_modes
from codec_cases import lossless_impulses, professional_channels, voice
from codec_cases import reservoir, vc1, vc1_motion, vc1_transforms
from codec_cases.standard_payload import Window
from codec_cases.wma_wave import (
    WmaFormat,
    block_alignment,
    framed_packets,
    peak_error,
    replace_frames,
    spectral_frames,
    wave_bytes,
)


class WmaFixtures(unittest.TestCase):
    def test_speech_presets_set_the_wide_rate_and_mapping(self):
        for wide in (False, True):
            stem, fmt = voice_modes._postfilter_format(11, wide)
            rate = 16000 if wide else 8000
            self.assertEqual(int.from_bytes(fmt[4:8], "little"), rate)
            flags = int.from_bytes(fmt[36:40], "little")
            self.assertEqual(stem, f"post-{flags}")
            self.assertEqual(flags >> 12, int(wide))
            self.assertEqual(flags >> 7 & 15, 9)
            fixed = voice_modes._voice_format(flags, 7)
            self.assertEqual(fixed[40] >> 2 & 7, 7)
            self.assertEqual(fmt[40] >> 2 & 7, 0)
            self.assertEqual(len(voice._adaptive_cases(rate)), 20)
        self.assertEqual(
            voice._adaptive_cases(22050),
            [(17, False), (18, False), (19, False)]
        )

    def test_packet_size_fields_and_counter_wrap(self):
        fmt = WmaFormat(1, 4, tag=0x163, rate=8000).descriptor()
        stride = block_alignment(fmt)
        self.assertEqual(stride, 4)
        data = framed_packets(["101"] * 17, stride)
        self.assertEqual(len(data), 17 * 4)
        self.assertEqual(data[:4], data[-4:])
        self.assertEqual(data[60] >> 4, 15)
        # Six bits encode the total body length, including the size field.
        self.assertEqual(int.from_bytes(data[:4], "big"), (9 << 14) | (5 << 11))
        with self.assertRaises(AssertionError):
            framed_packets(["0" * 15], stride)

    def test_lossless_step_before_and_after_reset(self):
        for depth in (16, 24):
            for cross in (False, True):
                frames, samples = lossless_impulses._difference_frames(
                    depth, cross
                )
                self.assertEqual((len(frames), len(samples)), (19, 19 * 512))
                self.assertEqual(samples[511], -0.75)
                self.assertEqual(samples[1022], -0.75)
                self.assertEqual(samples[1023], 0.75)
                self.assertEqual(samples[1024], -0.75)
                self.assertEqual(samples[-1], 0.75)

    def test_shared_layout_switches_to_a_full_window_every_fifth_frame(self):
        for depth in range(1, 5):
            for frame in (3, 4, 19, 20):
                packet = professional_channels._shared_packet(frame, 2, depth)
                self.assertEqual(len(packet), 1024)
                self.assertEqual(packet[0] >> 4, frame % 16)
                # The layout follows a 20-bit header and a 14-bit size.
                window = int.from_bytes(packet[4:5], "big") >> 3 & 7
                self.assertEqual(window >> 1, 2 if frame % 5 == 4 else 3)
                if frame % 5 == 4 and depth == 3:
                    self.assertEqual(window, 4)

    def test_stereo_reservoir_preserves_the_120_bit_split(self):
        fmt = struct.pack(
            "<HHIIHHHHH", 0x160, 2, 44100, 16000, 743, 16, 4, 0, 1
        )
        source = bytes(range(255)) * 2 + bytes(range(233))
        for primed in (True, False):
            wave = bytearray(wave_bytes(fmt, source))
            reservoir._repack(wave, (1, 2, 13, primed))
            packets = wave[wave.index(b"data") + 8 :]
            self.assertEqual(len(packets), 2 * 746)
            self.assertEqual(packets[0], 2 if primed else 1)
            offset = int.from_bytes(packets[1:3], "big") >> 3
            self.assertEqual(offset, 5824 if primed else 5827)
            self.assertEqual(packets[746 - 15 : 746], source[:15])
            self.assertEqual(packets[746], 17)
            bits = int.from_bytes(packets[746:], "big") >> 123
            self.assertEqual(
                (bits & ((1 << 5824) - 1)).to_bytes(728, "big"), source[15:]
            )

    def test_wma1_escape_widens_only_the_run_field(self):
        window = Window(8000, 512, 2, 18, 44100, 128, False)
        codes = {"0": 0, "10": 1}
        # Gain 45 means nine magnitude bits, then a nine-bit run and sign.
        magnitude, run = "101011001", "000000110"
        payload = "10" + magnitude + run + "10"
        widened = window._widen_runs(codes, payload, 45)
        self.assertEqual(widened, "10" + magnitude + "00" + run + "10")
        with self.assertRaisesRegex(ValueError, "truncated"):
            window._widen_runs(codes, "1", 45)

    def test_riff_padding_does_not_count_as_a_sample(self):
        wave = bytearray(wave_bytes(bytes(22), b"old"))
        for pad in (True, False):
            replace_frames(wave, b"odd", pad=pad)
            marker = wave.index(b"data")
            size = int.from_bytes(wave[marker + 4 : marker + 8], "little")
            self.assertEqual(size, 3)
            self.assertEqual(wave[marker + 8 :], b"odd" + bytes(int(pad)))
            self.assertEqual(int.from_bytes(wave[4:8], "little"), len(wave) - 8)

    def test_split_packets_carry_tail_and_preserve_input_header(self):
        fmt = struct.pack("<HHIIHHHHH", 0x160, 1, 8000, 125, 8, 16, 4, 0, 13)
        frames = standard.WindowFrames(fmt, 512, [0, 1], 2, ["01101", "1010"])
        wave = frames.split_wave(2)
        self.assertEqual(wave[40], 15)
        self.assertEqual(fmt[20], 13)
        self.assertEqual(int.from_bytes(wave[32:34], "little"), 16)
        packets = wave[wave.index(b"data") + 8 :]
        self.assertEqual(len(packets), 32)
        self.assertEqual(packets[0], 2)
        self.assertEqual(packets[15] & 63, 0b011011)
        # Two header bytes and one terminator bit leave 111 carry bits.
        self.assertEqual(packets[16:19], bytes([17, 111, 0b01000000]))

    def test_fixed_and_low_rate_pcm_coverage(self):
        cases = asf._wma_cases()
        self.assertEqual(len(cases), 108)
        self.assertEqual(len(set(cases)), 108)
        for version in (1, 2):
            self.assertIn((version, 44100, 2, 128), cases)
        self.assertEqual(peak_error([1, 1, -1, -1], [1, -1], 1), 0)
        self.assertEqual(peak_error([1, 1, -1, 0], [1, -1], 1), 1)
        self.assertEqual(peak_error([1, 1], [1, -1], 2), 2)

    def test_rate_boundary_changes_end_code_only(self):
        low = spectral_frames(24000, 1, 2, 64)
        high = spectral_frames(32000, 1, 2, 64)
        self.assertEqual(len(low), 10 * 64)
        self.assertEqual(len(high), 10 * 64)
        for start in range(0, len(low), 64):
            a = f"{int.from_bytes(low[start : start + 64], 'big'):0512b}"
            b = f"{int.from_bytes(high[start : start + 64], 'big'):0512b}"
            self.assertEqual(a[:69], b[:69])
            self.assertEqual(a[69:75], "011110")
            self.assertEqual(b[69:75], "111101")
            self.assertEqual(int(a[75:] + b[75:], 2), 0)

    def test_late_window_change_and_first_audible_frame(self):
        counts = [126, 101, 76, 51, 26]
        sizes, lead, flat = standard._window_sequence(44100, counts)
        self.assertEqual((lead, flat), (514, 32))
        packets = standard._window_packets(sizes, 3, (0, counts, lead, flat))
        self.assertEqual(packets[0], "0" * 10)
        self.assertTrue(all(p == "0000" for p in packets[1:lead]))
        self.assertEqual(packets[lead][:11], "00010110001")
        self.assertEqual(packets[lead][11:16], "01010")
        self.assertEqual(packets[lead][16:142], "0" * 126)

    def test_partial_noise_frame_keeps_exact_length_after_rollover(self):
        wave = voice_modes._comfort_packet(2, (0xABCDEF12, 73, 4096, 321))
        self.assertEqual(int.from_bytes(wave[24:28], "little"), 16000)
        packets = wave[wave.index(b"data") + 8 :]
        self.assertEqual(len(packets), 135 * 60)
        for i in (0, 15, 16, 134):
            frame = packets[i * 60 : (i + 1) * 60]
            bits = f"{int.from_bytes(frame, 'big'):0480b}"
            self.assertEqual(int(bits[:4], 2), i % 16)
            self.assertEqual(bits[20:22], "11")
            self.assertEqual(int(bits[22:34], 2), 321)

    def test_both_transition_orders_have_exact_packet_lengths(self):
        for sizes in [(1024, 512, 512), (512, 1024, 512)]:
            frames, split = standard_bands._transition_frames(sizes, 64)
            self.assertEqual(len(split), 132)
            self.assertEqual(len(frames), 132 * 64)
            for i in (0, 1, 128, 131):
                bits = split[i][4:] if i else split[i]
                packet = frames[i * 64 : (i + 1) * 64]
                self.assertEqual(
                    int(bits.ljust(512, "0"), 2), int.from_bytes(packet, "big")
                )


class VideoFixtures(unittest.TestCase):
    def test_avc_field_sequence_marks_only_b_slices_nonreference(self):
        for idr, kind, header in [
            (True, 2, 101), (False, 1, 1), (False, 0, 65)
        ]:
            packet = avc_vectors._field_nal(idr, kind, "0" * 24)
            self.assertEqual(packet[:5], bytes([0, 0, 0, 1, header]))
            # Emulation prevention stays enabled for field payloads.
            self.assertEqual(packet[5:], bytes([0, 0, 3, 0, 128]))
        fields = avc_vectors.field_pairs(1, 0)
        codes = [part[0] for part in fields.split(bytes([0, 0, 0, 1]))[1:]]
        self.assertEqual(codes, [103, 104, 101, 65, 65, 65, 1, 1, 65, 65, 1, 1])

    def test_odd_chroma_edges_clip_without_crossing_frames(self):
        u = bytes([128, 128, 128, 255])
        v = bytes([128, 255, 128, 128])
        black = bytes([16]) * 9 + u + v
        white = bytes([235]) * 9 + bytes([128]) * 8
        expected = bytearray(27)
        expected[6] = expected[15] = 203
        expected[-1] = 255
        expected.extend(bytes([255]) * 27)
        self.assertEqual(reference.rgb420(black + white, 3, 3), expected)
        with self.assertRaises(AssertionError):
            reference.rgb420(black + white[:-1], 3, 3)

    def test_mpeg_rounding_limits_apply_to_each_frame(self):
        expected = bytes(57600 * 2)
        actual = bytearray(expected)
        actual[57600:58319] = bytes([8]) * 719
        actual[58319] = 7
        reference._compare_idct("mpeg", actual, expected)
        actual[58319] = 8
        with self.assertRaises(AssertionError):
            reference._compare_idct("mpeg", actual, expected)
        actual[58319] = 0
        actual[57600] = 9
        with self.assertRaises(AssertionError):
            reference._compare_idct("mpeg", actual, expected)


class VC1Fixtures(unittest.TestCase):
    def test_refresh_starts_escape_after_skipped_macroblocks(self):
        first = vc1_motion.intra_coefficients(1, "000111", True)
        later = vc1_motion.intra_coefficients(1, "000111", False)
        prefix = "1" + "0000011001"
        self.assertTrue(first.startswith(prefix + "000111"))
        self.assertEqual(first, prefix + "000111" + later[len(prefix) :])

    def test_hybrid_prediction_uses_strict_threshold_and_alternates_side(self):
        vectors = {(1, 0): (32, 0), (0, 1): (0, 0)}
        self.assertEqual(vc1._range_predictor(vectors, 1, 1, 1), ("", (0, 0)))
        vectors[1, 0] = (33, 0)
        self.assertEqual(vc1._range_predictor(vectors, 1, 1, 0), ("0", (0, 0)))
        self.assertEqual(vc1._range_predictor(vectors, 1, 1, 1), ("1", (33, 0)))

    def test_split_escape_width_occurs_on_first_coefficient_only(self):
        bits = vc1_transforms.split_coefficients(0, 2, 16, "10111")
        self.assertEqual(
            bits,
            "0000011001"
            + "10111"
            + "000000000101"
            + "0000011001"
            + "000001000101",
        )
        last = vc1_transforms.split_coefficients(15, 2, 16, "10111")
        self.assertEqual(
            last, "0000011001" + "001111100101" + "0000011001" + "000000100101"
        )

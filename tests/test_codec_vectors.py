"""Verify bit-level boundaries used by the independent codec fixtures."""

import unittest

from codec_cases import asf, reference, standard, standard_bands, voice_modes
from codec_cases.wma_wave import peak_error, spectral_frames


class WmaFixtures(unittest.TestCase):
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

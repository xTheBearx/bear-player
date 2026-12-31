"""Check late UDP joins without depending on socket or build timing."""

import struct
import unittest
from functools import partial
from unittest.mock import Mock, patch

import rtp_video


class RtpVideoTests(unittest.TestCase):
    def setUp(self):
        # Four fragments of an IDR followed by two predicted pictures.
        frames = [b"\x65" + bytes(1600), b"\x41\x01", b"\x41\x02"]
        stream = partial(rtp_video.packets, [b"\x67", b"\x68"], frames)
        sent = []
        stop = Mock()
        stop.wait.side_effect = [False, False, True]
        with patch.object(rtp_video.time, "sleep"):
            rtp_video.send_udp(stream, sent.append, stop)
        # Each parameter-set packet starts a new burst.
        starts = [i for i, v in enumerate(sent) if v[12] == 0x78]
        self.assertEqual(len(starts), 2)
        self.first, self.second = sent[: starts[1]], sent[starts[1] :]

    def test_listener_joining_on_last_frame_can_receive_next_burst(self):
        last = self.first[-1]
        self.assertEqual(last[12] & 31, 1)
        seq, stamp, source = struct.unpack_from(">HII", last, 2)
        following = struct.unpack_from(">HII", self.second[0], 2)
        self.assertEqual(following, ((seq + 1) % 65536, stamp + 3600, source))

    def test_both_bursts_include_loss_and_reordering(self):
        self.assertEqual(self.first[5][2:4], b"\x00\x00")
        self.assertEqual(self.first[6][2:4], b"\xff\xff")
        for burst in (self.first, self.second):
            seq = [int.from_bytes(v[2:4], "big") for v in burst]
            relative = [(n - seq[0]) % 65536 for n in seq]
            self.assertEqual(relative, [0, 1, 3, 4, 5, 7, 6, 8, 9])


if __name__ == "__main__":
    unittest.main()

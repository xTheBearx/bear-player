"""Serve H.264 on loopback over RTP/UDP or RTSP interleaved TCP."""

import base64
from functools import partial
import re
import socket
import struct
import threading
import time

FIRST_CLOCK = (65529, 0xFFFFFFF0)  # Sequence number and timestamp.
FRAME_TICKS = 3600  # 90 kHz at 25 frames per second.


def send_frame(packet, frame, index):
    if index == 1 or len(frame) <= 401:
        packet(frame, index + 1, True)
        return
    for pos in range(1, len(frame), 400):
        end = pos + 400 >= len(frame)
        flags = (128 if pos == 1 else 0) + (64 if end else 0)
        header = bytes([(frame[0] & 224) | 28, (frame[0] & 31) | flags])
        packet(header + frame[pos : pos + 400], index + 1, end)


def packets(sets, frames, send, udp_clock=None):
    seq, stamp = udp_clock or FIRST_CLOCK

    def packet(data, i, last):
        nonlocal seq
        send(
            struct.pack(
                ">BBHII",
                128,
                96 + 128 * last,
                seq & 65535,
                (stamp + FRAME_TICKS * i) & 0xFFFFFFFF,
                19,
            )
            + data
        )
        seq += 1

    if udp_clock is not None:
        params = b"".join(struct.pack(">H", len(s)) + s for s in sets)
        packet(b"\x78" + params, 0, False)
    # Lose an IDR fragment, then supply a complete new IDR.
    packet(bytes([124, 133]) + frames[0][1:32], 0, False)
    seq += 1
    packet(bytes([124, 69]) + frames[0][50:80], 0, True)
    for i, v in enumerate(frames):
        send_frame(packet, v, i)
        time.sleep(0.025)
    # Include the initial damaged picture when advancing the media clock.
    return seq & 65535, (stamp + FRAME_TICKS * (len(frames) + 1)) & 0xFFFFFFFF


def interleave(conn, channel, payload):
    conn.sendall(struct.pack(">BBH", 36, channel, len(payload)) + payload)


def check_rtsp(test, packets, params):
    with socket.socket() as server:
        server.bind(("127.0.0.1", 0))
        server.listen(1)
        server.settimeout(12)

        def rtsp():
            with server.accept()[0] as conn:
                conn.settimeout(10)
                for seq in range(1, 4):
                    request = b""
                    while not request.endswith(b"\r\n\r\n"):
                        data = conn.recv(2048)
                        assert data
                        request += data
                    sdp = (
                        (
                            "v=0\r\nm=video 0 RTP/AVP 96\r\n"
                            "a=rtpmap:96 H264/90000\r\n"
                            "a=fmtp:96 packetization-mode=1;"
                            f"sprop-parameter-sets={params}\r\n"
                            "a=control:video\r\n"
                        )
                        if seq == 1
                        else ""
                    )
                    headers = (
                        "Session: sample\r\n"
                        "Transport: RTP/AVP/TCP;interleaved=0-1\r\n"
                        if seq == 2
                        else ""
                    )
                    conn.sendall(
                        f"RTSP/1.0 200 OK\r\nCSeq: {seq}\r\n{headers}"
                        f"Content-Length: {len(sdp)}\r\n\r\n{sdp}".encode()
                    )
                packets(partial(interleave, conn, 0))

        thread = threading.Thread(target=rtsp, daemon=True)
        thread.start()
        test(f"rtsp://127.0.0.1:{server.getsockname()[1]}/video")
        thread.join()


def check_reports(send, stream, offset):
    for ch, src, stamp in [
        (5, 19, 3584),
        (7, 22, 260 - 160 * offset),
    ]:
        send(
            ch,
            struct.pack(
                ">BBHIIIIII", 128, 200, 6, src, 123,
                0, stamp, 0, 0,
            ),
        )
        assert stream.read(4) == bytes([36, ch, 0, 56])
        report = stream.read(56)
        assert report[:4] == bytes([129, 201, 0, 7])
        assert report[8:12] == struct.pack(">I", src)
        assert report[32:36] == bytes([129, 202, 0, 5])


def check_combined(test, packets, params):
    # Independent tracks, sender reports and audio 20 ms early or late.
    for offset in [1, -1]:
        with socket.socket() as server:
            server.bind(("127.0.0.1", 0))
            server.listen(1)
            server.settimeout(12)
            verified = threading.Event()

            def dual():
                with server.accept()[0] as conn:
                    conn.settimeout(10)
                    f = conn.makefile("rb")
                    for seq, verb in enumerate(
                        ["DESCRIBE", "SETUP", "SETUP", "PLAY"], 1
                    ):
                        first = f.readline()
                        assert first.startswith(verb.encode())
                        lines = []
                        while True:
                            line = f.readline()
                            assert line
                            if line == b"\r\n":
                                break
                            lines.append(line)
                        if seq > 2:
                            assert b"Session: both\r\n" in lines
                        sdp = ""
                        headers = ""
                        if seq == 1:
                            sdp = (
                                "v=0\r\nm=audio 0 RTP/AVP 97\r\n"
                                "a=rtpmap:97 L16/8000/1\r\na=control:audio\r\n"
                                "m=video 0 RTP/AVP 96\r\n"
                                "a=rtpmap:96 H264/90000\r\n"
                                "a=fmtp:96 packetization-mode=1;"
                                f"sprop-parameter-sets={params}\r\n"
                                "a=control:video\r\n"
                            )
                        elif seq < 4:
                            assert (
                                b"/video " if seq == 2 else b"/audio "
                            ) in first
                            channels = "4-5" if seq == 2 else "6-7"
                            headers = (
                                "Transport: RTP/AVP/TCP;"
                                f"interleaved={channels}\r\n"
                                "Session: both\r\n"
                            )
                        conn.sendall(
                            f"RTSP/1.0 200 OK\r\nCSeq: {seq}\r\n{headers}"
                            f"Content-Length: {len(sdp)}\r\n\r\n{sdp}".encode()
                        )

                    send = partial(interleave, conn)

                    check_reports(send, f, offset)

                    def combined(v):
                        send(4, v)
                        if v[1] & 128:
                            tick = struct.unpack(">I", v[4:8])[0]
                            if tick < 0xFFFFFFF0:
                                i = (tick + 16) // 3600 - 1
                                send(
                                    6,
                                    struct.pack(
                                        ">BBHII", 128, 97, i, 260 + i * 320, 22
                                    )
                                    + struct.pack(">h", 4096 * (i + 1)) * 320,
                                )

                    packets(combined)
                    if offset < 0:
                        send(
                            6,
                            struct.pack(">BBHII", 128, 97, 6, 260 + 6 * 320, 22)
                            + struct.pack(">h", 28672) * 320,
                        )
                    verified.set()

            thread = threading.Thread(target=dual, daemon=True)
            thread.start()
            test(f"rtsp://127.0.0.1:{server.getsockname()[1]}/combined", offset)
            thread.join()
            assert verified.is_set()


def send_udp(packets, write, stop):
    # A late listener may first receive a predicted frame. Restarting the
    # sequence would make the next parameter sets look like old packets.
    clock = FIRST_CLOCK
    while not stop.wait(0.2):
        # Swap two fragments of each complete IDR, across wrap on pass one.
        swap = (clock[0] + 6) & 65535
        held = None

        def send(v):
            nonlocal held
            if int.from_bytes(v[2:4], "big") == swap:
                held = v
                return
            write(v)
            if held is not None:
                write(held)
                held = None

        clock = packets(send, clock)


def check_udp(test, packets):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        probe.bind(("127.0.0.1", 0))
        dest = probe.getsockname()
    stop = threading.Event()

    def udp():
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            send_udp(packets, lambda v: sock.sendto(v, dest), stop)

    thread = threading.Thread(target=udp, daemon=True)
    thread.start()
    try:
        test(f"rtp://127.0.0.1:{dest[1]}?h264=96")
    finally:
        stop.set()
        thread.join()


def make_clip(root, run):
    run(
        "ffmpeg",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=160x120:d=0.24:r=25",
        "-c:v",
        "libx264",
        "-bf",
        "0",
        "-g",
        "25",
        "-f",
        "h264",
        "video.h264",
    )
    file = root / "video.h264"
    units = [v for v in re.split(b"\x00\x00\x00?\x01", file.read_bytes()) if v]
    sets = [v for v in units if v[0] & 31 in [7, 8]]
    frames = [v for v in units if v[0] & 31 in [1, 5]]
    assert len(frames) == 6 and len(sets) == 2
    return file, sets, frames


def check(root, run, env, player):
    file, sets, frames = make_clip(root, run)
    params = ",".join(base64.b64encode(v).decode() for v in sets)

    def test(url, dual=False):
        settings = dict(env, BEAR_RTP=url, BEAR_EXPECT=str(file))
        settings["BEAR_DUAL"] = str(int(dual))
        player("video_rtp", settings, 35)

    stream = partial(packets, sets, frames)
    check_rtsp(test, stream, params)
    check_combined(test, stream, params)
    check_udp(test, stream)

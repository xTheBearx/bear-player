"""Serve H.264 over RTP/UDP and RTSP interleaved TCP on the loopback interface."""

import base64
from functools import partial
import re
import socket
import struct
import subprocess
import threading
import time


def packets(sets, frames, send, inband):
    seq = 65529

    def packet(data, i, last):
        nonlocal seq
        send(
            struct.pack(
                ">BBHII",
                128,
                96 + 128 * last,
                seq & 65535,
                (0xFFFFFFF0 + 3600 * i) & 0xFFFFFFFF,
                19,
            )
            + data
        )
        seq += 1

    if inband:
        packet(b"\x78" + b"".join(struct.pack(">H", len(s)) + s for s in sets), 0, False)
    # Lose an IDR fragment, then supply a complete new IDR.
    packet(bytes([124, 133]) + frames[0][1:32], 0, False)
    seq += 1
    packet(bytes([124, 69]) + frames[0][50:80], 0, True)
    for i, v in enumerate(frames):
        if i == 1:
            packet(v, i + 1, True)
        else:
            for p in range(1, len(v), 400):
                end = p + 400 >= len(v)
                flags = (128 if p == 1 else 0) + (64 if end else 0)
                if flags == 192:
                    packet(v, i + 1, True)
                else:
                    packet(
                        bytes([(v[0] & 224) | 28, (v[0] & 31) | flags]) + v[p : p + 400], i + 1, end
                    )
        time.sleep(0.025)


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
                            "v=0\r\nm=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\n"
                            "a=fmtp:96 packetization-mode=1;"
                            f"sprop-parameter-sets={params}\r\na=control:video\r\n"
                        )
                        if seq == 1
                        else ""
                    )
                    headers = (
                        "Session: sample\r\nTransport: RTP/AVP/TCP;interleaved=0-1\r\n"
                        if seq == 2
                        else ""
                    )
                    conn.sendall(
                        f"RTSP/1.0 200 OK\r\nCSeq: {seq}\r\n{headers}"
                        f"Content-Length: {len(sdp)}\r\n\r\n{sdp}".encode()
                    )
                packets(lambda v: conn.sendall(b"$\0" + struct.pack(">H", len(v)) + v), False)

        thread = threading.Thread(target=rtsp, daemon=True)
        thread.start()
        test(f"rtsp://127.0.0.1:{server.getsockname()[1]}/video")
        thread.join()


def check_combined(test, packets, params):
    # Two tracks, independent timestamps, sender reports and audio 20 ms early or late.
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
                    for seq, verb in enumerate(["DESCRIBE", "SETUP", "SETUP", "PLAY"], 1):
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
                                "m=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\n"
                                "a=fmtp:96 packetization-mode=1;"
                                f"sprop-parameter-sets={params}\r\na=control:video\r\n"
                            )
                        elif seq < 4:
                            assert (b"/video " if seq == 2 else b"/audio ") in first
                            channels = "4-5" if seq == 2 else "6-7"
                            headers = (
                                f"Transport: RTP/AVP/TCP;interleaved={channels}\r\n"
                                "Session: both\r\n"
                            )
                        conn.sendall(
                            f"RTSP/1.0 200 OK\r\nCSeq: {seq}\r\n{headers}"
                            f"Content-Length: {len(sdp)}\r\n\r\n{sdp}".encode()
                        )

                    def send(channel, payload):
                        conn.sendall(struct.pack(">BBH", 36, channel, len(payload)) + payload)

                    for ch, src, stamp in [(5, 19, 3584), (7, 22, 260 - 160 * offset)]:
                        send(ch, struct.pack(">BBHIIIIII", 128, 200, 6, src, 123, 0, stamp, 0, 0))
                        assert f.read(4) == bytes([36, ch, 0, 56])
                        report = f.read(56)
                        assert report[:4] == bytes([129, 201, 0, 7])
                        assert report[8:12] == struct.pack(">I", src)
                        assert report[32:36] == bytes([129, 202, 0, 5])

                    def combined(v):
                        send(4, v)
                        if v[1] & 128:
                            tick = struct.unpack(">I", v[4:8])[0]
                            if tick < 0xFFFFFFF0:
                                i = (tick + 16) // 3600 - 1
                                send(
                                    6,
                                    struct.pack(">BBHII", 128, 97, i, 260 + i * 320, 22)
                                    + struct.pack(">h", 4096 * (i + 1)) * 320,
                                )

                    packets(combined, False)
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


def check_udp(test, packets):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        probe.bind(("127.0.0.1", 0))
        dest = probe.getsockname()
    stop = threading.Event()

    def udp():
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            while not stop.wait(0.2):
                # Swap two fragments in the complete IDR across sequence wrap.
                held = None

                def send(v):
                    nonlocal held
                    if v[2:4] == b"\xff\xff":
                        held = v
                        return
                    sock.sendto(v, dest)
                    if held is not None:
                        sock.sendto(held, dest)
                        held = None

                packets(send, True)

    thread = threading.Thread(target=udp, daemon=True)
    thread.start()
    try:
        test(f"rtp://127.0.0.1:{dest[1]}?h264=96")
    finally:
        stop.set()
        thread.join()


def check(root, run, env):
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
    params = ",".join(base64.b64encode(v).decode() for v in sets)

    def test(url, dual=False):
        subprocess.run(
            ["cargo", "test", "--locked", "--bin", "bear-player", "video_rtp", "--", "--ignored"],
            env=dict(env, BEAR_RTP=url, BEAR_EXPECT=str(file), BEAR_DUAL=str(int(dual))),
            check=True,
            timeout=35,
        )

    stream = partial(packets, sets, frames)
    check_rtsp(test, stream, params)
    check_combined(test, stream, params)
    check_udp(test, stream)

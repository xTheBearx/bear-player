"""Loopback HTTPS, HLS and cleanup checks. No external media or server."""

import base64
import functools
import http.server
import os
from pathlib import Path
import ssl
import subprocess
import tempfile
import threading

import network_player

subprocess.run(
    ["cargo", "build", "--locked", "--release", "--example", "remote"],
    check=True,
)
player = network_player.build()
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)

    def run(*args):
        subprocess.run(
            args,
            cwd=root,
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
        )

    run(
        "openssl",
        "req",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-keyout",
        "key",
        "-out",
        "ca.crt",
        "-days",
        "1",
        "-subj",
        "/CN=localhost",
        "-addext",
        "subjectAltName=IP:127.0.0.1",
    )
    serve = root / "www"
    serve.mkdir()
    run(
        "ffmpeg",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=160x120:d=2:r=25",
        "-f",
        "lavfi",
        "-i",
        "sine=sample_rate=48000:duration=2",
        "-c:v",
        "libx264",
        "-bf",
        "0",
        "-g",
        "25",
        "-c:a",
        "aac",
        "-f",
        "hls",
        "-hls_time",
        "1",
        "-hls_list_size",
        "0",
        "www/show.m3u8",
    )
    segments = sorted(serve.glob("show*.ts"))
    assert len(segments) == 2
    (serve / "movie.ts").write_bytes(b"".join(p.read_bytes() for p in segments))
    (serve / "master.m3u8").write_text(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000\nshow.m3u8\n"
    )
    run(
        "ffmpeg",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=160x120:d=2:r=25",
        "-f",
        "lavfi",
        "-i",
        "sine=sample_rate=48000:duration=2",
        "-c:v",
        "libx264",
        "-g",
        "25",
        "-c:a",
        "aac",
        "-seg_duration",
        "1",
        "-f",
        "dash",
        "www/main.mpd",
    )
    files = []
    for n in [0, 1]:
        files.extend(
            [
                serve / f"init-stream{n}.m4s",
                *sorted(serve.glob(f"chunk-stream{n}-*.m4s")),
            ]
        )
    (root / "fragments.mp4").write_bytes(
        b"".join(p.read_bytes() for p in files)
    )
    # Start with just one chunk, then publish the second on a playlist reload.
    (serve / "adaptive.m3u8").write_text(
        (
            "#EXTM3U\n"
            "#EXT-X-STREAM-INF:BANDWIDTH=1000,RESOLUTION=160x120\nlow.m3u8\n"
            "#EXT-X-STREAM-INF:BANDWIDTH=2000,RESOLUTION=160x120\nhigh.m3u8\n"
        )
    )
    prefix = (
        "#EXTM3U\n#EXT-X-TARGETDURATION:1\n"
        "#EXT-X-MEDIA-SEQUENCE:35\n#EXTINF:1,\nshow0.ts\n"
    )
    (serve / "low.m3u8").write_text(prefix)
    (serve / "high.m3u8").write_text(
        prefix + "#EXTINF:1,\nshow1.ts\n#EXT-X-ENDLIST\n"
    )
    hits = []

    class Handler(http.server.SimpleHTTPRequestHandler):
        def do_GET(self):
            hits.append(self.path)
            if self.path == "/refresh.m3u8":
                (serve / "refresh.m3u8").write_text(
                    prefix
                    if hits.count(self.path) == 1
                    else prefix + "#EXTINF:1,\nshow1.ts\n#EXT-X-ENDLIST\n"
                )
            super().do_GET()

    handler = functools.partial(Handler, directory=serve)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as http:
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(root / "ca.crt", root / "key")
        http.socket = ctx.wrap_socket(http.socket, server_side=True)
        job = threading.Thread(target=http.serve_forever, daemon=True)
        job.start()
        try:
            env = dict(
                os.environ,
                CURL_CA_BUNDLE=str(root / "ca.crt"),
                TMPDIR=tmp,
                NO_PROXY="127.0.0.1",
            )
            radio = serve / "radio.eac3"
            radio.write_bytes(
                base64.decodebytes(
                    (
                        Path(__file__).parent
                        / "fixtures"
                        / "dependent.eac3.b64"
                    ).read_bytes()
                )
                * 35
            )
            subprocess.run(
                [
                    "target/release/examples/remote",
                    f"radio+https://127.0.0.1:{http.server_port}/radio.eac3",
                    radio,
                ],
                check=True,
                env=env,
                timeout=30,
            )
            for name in ["movie.ts", "master.m3u8", "main.mpd"]:
                subprocess.run(
                    [
                        "target/release/examples/remote",
                        f"https://127.0.0.1:{http.server_port}/{name}",
                        root / "fragments.mp4"
                        if name == "main.mpd"
                        else serve / "movie.ts",
                    ],
                    check=True,
                    env=env,
                    timeout=30,
                )
                assert not list(root.glob("bear-net-*"))
            for name in ["adaptive.m3u8", "refresh.m3u8"]:
                hits.clear()
                env.update(
                    BEAR_HLS=f"https://127.0.0.1:{http.server_port}/{name}",
                    BEAR_EXPECT=str(serve / "movie.ts"),
                )
                player("live_segments", env, 90)
                assert (
                    hits.count("/show1.ts") == 1
                    and hits.count("/show0.ts") == 1
                )
                if name.startswith("adaptive"):
                    assert "/high.m3u8" in hits
                else:
                    assert hits.count("/refresh.m3u8") == 2
                assert not list(root.glob("bear-net-*"))
            import rtp_video

            rtp_video.check(root, run, env, player)
            env["BEAR_HLS"] = f"https://127.0.0.1:{http.server_port}/low.m3u8"
            hits.clear()
            env.update(SDL_VIDEODRIVER="dummy", SDL_AUDIODRIVER="dummy")
            player("cancel_hls", env, 30)
            assert hits.count("/show0.ts") == 2, hits
            assert not list(root.glob("bear-net-*"))
        finally:
            http.shutdown()
            job.join()
print("Local HTTPS playback, HLS segments and temporary file cleanup passed")

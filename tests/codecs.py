"""Synthetic codec regression vectors. FFmpeg is an independent test oracle only."""
import array
import base64
import math
import os
import subprocess as sp
import tempfile
from pathlib import Path


def ff(*args):
    return sp.check_output(["ffmpeg", "-nostdin", "-loglevel", "error", *args], cwd=root)


def example(name, *files):
    exe = Path("target/release/examples") / (name + (".exe" if os.name == "nt" else ""))
    return sp.check_output([exe, *(root / path for path in files)])


def compare_audio(name, delay=0):
    actual = array.array("f", example("pcm", name))[delay * 2:]
    expected = array.array("f", ff("-i", name, "-f", "f32le", "-"))
    assert len(actual) >= len(expected) - 2048, name
    n = min(len(actual), len(expected))
    assert n > 8000 and max(actual) > 0.1
    rms = math.sqrt(sum((a-b)**2 for a, b in zip(actual, expected)) / n)
    print(name, "RMS error", rms)
    assert rms < 0.0001, (name, rms)


def compare_video(name,frames=13):
    if name == "ten.h264":
        full = ff("-i", name, "-vsync", "0", "-pix_fmt", "yuv420p10le", "-f", "rawvideo", "-")
        raw = bytes(v >> 2 for v in array.array("H", full))
    else:
        raw = ff("-i", name, "-vsync", "0", "-pix_fmt", "yuv420p", "-f", "rawvideo", "-")
    assert len(raw) == frames * 28800, name
    # Apply the player's documented limited-range BT.601 rounding to
    # the reference decoder's YUV, isolating errors in the AVC decoder.
    expected = bytearray()
    for pos in range(0, len(raw), 28800):
        for i in range(19200):
            y = 298 * (raw[pos+i] - 16)
            j = pos + 19200 + (i//320)*80 + i%160//2
            u, v = raw[j]-128, raw[j+4800]-128
            for c in (y+409*v, y-100*u-208*v, y+516*u):
                expected.append(max(0, min(255, (c+128) >> 8)))
    actual = example("rgb", name)
    assert actual == expected, (name, sum(a != b for a, b in zip(actual, expected)))
    print(name, frames, "matching RGB frames")


sp.run(["cargo", "build", "--release", "--locked", "--examples"], check=True)
with tempfile.TemporaryDirectory() as temp:
    root = Path(temp)
    ff("-f", "lavfi", "-i", "aevalsrc=0.6*sin(300*t)|0.4*cos(533*t):s=44100:d=0.55", "signal.wav")
    ff("-f", "lavfi", "-i", "testsrc2=s=160x120:d=0.5", "video.y4m")
    for ext in ["flac", "au"]:
        ff("-i", "signal.wav", "signal." + ext)
    for rate in ["32000", "44100", "48000"]:
        ff("-i", "signal.wav", "-ar", rate, "-b:a", "128k", rate+".mp3")
        compare_audio(rate+".mp3", 2257)  # Xing packet + encoder and synthesis delay
    ff("-i", "signal.wav", "-aac_pns", "0", "lc.aac")
    compare_audio("lc.aac")
    ff("-i", "signal.wav", "noise.aac")
    avc = ["-c:v", "libx264", "-profile:v", "baseline", "-preset", "ultrafast", "-threads:v", "1"]
    ff("-i", "video.y4m", *avc, "-x264-params", "keyint=1:deblock=0,0", "intra.h264")
    ff("-i", "video.y4m", "-i", "signal.wav", *avc, "-c:a", "aac", "-aac_pns", "0", "movie.mp4")
    ff("-i", "movie.mp4", "-c", "copy", "movie.mkv")
    ff("-i", "video.y4m", "-c:v", "libx264", "-profile:v", "baseline", "-threads:v", "1", "multi.h264")
    ff("-stream_loop", "14", "-i", "signal.wav", "-q:a", "3", "long.mp3")
    # Place moov after a sparse 1 GiB free box. Media offsets are unchanged.
    src = (root / "movie.mp4").read_bytes()
    pos = src.rindex(b"moov") - 4
    assert pos > src.index(b"mdat")
    with (root / "sparse.mp4").open("wb") as f:
        f.write(src[:pos])
        f.write((1 << 30).to_bytes(4, "big") + b"free")
        f.seek(pos + (1 << 30))
        f.write(src[pos:])
    compare_audio("movie.mp4")
    for path in ["intra.h264", "multi.h264", "movie.mp4", "movie.mkv"]:
        compare_video(path)
    print(example("seek", "signal.wav", "signal.au", "signal.flac", "video.y4m",
                  "32000.mp3", "44100.mp3", "48000.mp3", "lc.aac", "noise.aac",
                  "movie.mp4", "movie.mkv", "long.mp3", "multi.h264", "sparse.mp4").decode())
    lower = []
    for rate in ["8000","11025","12000","16000","22050","24000"]:
        name=rate+".mp3"
        ff("-i","signal.wav","-ar",rate,"-b:a","32k",name)
        compare_audio(name,1681)
        lower.append(name)
    print(example("seek",*lower).decode())

    # All AVC fixtures are generated from raw video, then decoded independently.
    high = ["-c:v","libx264","-profile:v","high","-threads:v","1"]
    ff("-i","video.y4m",*high,"high.h264")
    ff("-i","video.y4m","-i","signal.wav",*high,"-c:a","aac","high.mp4")
    ff("-i","high.mp4","-c","copy","high.mkv")
    ff("-i","video.y4m","-c:v","libx264","-profile:v","main","-threads:v","1",
       "-x264-params","bframes=2:ref=1:b-pyramid=none:weightp=0:weightb=0","main.h264")
    ff("-f","lavfi","-i","testsrc2=s=160x120:d=2",*high,"-g","25","gops.mp4")
    ff("-i","video.y4m",*high,"-x264-params","cabac=0:ref=1:bframes=0","high-cavlc.h264")
    videos=["high-cavlc.h264","main.h264","high.h264","high.mp4","high.mkv","gops.mp4"]
    # Check frame order and sample precision across both access paths.
    for name, params in [
        ("temporal.h264", "direct=temporal"),
        ("rows.h264", "slices=3"),
        ("rows-cavlc.h264", "slices=3:cabac=0"),
        ("combined.mp4", "slices=3:direct=temporal"),
        ("top.h264", "tff=1"),
        ("bottom.h264", "bff=1"),
    ]:
        ff("-i", "video.y4m", *high, "-x264-params", params, name)
        videos.append(name)
    ff("-i", "video.y4m", "-pix_fmt", "yuv420p10le", "-c:v", "libx264",
       "-threads:v", "1", "ten.h264")
    # Alternating line polarity makes the encoder use field-coded MB pairs.
    field = r"testsrc2=s=160x120:r=25:d=0.52,geq=lum=if(mod(Y\,2)\,255-lum(X\,Y)\,lum(X\,Y)):cb=128:cr=128"
    ff("-f", "lavfi", "-i", field, *high, "-x264-params", "tff=1:keyint=1", "fields.h264")
    ff("-f", "lavfi", "-i", "testsrc2=s=160x120:r=50:d=0.52,tinterlace=mode=interleave_top",
       *high, "-x264-params", "tff=1:keyint=1", "mixed.h264")
    videos.extend(["ten.h264", "fields.h264", "mixed.h264"])
    for path in videos:
        compare_video(path,50 if path=="gops.mp4" else 13)
    print(example("seek",*videos).decode())

    # FDK-AAC synthetic fixtures exercise both implicit and sync-extension SBR.
    he=["he.aac","hf.aac","he.m4a","ps.aac","ps.m4a","wide.aac"]
    for name in he:
        encoded=Path(__file__).parent / "fixtures" / (name+".b64")
        (root/name).write_bytes(base64.decodebytes(encoded.read_bytes()))
        actual=array.array("f",example("pcm",name))
        reference=array.array("f",ff("-i",name,"-f","f32le","-"))
        assert len(actual)==len(reference)
        rate=int(example("check",name).split()[-5])
        assert rate==(48000 if name=="hf.aac" else 44100)
        rms=math.sqrt(sum((x-y)**2 for x,y in zip(actual,reference))/len(actual))
        print(name,rate,"Hz, RMS error",rms)
        assert rms < (0.004 if name=="hf.aac" else 0.001)
        if name.startswith(("ps.", "wide.")):
            # A dual-mono fallback must never pass this test.
            assert max(abs(l-r) for l, r in zip(actual[::2], actual[1::2])) > 0.2
        if name=="hf.aac":
            # The two narrow peaks are above the 12 kHz core Nyquist limit.
            for channel,hz in enumerate([15187.5,14062.5]):
                def amplitude(samples):
                    data=samples[16384+channel:32768:2]
                    return 2*abs(sum(x*complex(math.cos(t),math.sin(t)) for i,x in enumerate(data)
                                     for t in [2*math.pi*i*hz/rate]))/len(data)
                assert amplitude(actual)>0.075
                assert abs(amplitude(actual)-amplitude(reference))<0.01
    print(example("seek",*he).decode())

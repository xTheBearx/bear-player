"""AVC order, field pairs, AAC extension bands and playback lifetimes."""
import array
import base64
import json
import math
import subprocess as sp
from pathlib import Path

from .avc_vectors import (
    cabac_pairs,
    field_pairs,
    high12,
    residual_pairs,
    transitions,
)


def _check_inspection(rig):
    frames = json.loads(sp.check_output([
        "ffprobe", "-v", "error", "-select_streams", "v:0",
        "-show_entries", "frame=pkt_size,pict_type", "-of", "json", "gops.mp4",
    ], cwd=rig.root))["frames"]
    order=[*range(len(frames)),3,30,19,0]
    records = sp.check_output(
        [
            rig.binary("inspect"),
            rig.root / "gops.mp4",
            *map(str, order),
        ],
        text=True,
    ).splitlines()
    assert len(records)==len(order)
    movement=0
    for expected,record in zip(order,records):
        i,kind,size,moving=record.split()
        assert int(i)==expected and int(size)==int(frames[expected]["pkt_size"])
        assert ("I" if kind=="IDR" else kind)==frames[expected]["pict_type"]
        movement+=int(moving)
    assert movement>0
    print("AVC inspector frame type and size matched ffprobe after seeks")


def _recovery(rig):
    rig.ff("-i","gops.mp4","-f","lavfi","-i",
       "sine=frequency=440:duration=2:sample_rate=48000",
       "-c:v","copy","-c:a","aac","-aac_pns","0","clean.mp4")
    for stream, packet, name in [
        ("v", 7, "broken-video.mp4"),
        ("a", 30, "broken-audio.mp4"),
    ]:
        info = json.loads(sp.check_output([
            "ffprobe", "-v", "error", "-select_streams", stream,
            "-show_entries", "packet=pos,size", "-of", "json", "clean.mp4",
        ], cwd=rig.root))
        p=info["packets"][packet]
        start,size=int(p["pos"]),int(p["size"])
        data=bytearray((rig.root/"clean.mp4").read_bytes())
        data[start:start+size]=b"\xff"*size
        (rig.root/name).write_bytes(data)
        assert sp.run([rig.binary("benchmark"),rig.root/name],
                      capture_output=True).returncode!=0
    rig.example("recovery","clean.mp4","broken-video.mp4","broken-audio.mp4")


def _fragments(rig):
    rig.ff(
        "-i",
        "high.mp4",
        "-c",
        "copy",
        "-movflags",
        "+empty_moov+frag_keyframe+default_base_moof",
        "fragments.mp4",
    )
    rig.compare_video("fragments.mp4")
    rig.example("seek","fragments.mp4")


def _order_variants(rig, high):
    videos = [
        "high-cavlc.h264",
        "main.h264",
        "high.h264",
        "high.mp4",
        "high.mkv",
        "gops.mp4",
    ]
    # Preserve a deliberate 40/80 ms cadence across B-picture reordering.
    rig.ff("-i","video.y4m","-vf","setpts=N+floor(N/2)","-fps_mode","vfr",
       *high,"-use_editlist","0","vfr.mp4")
    rig.ff("-i","vfr.mp4","-c","copy","vfr.mkv")
    videos.extend(["vfr.mp4","vfr.mkv"])
    # Check frame order and sample precision across both access paths.
    for name, params in [
        ("temporal.h264", "direct=temporal"),
        ("partial.h264", "slice-max-mbs=13"),
        ("partial-cavlc.h264", "slice-max-mbs=7:cabac=0"),
        ("rows.h264", "slices=3"),
        ("rows-cavlc.h264", "slices=3:cabac=0"),
        ("combined.mp4", "slices=3:direct=temporal"),
        ("top.h264", "tff=1"),
        ("bottom.h264", "bff=1"),
    ]:
        rig.ff("-i", "video.y4m", *high, "-x264-params", params, name)
        videos.append(name)
    rig.ff("-i", "video.y4m", "-pix_fmt", "yuv420p10le", "-c:v", "libx264",
       "-threads:v", "1", "ten.h264")
    return videos


def ordering(rig):
    # All AVC fixtures are generated from raw video, then decoded independently.
    high = ["-c:v","libx264","-profile:v","high","-threads:v","1"]
    rig.ff("-i","video.y4m",*high,"high.h264")
    rig.ff("-i","video.y4m","-i","signal.wav",*high,"-c:a","aac","high.mp4")
    rig.ff("-i","high.mp4","-c","copy","high.mkv")
    rig.ff("-i","video.y4m","-c:v","libx264",
       "-profile:v","main","-threads:v","1",
       "-x264-params",
       "bframes=2:ref=1:b-pyramid=none:weightp=0:weightb=0","main.h264")
    rig.ff("-f","lavfi","-i","testsrc2=s=160x120:d=2",
       *high,"-g","25","gops.mp4")
    _check_inspection(rig)
    rig.ff(
        "-i",
        "video.y4m",
        *high,
        "-x264-params",
        "cabac=0:ref=1:bframes=0",
        "high-cavlc.h264",
    )
    _recovery(rig)
    _fragments(rig)
    videos = _order_variants(rig, high)
    return high, videos


def _field_sources(rig, high):
    # Alternating line polarity makes the encoder use field-coded MB pairs.
    field = (
        r"testsrc2=s=160x120:r=25:d=0.52,geq=lum="
        r"if(mod(Y\,2)\,255-lum(X\,Y)\,lum(X\,Y)):cb=128:cr=128"
    )
    rig.ff("-f", "lavfi", "-i", field, *high,
       "-x264-params", "tff=1:keyint=1", "fields.h264")
    rig.ff("-f", "lavfi", "-i",
       "testsrc2=s=160x120:r=50:d=0.52,tinterlace=mode=interleave_top",
       *high, "-x264-params", "tff=1:keyint=1", "mixed.h264")
    rig.ff("-f", "lavfi", "-i", field, *high, "-x264-params",
       "tff=1:ref=1:bframes=0:weightp=0", "field-motion.h264")
    return field


def _mixed_fields(rig, high, videos, field):
    mixed = "testsrc2=s=160x120:r=50:d=0.52,tinterlace=mode=interleave_top"
    simple = "tff=1:ref=1:bframes=2:b-pyramid=none:weightp=0:weightb=0:"
    for name, source, params in [
        ("mixed-p.h264", mixed, "tff=1:ref=1:bframes=0:weightp=0"),
        ("mixed-spatial.h264", mixed, simple + "direct=spatial"),
        ("mixed-temporal.h264", mixed, simple + "direct=temporal"),
        ("mixed-weighted.h264", mixed, "tff=1"),
        ("mixed-bottom.h264", mixed, "bff=1:direct=temporal"),
        ("mixed-slices.h264", mixed, "tff=1:slices=2"),
        ("mixed-cavlc.h264", mixed, "tff=1:cabac=0:slices=2"),
        ("field-spatial.h264", field, simple + "direct=spatial"),
        ("field-temporal.h264", field, simple + "direct=temporal"),
        ("field-cavlc.h264", field, "tff=1:cabac=0:slices=2"),
    ]:
        rig.ff("-f", "lavfi", "-i", source, *high, "-x264-params", params, name)
        videos.append(name)
    # The left field pair's odd corner first affects prediction after
    # the shorter clips end. Check propagation through subsequent P pictures.
    rig.ff("-f", "lavfi", "-i", mixed.replace("d=0.52", "d=1.6"), *high,
       "-x264-params", "tff=1:ref=1:bframes=0:weightp=0", "long-mixed.h264")
    rig.compare_video("long-mixed.h264", 40)
    print(rig.example("seek", "long-mixed.h264").decode())


def _check_pairs(rig):
    for bottom in (0, 1):
        for temporal in (0, 1):
            name = f"pairs-{bottom}-{temporal}.h264"
            (rig.root / name).write_bytes(field_pairs(bottom, temporal))
            rig.compare_video(name, 5)
            print(rig.example("seek", name).decode())
    for bottom in range(2):
        for large in range(2):
            name = f"residual-{bottom}-{large}.h264"
            (rig.root / name).write_bytes(residual_pairs(bottom, large))
            rig.compare_video(name, 3)
            print(rig.example("seek", name).decode())
        for start in range(2):
            for temporal in range(2):
                name = f"transition-{start}-{bottom}-{temporal}.h264"
                (rig.root / name).write_bytes(
                    transitions(start, bottom, temporal)
                )
                rig.compare_video(name, 6)
                print(rig.example("seek", name).decode())
    (rig.root / "cabac-pairs.h264").write_bytes(cabac_pairs())
    rig.compare_video("cabac-pairs.h264", 3)
    print(rig.example("seek", "cabac-pairs.h264").decode())
    (rig.root / "twelve.h264").write_bytes(high12())
    rig.compare_video("twelve.h264",2)
    print(rig.example("seek","twelve.h264").decode())


def fields(rig, high, videos):
    field = _field_sources(rig, high)
    _mixed_fields(rig, high, videos, field)
    _check_pairs(rig)
    videos.extend(["field-motion.h264","ten.h264", "fields.h264", "mixed.h264"])
    for path in videos:
        rig.compare_video(path,50 if path=="gops.mp4" else 13)
    print(rig.example("seek",*videos).decode())


def _verify_high_bands(name, rate, actual, reference):
    if name.startswith(("ps.", "wide.")):
        # A dual-mono fallback must never pass this test.
        assert (
            max(abs(l - r) for l, r in zip(actual[::2], actual[1::2])) > 0.2
        )
    if name=="hf.aac":
        # The two narrow peaks are above the 12 kHz core Nyquist limit.
        for channel,hz in enumerate([15187.5,14062.5]):
            def amplitude(samples):
                data=samples[16384+channel:32768:2]
                return 2*abs(sum(x*complex(math.cos(t),math.sin(t))
                                 for i,x in enumerate(data)
                                 for t in [2*math.pi*i*hz/rate]))/len(data)
            assert amplitude(actual)>0.075
            assert abs(amplitude(actual)-amplitude(reference))<0.01


def aac(rig):

    # FDK-AAC synthetic fixtures exercise both implicit and sync-extension SBR.
    he=["he.aac","hf.aac","he.m4a","ps.aac","ps.m4a","wide.aac"]
    for name in he:
        encoded=Path(__file__).parents[1] / "fixtures" / (name+".b64")
        (rig.root/name).write_bytes(base64.decodebytes(encoded.read_bytes()))
        actual=array.array("f",rig.example("pcm",name))
        reference=array.array("f",rig.ff("-i",name,"-f","f32le","-"))
        if name.endswith(".m4a"):
            # iTunSMPB counts samples of the core, 22050 a second. FFmpeg
            # takes them for output samples and keeps the padding.
            delay,length=(0x800,0x2f60) if name=="he.m4a" else (0xc00,0x44e8)
            assert len(actual)==4*length
            reference=reference[2*delay:][:len(actual)]
        assert len(actual)==len(reference)
        rate=int(rig.example("check",name).split()[-5])
        assert rate==(48000 if name=="hf.aac" else 44100)
        rms = math.sqrt(
            sum((x - y) ** 2 for x, y in zip(actual, reference)) / len(actual)
        )
        print(name,rate,"Hz, RMS error",rms)
        assert rms < (0.004 if name=="hf.aac" else 0.001)
        _verify_high_bands(name, rate, actual, reference)
    print(rig.example("seek",*he).decode())


def lifetime(rig):
    # Measure decoder ownership separately from the renderer and OS caches.
    import sync
    (rig.root/"timing").mkdir()
    sync.check(rig.root / "timing", rig.binary("sync"))
    print(rig.example("lifetime","movie.mp4","video.y4m",
          "signal.wav","signal.flac",
          "44100.mp3","lc.aac","sample.ivf","vp9.webm","inter.mp4","inter.hevc",
          "noise-48000-2.ogg","pair-48000.ac3",
          "pair-48000.eac3","48000-192.mp2",
          "test.m2v","audio.vob","broadcast.ts","slices.hevc",
          "tiles.hevc").decode())

"""VP8, VP9 and HEVC frame and seek comparisons."""
import base64
from pathlib import Path


def _vp8(rig):
    for name, opts in [
        ("sample.ivf", ["-slices", "4"]),
        ("sample.webm", ["-deadline", "realtime", "-cpu-used", "8"]),
    ]:
        rig.ff(
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=160x120:r=25:d=1.2",
            "-c:v",
            "libvpx",
            "-g",
            "10",
            "-b:v",
            "250k",
            *opts,
            name,
        )
        rig.compare_video(name,30)
        rig.example("seek",name)


def _vp9(rig):
    for name,opts in [("vp9.ivf",["-g","10"]),("vp9.webm",["-lossless","1"])]:
        rig.ff(
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=160x120:r=25:d=1.2",
            "-c:v",
            "libvpx-vp9",
            "-threads",
            "1",
            "-b:v",
            "250k",
            *opts,
            name,
        )
        rig.compare_video(name,30)
        rig.example("seek",name)
    # Two passes let libvpx insert hidden alternate reference frames.
    for step in ("1","2"):
        # Some versions of FFmpeg lose the end of the first pass with -frames:v.
        rig.ff("-f","lavfi","-i","testsrc2=s=160x120:r=25:d=2.4",
           "-c:v","libvpx-vp9","-threads","1","-b:v","250k","-g","60",
           "-auto-alt-ref","1","-lag-in-frames","25","-pass",step,
           "-passlogfile","compound-pass",
           *(["-f","null","-"] if step=="1" else ["compound.ivf"]))
    rig.compare_video("compound.ivf",60)
    rig.example("seek","compound.ivf")


def web(rig):

    _vp8(rig)
    rig.ff(
        "-i",
        "sample.ivf",
        "-f",
        "lavfi",
        "-i",
        "sine=duration=1.2",
        "-c:v",
        "copy",
        "-c:a",
        "libvorbis",
        "av.webm",
    )
    rig.compare_video("av.webm",30)
    rig.example("seek","av.webm")
    _vp9(rig)


def _compare_y4m(rig, grid, name, samples):
    size=19200+2*{"420":4800,"422":9600,"444":19200}[grid]
    assert len(samples)==20*size
    raw=name+".y4m"
    (rig.root / raw).write_bytes(
        f"YUV4MPEG2 W160 H120 F25:1 Ip A1:1 C{grid}\n".encode()
        + b"".join(
            b"FRAME\n" + samples[i : i + size]
            for i in range(0, len(samples), size)
        )
    )
    assert rig.example("rgb",name)==rig.example("rgb",raw),name
    rig.example("seek",name)
    print(name,"20 matching RGB frames and indexed seeks")


def depth(rig):
    # Keep the oracle in the encoded sampling grid and bit depth. Convert
    # to display bytes only after decoding, without resampling the chroma.
    for grid in ("420","422","444"):
        for depth in (8,10,12):
            if grid=="420" and depth==8:
                continue
            name=f"vp9-{grid}-{depth}.ivf"
            fmt=f"yuv{grid}p"+(f"{depth}le" if depth>8 else "")
            rig.ff("-f","lavfi","-i","testsrc2=s=160x120:r=25","-frames:v","20",
               "-pix_fmt",fmt,"-c:v","libvpx-vp9","-threads","1",
               "-b:v","250k","-g","10",name)
            samples=rig.ff("-i",name,"-pix_fmt",fmt,"-f","rawvideo","-")
            if depth>8:
                assert rig.native(name)==samples,name
                rig.example("seek",name)
                print(name,"20 matching pictures and indexed seeks")
                continue
            _compare_y4m(rig, grid, name, samples)


def _rgb_precision(rig):
    for depth in (8,10,12):
        fmt="gbrp"+(f"{depth}le" if depth>8 else "")
        name=fmt+".webm"
        rig.ff("-f","lavfi","-i","testsrc=s=160x120:r=25","-frames:v","12",
           "-pix_fmt",fmt,"-c:v","libvpx-vp9","-threads","1",
           "-lossless","1",name)
        planes=rig.ff("-i",name,"-pix_fmt",fmt,"-f","rawvideo","-")
        if depth>8:
            assert len(planes)==12*115200 and rig.native(name)==planes,name
            rig.example("seek",name)
            print(name,"12 matching lossless pictures and indexed seeks")
            continue
        expected=bytearray(12*57600)
        for frame in range(12):
            start=frame*57600
            for channel,offset in enumerate((38400,0,19200)):
                expected[start + channel : start + 57600 : 3] = planes[
                    start + offset : start + offset + 19200
                ]
        assert rig.example("rgb",name)==expected,name
        rig.example("seek",name)
        print(name,"12 matching lossless frames and indexed seeks")


def _vp9_modes(rig):
    for flag in ("-frame-parallel","-error-resilient"):
        name=flag[1:]+".ivf"
        rig.ff("-f","lavfi","-i","testsrc2=s=160x120:r=25","-frames:v","30",
           "-c:v","libvpx-vp9","-threads","1","-b:v","250k","-g","15",
           flag,"0" if flag=="-frame-parallel" else "1",name)
        rig.compare_video(name,30)
        rig.example("seek",name)
    for mode in (1,2,3,4):
        name=f"segmented-{mode}.ivf"
        rig.ff("-f","lavfi","-i","testsrc2=s=160x120:r=25",
           "-frames:v","20","-c:v","libvpx-vp9",
           "-threads","1","-b:v","250k","-aq-mode",str(mode),"-g","10",name)
        rig.compare_video(name,20)
        rig.example("seek",name)


def precision(rig):
    _rgb_precision(rig)
    _vp9_modes(rig)
    for name,pix in [("intra.hevc","yuv420p"),("ten.hevc","yuv420p10le")]:
        rig.ff("-f","lavfi","-i","testsrc2=s=160x120:r=25",
           "-frames:v","8","-pix_fmt",pix,
           "-c:v","libx265","-x265-params",
           "log-level=error:pools=none:wpp=0:keyint=1",name)
        rig.compare_video(name,8)
        rig.example("seek",name)
    for name in ["intra.mp4","intra.mkv"]:
        rig.ff("-r","25","-i","intra.hevc","-c","copy",name)
        rig.compare_video(name,8)
        rig.example("seek",name)
    rig.ff("-f","lavfi","-i","testsrc2=s=160x120:r=25",
       "-frames:v","30","-c:v","libx265",
       "-x265-params",
       "log-level=error:pools=none:wpp=0:keyint=10:open-gop=0","inter.mp4")
    for name in ["inter.mp4","inter.mkv","inter.hevc"]:
        if name!="inter.mp4":
            rig.ff("-i","inter.mp4","-c","copy",name)
        rig.compare_video(name,30)
        rig.example("seek",name)


def _tiled_and_hdr(rig):
    # 5x8 CTU tiles. The second slice starts at raster address 5.
    tiled=Path(__file__).parents[1]/"fixtures"/"tiles.hevc.b64"
    (rig.root/"tiles.hevc").write_bytes(base64.decodebytes(tiled.read_bytes()))
    rig.compare_video("tiles.hevc",1)
    rig.example("seek","tiles.hevc")
    # Same YCbCr samples, different transfer characteristics.
    (rig.root / "gray.yuv").write_bytes(
        b"".join(v.to_bytes(2, "little") for v in [509] * 256 + [512] * 128)
    )
    for transfer, level in [
        ("smpte2084", 213),
        ("arib-std-b67", 189),
        ("bt709", 130),
    ]:
        primaries="bt709" if transfer=="bt709" else "bt2020"
        matrix="bt709" if transfer=="bt709" else "bt2020nc"
        name=transfer+".264"
        rig.ff("-f","rawvideo","-pix_fmt","yuv420p10le",
           "-s","16x16","-i","gray.yuv",
           "-c:v","libx264","-qp","12","-x264-params",
           f"transfer={transfer}:colorprim={primaries}:colormatrix={matrix}",
           "-f","h264",name)
        pixels=rig.example("rgb",name)
        assert (
            len(pixels) == 768 and max(abs(p - level) for p in pixels) <= 2
        ), (transfer, pixels[:3])
        rig.example("seek",name)


def slices(rig):
    # Exercise the B-slice 4x4 significance context that differed in the
    # early H.265 table. Check both display order and random access.
    for name, opts in [
        ("rect.mp4", "amp=1:rect=1:rd=5"),
        ("rect.hevc", "rect=1:qp=40"),
    ]:
        rig.ff("-f","lavfi","-i","testsrc2=s=160x120:r=25",
           "-frames:v","40","-c:v","libx265",
           "-x265-params","log-level=error:pools=none:wpp=0:"+opts,name)
        rig.compare_video(name,40)
        rig.example("seek",name)
    rig.ff("-f","lavfi","-i","testsrc2=s=160x120:r=25",
       "-frames:v","8","-c:v","libx265",
       "-x265-params",
       "log-level=error:pools=none:wpp=0:scaling-list=default","scaled.hevc")
    rig.compare_video("scaled.hevc",8)
    rig.example("seek","scaled.hevc")
    rig.ff("-f","lavfi","-i","testsrc2=s=160x120:r=25",
       "-frames:v","8","-c:v","libx265",
       "-x265-params",
       "log-level=error:pools=2:wpp=1:ctu=32:slices=2:crf=10","slices.hevc")
    rig.compare_video("slices.hevc",8)
    rig.example("seek","slices.hevc")
    # Synthetic 80x120 testsrc2 picture, packed twice as independent
    _tiled_and_hdr(rig)

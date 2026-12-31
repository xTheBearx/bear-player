"""MPEG streams, image formats, large media and track selection."""
import os
import subprocess as sp
from pathlib import Path

from .avc_vectors import relocate


def _mpeg_audio(rig):
    for hz,br in [
        (48000,192),(44100,224),(44100,96),
        (32000,96),(22050,96),(24000,128),(16000,64)
    ]:
        name=f"{hz}-{br}.mp2"
        rig.ff(
            "-f",
            "lavfi",
            "-i",
            f"aevalsrc=0.45*sin(440*2*PI*t)|0.35*sin(1380*2*PI*t):s={hz}:d=0.6",
            "-c:a",
            "mp2",
            "-b:a",
            f"{br}k",
            name,
        )
        rig.compare_audio(name)
        rig.example("seek",name)


def _mpeg_video(rig):
    for codec, name, flags in [
        ("mpeg1video","test.m1v",[]),
        ("mpeg2video","test.m2v",[]),
        ("mpeg2video","alternate.m2v",
            ["-intra_vlc","1","-alternate_scan","1",
                "-non_linear_quant","1","-qmax","28"]),
        ("mpeg2video","broadcast.ts",[])]:
        rig.ff("-f","lavfi","-i","testsrc2=s=160x120:r=25",
           "-frames:v","24","-c:v",codec,
           "-bf","2","-q:v","3",*flags,name)
        rig.compare_video(name,24,True)
        rig.example("seek",name)


def program(rig):
    print("Opus multistream channel mapping and seek OK")
    _mpeg_audio(rig)
    _mpeg_video(rig)
    for name, source, fmt in [
        ("film.mpg", "test.m1v", "mpeg"),
        ("disc.vob", "test.m2v", "vob"),
    ]:
        rig.ff("-i",source,"-i","48000-192.mp2","-c","copy","-f",fmt,name)
        rig.example("seek",name)
        assert rig.example("rgb",name)==rig.example("rgb",source)
        def start_time(track):
            return float(sp.check_output(["ffprobe","-loglevel","error",
                "-select_streams",track,
                "-show_entries","stream=start_time",
                "-of","default=nw=1:nk=1",name],cwd=rig.root))
        shift=round(48000*(start_time("a:0")-start_time("v:0")))
        # The first picture of the second file has no time stamp. FFmpeg
        # reports the next one, which is shown 40 ms later.
        shift+=1920*(fmt=="vob")
        pcm=rig.example("pcm","48000-192.mp2")
        assert (
            rig.example("pcm", name)
            == bytes(8 * max(0, shift)) + pcm[8 * max(0, -shift) :]
        )


def _covers(rig):
    rig.ff(
        "-f","lavfi","-i","color=red:size=64x48",
        "-frames:v","1","-threads:v","1","cover.jpg"
    )
    cover=rig.example("rgb","cover.jpg")
    assert len(cover)==64*48*3 and min(cover[0::3])>230 and max(cover[1::3])<25
    for image,options in [
        ("plain.png", ["-pix_fmt","rgb24"]),
        ("adam.png", ["-pix_fmt","rgb24","-pred","mixed","-flags","+ilme"]),
        ("gray.png",["-pix_fmt","gray"]),("indexed.png",["-pix_fmt","pal8"]),
        ("bottom.bmp",["-pix_fmt","bgr24"]),("palette.bmp",["-pix_fmt","pal8"]),
        ("motion.gif",["-pix_fmt","rgb8"])]:
        rig.ff("-f","lavfi","-i","testsrc2=s=170x110:r=10:d=1","-frames:v",
           "10" if image.endswith("gif") else "1",
           "-threads:v","1",*options,image)
        expected=rig.ff(
            "-i",image,"-vsync","0",
            "-pix_fmt","rgb24","-f","rawvideo","-"
        )
        actual=rig.example("rgb",image)
        assert actual==expected,(image,len(actual),len(expected))
        print(image,"exact RGB")


def _source_media(rig):
    rig.ff(
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=0.6*sin(300*t)|0.4*cos(533*t):s=44100:d=0.55",
        "signal.wav",
    )
    rig.ff("-f", "lavfi", "-i", "testsrc2=s=160x120:d=0.5", "video.y4m")
    for ext in ["flac", "au"]:
        rig.ff("-i", "signal.wav", "signal." + ext)
    for rate in ["32000", "44100", "48000"]:
        rig.ff("-i", "signal.wav", "-ar", rate, "-b:a", "128k", rate+".mp3")
        rig.compare_audio(rate+".mp3")
    rig.ff("-i", "signal.wav", "-aac_pns", "0", "lc.aac")
    rig.compare_audio("lc.aac")
    rig.ff("-i", "signal.wav", "noise.aac")


def _avc_files(rig):
    avc = [
        "-c:v", "libx264", "-profile:v", "baseline",
        "-preset", "ultrafast", "-threads:v", "1"
    ]
    rig.ff(
        "-i", "video.y4m", *avc,
        "-x264-params", "keyint=1:deblock=0,0", "intra.h264"
    )
    rig.ff(
        "-i", "video.y4m", "-i", "signal.wav", *avc,
        "-c:a", "aac", "-aac_pns", "0", "movie.mp4"
    )
    rig.ff("-i", "movie.mp4", "-c", "copy", "movie.mkv")
    rig.ff(
        "-i",
        "video.y4m",
        "-c:v",
        "libx264",
        "-profile:v",
        "baseline",
        "-threads:v",
        "1",
        "multi.h264",
    )


def covers(rig):
    _covers(rig)
    _source_media(rig)
    _avc_files(rig)
    rig.ff("-stream_loop", "14", "-i", "signal.wav", "-q:a", "3", "long.mp3")
    src = (rig.root / "movie.mp4").read_bytes()
    assert src.index(b"moov") > src.index(b"mdat")
    shift = 1 << 32
    with (rig.root / "sparse.mp4").open("wb") as f:
        f.write(b"\0\0\0\1free"+shift.to_bytes(8, "big"))
        f.seek(shift)
        f.write(relocate(src, shift))
    assert (rig.root / "sparse.mp4").stat().st_size > shift
    _subtitle_tracks(rig)


def _embedded_fonts(rig):
    font=Path("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf")
    if font.exists():
        rig.ff(
            "-i",
            "movie.mp4",
            "-i",
            "test.srt",
            "-map",
            "0",
            "-map",
            "1",
            "-c",
            "copy",
            "-c:s",
            "ass",
            "-metadata:s:s:0",
            "language=fra",
            "-attach",
            str(font),
            "-metadata:s:t:0",
            "mimetype=application/x-truetype-font",
            "styles.mkv",
        )
        rig.example("tracks","styles.mkv")


def _subtitle_tracks(rig):
    (rig.root / "test.srt").write_text(
        "1\n00:00:00,000 --> 00:00:00,400\nBear test\n"
    )
    for ext, sub in [("mp4", "mov_text"), ("mkv", "srt")]:
        rig.ff("-i", "movie.mp4", "-i", "signal.wav", "-i", "test.srt",
           "-map", "0:v", "-map", "0:a", "-map", "1:a", "-map", "2:s",
           "-c:v", "copy", "-c:a", "aac", "-filter:a:1", "volume=0.1",
           "-c:s", sub, "tracks."+ext)
    rig.example("tracks", "tracks.mp4", "tracks.mkv")
    _embedded_fonts(rig)
    (rig.root / "chapters.txt").write_text(
        (
            ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\n"
            "START=0\nEND=240\ntitle=First\n"
            "[CHAPTER]\nTIMEBASE=1/1000\nSTART=240\nEND=520\ntitle=Second\n"
        )
    )
    for ext in ("mp4","mkv"):
        rig.ff(
            "-i","movie.mp4","-i","chapters.txt",
            "-map_chapters","1","-c","copy","chapters."+ext
        )
    rig.example("chapters","chapters.mp4","chapters.mkv")


def _large_tracks(rig):
    shift = 1 << 32
    # Repeat the UI transport and track-switch test with all tracks above 4 GiB.
    with (rig.root / "large-tracks.mp4").open("wb") as f:
        f.write(b"\0\0\0\1free"+shift.to_bytes(8, "big"))
        f.seek(shift)
        f.write(relocate((rig.root / "tracks.mp4").read_bytes(), shift))
    sp.run(
        ["cargo", "test", "--locked", "--bin", "bear-player", "transport"],
        env=dict(
            os.environ,
            SDL_AUDIODRIVER="dummy",
            SDL_VIDEODRIVER="dummy",
            BEAR_TEST_MOVIE=str(rig.root / "large-tracks.mp4"),
        ),
        check=True,
    )


def _stream_tracks(rig):
    rig.ff("-i","movie.mp4","-c","copy","-f","mpegts","movie.ts")
    rig.compare_video("movie.ts")
    rig.example("seek","movie.ts")
    ts=(rig.root/"movie.ts").read_bytes()
    (rig.root / "movie.m2ts").write_bytes(
        b"".join(bytes(4) + ts[i : i + 188] for i in range(0, len(ts), 188))
    )
    rig.example("seek","movie.m2ts")
    assert rig.example("rgb","movie.m2ts")==rig.example("rgb","movie.ts")
    rig.ff("-i","movie.ts","-map","0:a","-c","copy","-f","adts","transport.aac")
    audio=rig.example("pcm","transport.aac")
    samples=rig.example("pcm","movie.ts")
    assert len(samples)>8000 and samples==audio[-len(samples):]
    rig.compare_audio("movie.mp4")


def _index_recovery(rig):
    cache=rig.root/"index"
    os.environ["BEAR_TEST_CACHE"]=str(cache)
    for attempt in range(3):
        rig.example("seek","long.mp3","lc.aac","signal.flac")
        entries=list(cache.glob("*.idx"))
        assert len(entries)>=2 and all(f.stat().st_size>=16 for f in entries)
        if attempt==1:
            for f in entries:
                f.write_bytes(b"damaged")
    del os.environ["BEAR_TEST_CACHE"]


def tracks(rig):
    _large_tracks(rig)
    _stream_tracks(rig)
    for path in ["intra.h264", "multi.h264", "movie.mp4", "movie.mkv"]:
        rig.compare_video(path)
    print(rig.example("seek", "signal.wav", "signal.au",
                  "signal.flac", "video.y4m",
                  "32000.mp3", "44100.mp3", "48000.mp3", "lc.aac", "noise.aac",
                  "movie.mp4", "movie.mkv", "long.mp3",
                  "multi.h264", "sparse.mp4").decode())
    _index_recovery(rig)
    lower = []
    for rate in ["8000","11025","12000","16000","22050","24000"]:
        name=rate+".mp3"
        rig.ff("-i","signal.wav","-ar",rate,"-b:a","32k",name)
        rig.compare_audio(name)
        lower.append(name)
    print(rig.example("seek",*lower).decode())

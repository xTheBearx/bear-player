"""Compatibility survey for every claimed codec.

Files are written the way common tools write them (default encoder settings and
the variations found in the wild), then played from start to end and compared
with FFmpeg. FFmpeg is only an encoder and an independent reference here.

    python tests/compat.py              run every case
    python tests/compat.py h264 aac     run the cases whose name contains a word
    python tests/compat.py stream.vob   compare files which already exist
    python tests/compat.py --json FILE  also write the results to a file
"""
import json
import os
import subprocess as sp
import sys
import tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np

EXE = Path("target/release/examples/survey" + (".exe" if os.name == "nt" else "")).resolve()
MOTION = "testsrc2=s={s}:r={r}:d={d}"
# Moving detail, a scene change and noise: prediction, residuals and intra refresh.
VIDEO = ("testsrc2=s={s}:r={r}:d={d}[a];mandelbrot=s={s}:r={r}:end_pts=200,trim=duration={d}[b];"
         "[a][b]overlay=x='if(lt(t,{h}),-w/3+80*t,0)':shortest=1,noise=alls=6:allf=t")
SOUND = (
    "aevalsrc='0.35*sin(2*PI*440*t)+0.12*sin(2*PI*3300*t)*lt(mod(t,0.5),0.1)"
    "|0.3*sin(2*PI*660*t)':s={rate}:d={d}"
)


def case(name, *args, **options):
    """Apply encoder and source defaults, rejecting unknown options."""
    defaults = dict(
        v=None, a=None, s="320x180", r=25, d=2, rate=48000, ch=None, tol=None, raw=False, build=None
    )
    unknown = options.keys() - defaults.keys()
    if unknown:
        raise TypeError(f"Unexpected case options {sorted(unknown)}")
    return dict(name=name, args=args, **(defaults | options))


def x264(params="", *more):
    return ["-c:v", "libx264", "-pix_fmt", "yuv420p", *(["-x264-params", params] if params else []),
            *more]


def x265(params="", *more, pix="yuv420p"):
    p = "log-level=error" + (":" + params if params else "")
    return ["-c:v", "libx265", "-pix_fmt", pix, "-x265-params", p, *more]


AAC = ["-c:a", "aac"]
MP3 = ["-c:a", "libmp3lame"]
XVID = ["-c:v", "libxvid", "-b:v", "1M"]
PART2 = ["-c:v", "mpeg4", "-b:v", "1M"]
DTS = ["-strict", "-2", "-c:a", "dca"]
PCM16, PCM24 = ["-c:a", "pcm_s16le"], ["-c:a", "pcm_s24le"]
CASES = [
    # H.264 as written by x264, phones, screen recorders and editors
    case("h264-default.mp4", v=x264(), a=AAC),
    case("h264-default.mkv", v=x264(), a=AAC),
    case("h264-default.ts", v=x264(), a=AAC),
    case("h264-default.mov", v=x264(), a=AAC),
    case("h264-faststart.mp4", "-movflags", "+faststart", v=x264(), a=AAC),
    case("h264-ultrafast.mp4", v=x264("", "-preset", "ultrafast"), a=AAC),
    case("h264-veryfast.mp4", v=x264("", "-preset", "veryfast"), a=AAC),
    case("h264-slow.mp4", v=x264("", "-preset", "slow"), a=AAC),
    case("h264-veryslow.mp4", v=x264("", "-preset", "veryslow"), a=AAC),
    case("h264-placebo.mp4", v=x264("", "-preset", "placebo"), a=AAC),
    case("h264-baseline.mp4", v=x264("", "-profile:v", "baseline"), a=AAC),
    case("h264-main.mp4", v=x264("", "-profile:v", "main"), a=AAC),
    case("h264-zerolatency.mp4", v=x264("", "-tune", "zerolatency"), a=AAC),
    case("h264-slices.mp4", v=x264("slices=4"), a=AAC),
    case("h264-animation.mp4", v=x264("", "-tune", "animation"), a=AAC),
    case("h264-grain.mp4", v=x264("", "-tune", "grain"), a=AAC),
    case("h264-stillimage.mp4", v=x264("", "-tune", "stillimage"), a=AAC),
    case("h264-lossless.mp4", v=x264("qp=0"), a=AAC),
    case("h264-crf0-like.mp4", v=x264("", "-crf", "1"), a=AAC),
    case("h264-crf40.mp4", v=x264("", "-crf", "40"), a=AAC),
    case("h264-opengop.mkv", v=x264("open-gop=1:keyint=20:bframes=3"), a=AAC),
    case("h264-intrarefresh.mkv", v=x264("intra-refresh=1:keyint=20"), a=AAC),
    case("h264-cqm.mp4", v=x264("cqm=jvt"), a=AAC),
    case("h264-cqm-flat8.mp4", v=x264("cqm4=16,20,24,28,20,24,28,32,24,28,32,36,28,32,36,40"),
         a=AAC),
    case("h264-interlaced.mp4", v=x264("interlaced=1:tff=1"), a=AAC),
    case("h264-fakeinterlaced.mp4", v=x264("fake-interlaced=1"), a=AAC),
    case("h264-pir-weightp.mp4", v=x264("weightp=2:ref=6:b-pyramid=normal:bframes=6"), a=AAC),
    case("h264-longkeyint.mp4", v=x264("keyint=infinite:ref=16"), a=AAC, d=4),
    case("h264-constrained.mp4", v=x264("nal-hrd=vbr:vbv-maxrate=800:vbv-bufsize=800:aud=1"),
         a=AAC),
    case("h264-bluray.ts",
         v=x264("bluray-compat=1:slices=4:nal-hrd=vbr:vbv-maxrate=2000:vbv-bufsize=2000"),
         a=["-c:a", "ac3"]),
    case("h264-hi10.mkv", v=["-c:v", "libx264", "-pix_fmt", "yuv420p10le"], a=AAC),
    case("h264-hi422.mkv", v=["-c:v", "libx264", "-pix_fmt", "yuv422p"], a=AAC),
    case("h264-hi422-10.mov", v=["-c:v", "libx264", "-pix_fmt", "yuv422p10le"], a=AAC),
    case("h264-hi444.mkv", v=["-c:v", "libx264", "-pix_fmt", "yuv444p"], a=AAC),
    case("h264-mono.mkv", v=["-c:v", "libx264", "-pix_fmt", "gray"], a=AAC),
    case("h264-fullrange.mp4", v=["-c:v", "libx264", "-pix_fmt", "yuvj420p"], a=AAC),
    case("h264-odd.mp4", v=x264(), a=AAC, s="426x240"),
    case("h264-1080.mp4", v=x264(), a=AAC, s="1920x1080", d=1),
    case("h264-vertical.mp4", v=x264(), a=AAC, s="360x640"),
    case("h264-60.mp4", v=x264(), a=AAC, r=60),
    case("h264-2997.mp4", v=x264(), a=AAC, r="30000/1001"),
    case("h264-fragmented.mp4", "-movflags", "frag_keyframe+empty_moov+default_base_moof",
         v=x264("keyint=20"), a=AAC),
    case("h264-cmaf.mp4", "-movflags", "cmaf", v=x264("keyint=20"), a=AAC),
    case("h264.h264", v=x264()),
    case("h264.avi", v=x264("bframes=0"), a=["-c:a", "libmp3lame"]),
    case("h264.flv", v=x264(), a=AAC),
    case("h264-mp3.mp4", v=x264(), a=["-c:a", "libmp3lame"]),
    case("h264-ac3.mp4", v=x264(), a=["-c:a", "ac3"]),
    case("h264-eac3.mp4", v=x264(), a=["-c:a", "eac3"]),
    case("h264-flac.mkv", v=x264(), a=["-c:a", "flac"]),
    case("h264-opus.mkv", v=x264(), a=["-c:a", "libopus"]),
    case("h264-opus.mp4", v=x264(), a=["-c:a", "libopus"]),
    case("h264-mp3.mkv", v=x264(), a=["-c:a", "libmp3lame"]),
    case("h264-pcm.mkv", v=x264(), a=["-c:a", "pcm_s16le"]),
    case("h264-pcm.mov", v=x264(), a=["-c:a", "pcm_s16le"]),
    case("h264-alac.mov", v=x264(), a=["-c:a", "alac"]),
    case("h264-mp2.ts", v=x264(), a=["-c:a", "mp2"]),
    case("h264-timecode.mov", "-timecode", "01:00:00:00", v=x264(), a=AAC),
    case("h264-51.mp4", v=x264(), a=AAC, ch="5.1"),
    case("h264-51.mkv", v=x264(), a=AAC, ch="5.1"),
    case("h264-bsf-avc3.mp4", "-tag:v", "avc3", v=x264(), a=AAC),
    case("h264-annexb-crop.h264", v=x264(), s="322x182"),
    # HEVC as written by x265 and phones
    case("hevc-default.mp4", v=x265(), a=AAC),
    case("hevc-hvc1.mp4", "-tag:v", "hvc1", v=x265(), a=AAC),
    case("hevc-default.mkv", v=x265(), a=AAC),
    case("hevc-default.ts", v=x265(), a=AAC),
    case("h264-latm.ts", v=x264(), a=AAC + ["-mpegts_flags", "latm"]),
    case("h264-opus.ts", v=x264(), a=["-c:a", "libopus"]),
    case("latm-51.ts", v=None, a=["-ac", "6", *AAC, "-mpegts_flags", "latm"]),
    case("hevc.hevc", v=x265()),
    case("hevc-ultrafast.mp4", v=x265("", "-preset", "ultrafast"), a=AAC),
    case("hevc-slow.mp4", v=x265("", "-preset", "slow"), a=AAC),
    case("hevc-veryslow.mp4", v=x265("", "-preset", "veryslow"), a=AAC),
    case("hevc-main10.mkv", v=x265(pix="yuv420p10le"), a=AAC),
    case("hevc-main12.mkv", v=x265(pix="yuv420p12le"), a=AAC),
    case("hevc-422.mkv", v=x265(pix="yuv422p10le"), a=AAC),
    case("hevc-444.mkv", v=x265(pix="yuv444p"), a=AAC),
    case("hevc-gray.mkv", v=x265(pix="gray"), a=AAC),
    case("hevc-lossless.mkv", v=x265("lossless=1"), a=AAC),
    case("hevc-closedgop.mp4", v=x265("open-gop=0:keyint=20"), a=AAC),
    case("hevc-opengop.mp4", v=x265("open-gop=1:keyint=20:bframes=4"), a=AAC),
    case("hevc-slices.mp4", v=x265("slices=2:pools=2"), a=AAC, s="640x360"),
    case("hevc-nowpp.mp4", v=x265("wpp=0"), a=AAC),
    case("hevc-weightb.mp4", v=x265("weightb=1:ref=5:bframes=8"), a=AAC),
    case("hevc-ctu16.mp4", v=x265("ctu=16"), a=AAC),
    case("hevc-ctu32.mp4", v=x265("ctu=32:min-cu-size=16"), a=AAC),
    case("hevc-tskip.mp4", v=x265("tskip=1:rdoq-level=2"), a=AAC),
    case("hevc-scaling.mp4", v=x265("scaling-list=default"), a=AAC),
    case("hevc-aq.mp4", v=x265("aq-mode=3:qg-size=16"), a=AAC),
    case("hevc-crf45.mp4", v=x265("", "-crf", "45"), a=AAC),
    case("hevc-crf5.mp4", v=x265("", "-crf", "5"), a=AAC),
    case("hevc-hdr10.mkv",
         v=x265("hdr10=1:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:repeat-headers=1",
                                  pix="yuv420p10le"), a=AAC, tol="skip-color"),
    case("hevc-amp-rect.mp4", v=x265("rect=1:amp=1:max-merge=5:tu-intra-depth=3:tu-inter-depth=3"),
         a=AAC),
    case("hevc-hrd-aud.mkv", v=x265("hrd=1:aud=1:vbv-maxrate=800:vbv-bufsize=800:repeat-headers=1"),
         a=AAC),
    case("hevc-odd.mp4", v=x265(), a=AAC, s="426x240"),
    case("hevc-1080.mp4", v=x265(), a=AAC, s="1920x1080", d=1),
    # VP8 and VP9
    case("vp8-default.webm", v=["-c:v", "libvpx", "-pix_fmt", "yuv420p", "-b:v", "600k"],
         a=["-c:a", "libvorbis"]),
    case("vp8-altref.webm",
         v=["-c:v", "libvpx", "-pix_fmt", "yuv420p", "-b:v", "600k", "-auto-alt-ref", "1",
                               "-lag-in-frames", "16"], a=["-c:a", "libvorbis"]),
    case("vp8-parts.webm",
         v=["-c:v", "libvpx", "-pix_fmt", "yuv420p", "-b:v", "600k", "-slices", "4",
                              "-error-resilient", "default"], a=["-c:a", "libopus"]),
    case("vp8-sharp.webm",
         v=["-c:v", "libvpx", "-pix_fmt", "yuv420p", "-b:v", "200k", "-sharpness", "5"]),
    case("vp8-profile3.webm",
         v=["-c:v", "libvpx", "-pix_fmt", "yuv420p", "-b:v", "600k", "-profile:v", "3"]),
    case("vp8.ivf", v=["-c:v", "libvpx", "-pix_fmt", "yuv420p", "-b:v", "600k"]),
    case("vp9-default.webm", v=["-c:v", "libvpx-vp9", "-b:v", "600k"], a=["-c:a", "libopus"]),
    case("vp9-crf.webm", v=["-c:v", "libvpx-vp9", "-crf", "30", "-b:v", "0"],
         a=["-c:a", "libopus"]),
    case("vp9-2pass-like.webm",
         v=["-c:v", "libvpx-vp9", "-crf", "20", "-b:v", "0", "-row-mt", "1", "-tile-columns", "2",
                                   "-cpu-used", "2"], a=["-c:a", "libvorbis"], s="1280x720", d=1),
    case("vp9-realtime.webm",
         v=["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-b:v", "600k"],
         a=["-c:a", "libopus"]),
    case("vp9-lossless.webm", v=["-c:v", "libvpx-vp9", "-lossless", "1"]),
    case("vp9-10bit.webm", v=["-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p10le", "-b:v", "600k"]),
    case("vp9-444.webm", v=["-c:v", "libvpx-vp9", "-pix_fmt", "yuv444p", "-b:v", "600k"]),
    case("vp9-440.webm", v=["-c:v", "libvpx-vp9", "-pix_fmt", "yuv440p", "-b:v", "600k"]),
    case("vp9-odd.webm", v=["-c:v", "libvpx-vp9", "-b:v", "600k"], s="427x241"),
    case("vp9.mp4", v=["-c:v", "libvpx-vp9", "-b:v", "600k"], a=AAC),
    case("vp9-opus.mp4", v=["-c:v", "libvpx-vp9", "-b:v", "600k"], a=["-c:a", "libopus"]),
    case("vp9.ivf", v=["-c:v", "libvpx-vp9", "-b:v", "600k"]),
    # AV1 from the three common encoders
    case("av1-svt.mp4", v=["-c:v", "libsvtav1"], a=AAC),
    case("av1-svt.webm", v=["-c:v", "libsvtav1"], a=["-c:a", "libopus"]),
    case("av1-svt.mkv", v=["-c:v", "libsvtav1", "-preset", "6", "-crf", "30"],
         a=["-c:a", "libopus"]),
    case("av1-svt-10bit.mkv", v=["-c:v", "libsvtav1", "-pix_fmt", "yuv420p10le"],
         a=["-c:a", "libopus"]),
    case("av1-svt-grain.mkv", v=["-c:v", "libsvtav1", "-svtav1-params", "film-grain=8"]),
    case("av1-svt-screen.mkv", v=["-c:v", "libsvtav1", "-svtav1-params", "scm=1"]),
    case("av1-aom.mkv", v=["-c:v", "libaom-av1", "-cpu-used", "6", "-crf", "30"],
         a=["-c:a", "libopus"]),
    case("av1-aom-slow.mkv", v=["-c:v", "libaom-av1", "-cpu-used", "3", "-crf", "30"], d=1),
    case("av1-aom-realtime.webm",
         v=["-c:v", "libaom-av1", "-usage", "realtime", "-cpu-used", "8", "-b:v", "500k"]),
    case("av1-aom-tiles.mkv",
         v=["-c:v", "libaom-av1", "-cpu-used", "8", "-tiles", "2x2", "-crf", "35"], s="1280x720",
         d=1),
    case("av1-aom-444.mkv", v=["-c:v", "libaom-av1", "-cpu-used", "8", "-pix_fmt", "yuv444p"], d=1),
    case("av1-aom-mono.mkv", v=["-c:v", "libaom-av1", "-cpu-used", "8", "-pix_fmt", "gray"], d=1),
    case("av1-rav1e.mkv", v=["-c:v", "librav1e", "-speed", "8", "-qp", "100"],
         a=["-c:a", "libopus"]),
    case("av1.ivf", v=["-c:v", "libsvtav1"]),
    # MPEG-1/2
    case("mpeg2-default.mpg", v=["-c:v", "mpeg2video", "-b:v", "2M"], a=["-c:a", "mp2"],
         tol="idct"),
    case("mpeg2-dvd.vob", "-f", "vob",
         v=["-c:v", "mpeg2video", "-b:v", "3M", "-g", "15", "-bf", "2"], a=["-c:a", "ac3"],
         s="720x480", r="30000/1001", d=1, tol="idct"),
    case("mpeg2-interlaced.mpg",
         v=["-c:v", "mpeg2video", "-b:v", "4M", "-flags", "+ildct+ilme", "-bf", "2", "-top", "1"],
         a=["-c:a", "mp2"], tol="idct"),
    case("mpeg2-altscan.ts",
         v=["-c:v", "mpeg2video", "-b:v", "4M", "-flags", "+ildct+ilme", "-alternate_scan", "1",
                                "-non_linear_quant", "1", "-intra_vlc", "1", "-dc", "10", "-qmax",
                                "28", "-pix_fmt", "yuv420p"], a=["-c:a", "mp2"], tol="idct"),
    case("mpeg2-422.ts", v=["-c:v", "mpeg2video", "-pix_fmt", "yuv422p", "-b:v", "6M"],
         a=["-c:a", "mp2"], tol="idct"),
    case("mpeg2.m2v", v=["-c:v", "mpeg2video", "-b:v", "2M"], tol="idct"),
    case("mpeg2.mkv", v=["-c:v", "mpeg2video", "-b:v", "2M"], a=["-c:a", "ac3"], tol="idct"),
    case("mpeg1-default.mpg", v=["-c:v", "mpeg1video", "-b:v", "1.2M"], a=["-c:a", "mp2"],
         tol="idct"),
    case("mpeg1.m1v", v=["-c:v", "mpeg1video", "-b:v", "1.2M", "-bf", "2"], tol="idct"),
    # MPEG-4 Part 2, H.263 and their relatives in the files of their time
    case("mpeg4-xvid.avi", v=[*XVID, "-bf", "2"], a=MP3, tol="idct"),
    case("mpeg4-packed.avi", v=[*XVID, "-bf", "2", "-flags", "+qpel", "-gmc", "1", "-trellis", "1"],
         a=MP3, tol="idct"),
    case("mpeg4-xvid.mkv", v=[*XVID, "-bf", "3"], a=MP3, tol="idct"),
    case("mpeg4-odd.avi", v=XVID, a=MP3, s="338x190", tol="idct"),
    case("mpeg4-default.mp4", v=PART2, a=AAC, tol="idct"),
    case("mpeg4-asp.mp4", v=[*PART2, "-bf", "2", "-flags", "+qpel+mv4+aic", "-mpeg_quant", "1"],
         a=AAC, tol="idct"),
    case("mpeg4-interlaced.mkv", v=[*PART2, "-bf", "2", "-flags", "+ildct+ilme", "-top", "1"],
         a=AAC, tol="idct"),
    case("mpeg4-packets.ts", v=[*PART2, "-ps", "400", "-data_partitioning", "1"], a=["-c:a", "mp2"],
         tol="idct"),
    case("mpeg4.mov", v=PART2, a=AAC, tol="idct"),
    case("mpeg4.m4v", v=[*PART2, "-bf", "1"], tol="idct"),
    case("mpeg4-phone.3gp", v=PART2, a=AAC, s="176x144", r=15, tol="idct"),
    case("div3.avi", v=["-c:v", "msmpeg4", "-b:v", "1M"], a=MP3, tol="idct"),
    case("div3.mkv", v=["-c:v", "msmpeg4", "-b:v", "1M"], a=MP3, tol="idct"),
    case("mp42.avi", v=["-c:v", "msmpeg4v2", "-b:v", "1M"], a=MP3, tol="idct"),
    case("wmv1.avi", v=["-c:v", "wmv1", "-b:v", "1M"], a=MP3, tol="idct"),
    case("wmv2.mkv", v=["-c:v", "wmv2", "-b:v", "1M"], a=MP3, tol="idct"),
    case("h263.3gp", v=["-c:v", "h263", "-b:v", "200k"], a=AAC, s="176x144", r=15, tol="idct"),
    case("h263p.avi", v=["-c:v", "h263p", "-b:v", "1M", "-umv", "1", "-flags", "+mv4+loop"], a=MP3,
         tol="idct"),
    case("spark.flv", v=["-c:v", "flv", "-b:v", "1M"], a=MP3, rate=44100, tol="idct"),
    # Windows Media video
    case("wmv1.wmv", v=["-c:v", "wmv1", "-b:v", "1M"], a=["-c:a", "wmav2"], tol="idct"),
    case("wmv2.wmv", v=["-c:v", "wmv2", "-b:v", "1M"], a=["-c:a", "wmav2"], tol="idct"),
    case("wmv2-low.wmv", v=["-c:v", "wmv2", "-b:v", "200k"], a=["-c:a", "wmav1"], tol="idct"),
    # Motion JPEG
    case("mjpeg.avi", v=["-c:v", "mjpeg", "-q:v", "3"], a=["-c:a", "pcm_s16le"], tol="idct"),
    case("mjpeg-422.avi", v=["-c:v", "mjpeg", "-pix_fmt", "yuvj422p", "-q:v", "3"],
         a=["-c:a", "pcm_s16le"], tol="idct"),
    case("mjpeg-444.mov", v=["-c:v", "mjpeg", "-pix_fmt", "yuvj444p", "-q:v", "3"],
         a=["-c:a", "pcm_s16le"], tol="idct"),
    case("mjpeg.mkv", v=["-c:v", "mjpeg", "-q:v", "3"], a=["-c:a", "aac"], tol="idct"),
    case("mjpeg-optimal.avi", v=["-c:v", "mjpeg", "-huffman", "optimal", "-q:v", "3"],
         a=["-c:a", "libmp3lame"], tol="idct"),
    # Ogg, and lossless pictures
    case("theora.ogv", v=["-c:v", "libtheora", "-q:v", "6"], a=["-c:a", "libvorbis"]),
    case("theora-default.ogv", v=["-c:v", "libtheora"], a=["-c:a", "libvorbis"], s="350x246"),
    case("theora-low.ogv", v=["-c:v", "libtheora", "-b:v", "90k", "-g", "250"],
         a=["-c:a", "libopus"], d=4),
    case("theora-422.ogv", v=["-c:v", "libtheora", "-pix_fmt", "yuv422p", "-q:v", "8"],
         a=["-c:a", "flac"]),
    case("theora-444.ogv", v=["-c:v", "libtheora", "-pix_fmt", "yuv444p", "-q:v", "10"]),
    case("theora.mkv", v=["-c:v", "libtheora", "-q:v", "6"], a=["-c:a", "libvorbis"]),
    case("theora.avi", v=["-c:v", "libtheora", "-q:v", "6"]),
    case("vp8.ogv",
         v=["-c:v", "libvpx", "-pix_fmt", "yuv420p", "-b:v", "1M", "-auto-alt-ref", "1",
                       "-lag-in-frames", "16"], a=["-c:a", "libvorbis"]),
    case("ffv1.mkv", v=["-c:v", "ffv1", "-level", "3"], a=["-c:a", "flac"]),
    case("ffv1-10.mkv", v=["-c:v", "ffv1", "-level", "3", "-pix_fmt", "yuv422p10le"]),
    case("ffv1-1.avi", v=["-c:v", "ffv1", "-level", "1"], a=["-c:a", "pcm_s16le"]),
    case("ffv1-rgb.mkv", v=["-c:v", "ffv1", "-level", "3", "-pix_fmt", "bgr0"]),
    case("huffyuv.avi", v=["-c:v", "huffyuv"], a=["-c:a", "pcm_s16le"]),
    case("huffyuv-rgb.avi", v=["-c:v", "huffyuv", "-pix_fmt", "bgr24"]),
    case("ffvhuff.avi", v=["-c:v", "ffvhuff", "-pix_fmt", "yuv420p"], a=["-c:a", "pcm_s16le"]),
    case("ffvhuff.mkv", v=["-c:v", "ffvhuff", "-pix_fmt", "yuv444p"]),
    # Cameras and editing systems
    *(case(f"prores-{n}.mov", v=["-c:v", "prores_ks", "-profile:v", str(i), "-pix_fmt", pix],
           a=PCM16)
      for i,
          (n, pix) in enumerate([("proxy", "yuv422p10le"), ("lt", "yuv422p10le"),
                                    ("422", "yuv422p10le"),
                                    ("hq", "yuv422p10le"), ("4444", "yuv444p10le"),
                                        ("xq", "yuv444p10le")])),
    case("prores-alpha.mov", v=["-c:v", "prores_ks", "-profile:v", "4", "-pix_fmt", "yuva444p10le"],
         tol="alpha"),
    case("prores-interlaced.mov",
         v=["-vf", "setfield=tff", "-flags", "+ildct", "-c:v", "prores_ks"], a=PCM16, s="720x576"),
    case("prores-odd.mkv", v=["-c:v", "prores_ks", "-profile:v", "3"], a=PCM16, s="426x238"),
    case("prores-small-slices.mov", v=["-c:v", "prores_ks", "-mbs_per_slice", "1"], a=PCM16),
    case("prores.mxf", v=["-c:v", "prores_ks", "-profile:v", "3"], a=PCM24, s="1280x720", d=1),
    *(case(f"dnxhr-{n}.{ext}", v=["-c:v", "dnxhd", "-profile:v", "dnxhr_" + n, "-pix_fmt", pix],
           a=PCM16, s="640x360")
      for n, ext,
          pix in [("lb", "mov", "yuv422p"), ("sq", "mxf", "yuv422p"), ("hq", "mkv", "yuv422p"),
                          ("444", "mov", "yuv444p10le")]),
    case("dnxhd-120.mov", v=["-c:v", "dnxhd", "-b:v", "120M", "-pix_fmt", "yuv422p"], a=PCM16,
         s="1920x1080", d=1),
    case("dnxhd-185x.mxf", v=["-c:v", "dnxhd", "-b:v", "185M", "-pix_fmt", "yuv422p10le"], a=PCM24,
         s="1920x1080", d=1),
    case("dnxhd-interlaced.mov",
         v=["-vf", "setfield=tff", "-flags", "+ildct", "-c:v", "dnxhd", "-b:v", "120M", "-pix_fmt",
                                    "yuv422p"], a=PCM16, s="1920x1080", d=1),
    case("dnxhd-720.dnxhd", v=["-c:v", "dnxhd", "-b:v", "90M", "-pix_fmt", "yuv422p"], s="1280x720",
         r=50, d=1),
    case("dv-pal.dv", v=["-c:v", "dvvideo", "-pix_fmt", "yuv420p"], a=PCM16, s="720x576"),
    case("dv-ntsc.dv", v=["-c:v", "dvvideo", "-pix_fmt", "yuv411p"], a=PCM16, s="720x480",
         r="30000/1001"),
    case("dv50.mov", v=["-c:v", "dvvideo", "-pix_fmt", "yuv422p"], a=PCM16, s="720x576"),
    case("dv-type2.avi", v=["-c:v", "dvvideo", "-pix_fmt", "yuv420p"], a=PCM16, s="720x576"),
    case("dv.mxf", v=["-c:v", "dvvideo", "-pix_fmt", "yuv420p"], a=PCM16, s="720x576"),
    case("dvcprohd-1080.mov", v=["-c:v", "dvvideo", "-pix_fmt", "yuv422p"], a=PCM16, s="1440x1080",
         d=1, tol="709"),
    case("dvcprohd-720.mov", v=["-c:v", "dvvideo", "-pix_fmt", "yuv422p"], a=PCM16, s="960x720",
         r="60000/1001", d=1, tol="709"),
    case("mpeg2-long.mxf",
         v=["-c:v", "mpeg2video", "-pix_fmt", "yuv422p", "-b:v", "20M", "-bf", "2", "-g", "12"],
         a=PCM24, s="1280x720", tol="idct"),
    case("h264.mxf", v=["-c:v", "libx264", "-pix_fmt", "yuv422p10le", "-bf", "2"], a=PCM24,
         s="1280x720"),
    case("imx50.mxf", "-f", "mxf_d10",
         v=["-vf", "setfield=tff", "-c:v", "mpeg2video", "-pix_fmt", "yuv422p", "-b:v", "50M",
        "-minrate", "50M", "-maxrate", "50M",
         "-bufsize", "2000000", "-rc_init_occupancy", "2000000", "-g", "0", "-flags",
             "+ildct+low_delay", "-dc", "10", "-non_linear_quant", "1", "-intra_vlc", "1", "-ps",
             "1",
         "-qmin", "1", "-qmax", "12"], a=PCM16, s="720x608", tol="idct"),
    case("opatom-dnxhd.mxf", "-f", "mxf_opatom",
         v=["-c:v", "dnxhd", "-b:v", "120M", "-pix_fmt", "yuv422p"], s="1920x1080", d=1),
    case("opatom-mpeg2.mxf", "-f", "mxf_opatom",
         v=["-c:v", "mpeg2video", "-pix_fmt", "yuv422p", "-b:v", "50M", "-g", "1"], s="1280x720",
         tol="idct"),
    case("opatom-sound.mxf", "-f", "mxf_opatom", "-ac", "1", a=PCM16),
    # Audio only
    case("aac.m4a", a=AAC),
    case("aac-44.m4a", a=AAC, rate=44100),
    case("aac.aac", a=AAC),
    case("aac-mono.m4a", "-ac", "1", a=AAC),
    case("aac-51.m4a", a=AAC, ch="5.1"),
    case("aac-71.m4a", a=AAC, ch="7.1"),
    case("aac-51.aac", a=AAC, ch="5.1"),
    case("aac-22.m4a", a=AAC, rate=22050),
    case("aac-32.m4a", a=AAC, rate=32000),
    case("aac-96.m4a", a=AAC, rate=96000),
    case("aac-main-like.mka", a=[*AAC, "-aac_coder", "twoloop", "-b:a", "320k"]),
    case("aac-tns-is.m4a",
         a=[*AAC, "-aac_tns", "1", "-aac_is", "1", "-aac_pns", "0", "-b:a", "64k"]),
    case("aac-m4b-video.m4a", a=AAC, d=8),
    case("mp3-default.mp3", a=["-c:a", "libmp3lame"]),
    case("mp3-v0.mp3", a=["-c:a", "libmp3lame", "-q:a", "0"]),
    case("mp3-64.mp3", a=["-c:a", "libmp3lame", "-b:a", "64k"]),
    case("mp3-320.mp3", a=["-c:a", "libmp3lame", "-b:a", "320k"]),
    case("mp3-mono.mp3", "-ac", "1", a=["-c:a", "libmp3lame"]),
    case("mp3-22.mp3", a=["-c:a", "libmp3lame"], rate=22050),
    case("mp3-8.mp3", a=["-c:a", "libmp3lame"], rate=8000),
    case("mp3-shine.mp3", a=["-c:a", "libshine"]),
    case("mp3-tagged.mp3", "-metadata", "title=Bear", "-id3v2_version", "4", "-write_id3v1", "1",
         a=["-c:a", "libmp3lame"]),
    case("mp3.mkv", a=["-c:a", "libmp3lame"]),
    case("mp2.mp2", a=["-c:a", "mp2"]),
    case("mp2-two.mp2", a=["-c:a", "libtwolame", "-b:a", "192k"]),
    case("mp2-joint.mp2", a=["-c:a", "libtwolame", "-mode", "joint_stereo", "-b:a", "128k"]),
    case("mp2-mono.mp2", "-ac", "1", a=["-c:a", "mp2", "-b:a", "96k"]),
    case("alac.m4a", a=["-c:a", "alac"]),
    case("alac-24.m4a", a=["-c:a", "alac", "-sample_fmt", "s32p"], rate=96000),
    case("alac-mono.m4a", "-ac", "1", a=["-c:a", "alac"]),
    case("alac-51.m4a", a=["-c:a", "alac"], ch="5.1"),
    case("alac.mka", a=["-c:a", "alac"]),
    case("h264-alac.mkv", v=x264(), a=["-c:a", "alac"]),
    case("flac.flac", a=["-c:a", "flac"]),
    case("flac-24.flac", a=["-c:a", "flac", "-sample_fmt", "s32"]),
    case("flac-96.flac", a=["-c:a", "flac"], rate=96000),
    case("flac-51.flac", a=["-c:a", "flac"], ch="5.1"),
    case("flac-max.flac", a=["-c:a", "flac", "-compression_level", "12", "-lpc_type", "cholesky"]),
    case("flac.oga", a=["-c:a", "flac"]),
    case("flac.mka", a=["-c:a", "flac"]),
    case("flac.mp4", "-strict", "-2", a=["-c:a", "flac"]),
    case("opus.opus", a=["-c:a", "libopus"]),
    case("opus-51.opus", a=["-c:a", "libopus"], ch="5.1"),
    case("opus-voip.opus", a=["-c:a", "libopus", "-application", "voip", "-b:a", "16k"]),
    case("opus-60ms.opus", a=["-c:a", "libopus", "-frame_duration", "60"]),
    case("opus.webm", a=["-c:a", "libopus"]),
    case("vorbis.ogg", a=["-c:a", "libvorbis"]),
    case("vorbis-q0.ogg", a=["-c:a", "libvorbis", "-q:a", "0"]),
    case("vorbis-q10.ogg", a=["-c:a", "libvorbis", "-q:a", "10"]),
    case("vorbis-51.ogg", a=["-c:a", "libvorbis"], ch="5.1"),
    case("vorbis-mono.ogg", "-ac", "1", a=["-c:a", "libvorbis"]),
    case("vorbis.mka", a=["-c:a", "libvorbis"]),
    case("ac3.ac3", a=["-c:a", "ac3"]),
    case("ac3-51.ac3", a=["-c:a", "ac3", "-b:a", "448k"], ch="5.1"),
    case("ac3-low.ac3", a=["-c:a", "ac3", "-b:a", "96k"]),
    case("eac3.eac3", a=["-c:a", "eac3"]),
    case("eac3-51.eac3", a=["-c:a", "eac3", "-b:a", "384k"], ch="5.1"),
    case("dts.dts", a=DTS),
    case("dts-51.dts", a=DTS, ch="5.1(side)"),
    case("dts-50.dts", a=DTS, ch="5.0(side)"),
    case("dts-quad.dts", a=DTS, ch="quad(side)"),
    case("dts-mono.dts", "-ac", "1", a=DTS),
    case("dts-44.dts", a=DTS, rate=44100),
    case("dts-32.dts", a=DTS, rate=32000),
    case("dts-22.dts", a=[*DTS, "-b:a", "320k"], rate=22050),
    case("dts-8.dts", a=[*DTS, "-b:a", "128k"], rate=8000),
    case("dts-low.dts", a=[*DTS, "-b:a", "768k"], ch="5.1(side)"),
    case("dts-high.dts", a=[*DTS, "-b:a", "3840k"], ch="5.1(side)"),
    case("dts.mka", a=DTS),
    case("dts-51.mka", a=DTS, ch="5.1(side)"),
    case("dts-51.m4a", "-f", "mp4", a=DTS, ch="5.1(side)"),
    case("dts.mov", a=DTS),
    case("dts.wav", a=DTS),
    case("dts-51.wav", a=DTS, ch="5.1(side)"),
    case("dts-51.ts", a=DTS, ch="5.1(side)"),
    case("h264-dts.mkv", v=x264(), a=DTS, ch="5.1(side)"),
    case("h264-dts.mp4", v=x264(), a=DTS, ch="5.1(side)"),
    case("h264-dts.ts", v=x264(), a=DTS),
    case("h264-dts.m2ts", v=x264(), a=DTS, ch="5.1(side)"),
    case("h264-dts.avi", v=x264("bframes=0"), a=DTS),
    case("mpeg2-dts.vob", "-f", "vob",
         v=["-c:v", "mpeg2video", "-b:v", "3M", "-g", "15", "-bf", "2"], a=DTS, s="720x480",
         r="30000/1001", d=1, tol="idct", ch="5.1(side)"),
    case("wmav1.wma", a=["-c:a", "wmav1"]),
    case("wmav2.wma", a=["-c:a", "wmav2"]),
    case("wmav2-44.wma", a=["-c:a", "wmav2", "-b:a", "192k"], rate=44100),
    case("wav16.wav", a=["-c:a", "pcm_s16le"]),
    case("wav24.wav", a=["-c:a", "pcm_s24le"]),
    case("wav32f.wav", a=["-c:a", "pcm_f32le"]),
    case("wav8.wav", a=["-c:a", "pcm_u8"]),
    case("wav-51.wav", a=["-c:a", "pcm_s16le"], ch="5.1"),
    case("wav-alaw.wav", a=["-c:a", "pcm_alaw"]),
    case("wav64.wav", a=["-c:a", "pcm_f64le"]),
    case("rf64.wav", "-rf64", "always", a=["-c:a", "pcm_s16le"]),
    case("wav-mp3.wav", a=["-c:a", "libmp3lame"]),
    case("aiff16.aiff", a=["-c:a", "pcm_s16be"]),
    case("aiff24.aif", "-f", "aiff", a=["-c:a", "pcm_s24be"]),
    case("aifc-sowt.aifc", "-f", "aiff", a=["-c:a", "pcm_s16le"]),
    case("aiff-51.aiff", a=["-c:a", "pcm_s16be"], ch="5.1"),
    case("aiff-f32.aifc", "-f", "aiff", a=["-c:a", "pcm_f32be"]),
    case("au.au", a=["-c:a", "pcm_s16be"]),
    case("au-mulaw.au", a=["-c:a", "pcm_mulaw"]),
    case("wav-71.wav", a=["-c:a", "pcm_s24le"], ch="7.1"),
    case("wav-u32.wav", a=["-c:a", "pcm_s32le"]),
    case("wav-mulaw.wav", a=["-c:a", "pcm_mulaw"]),
    case("wav-adpcm-ms.wav", a=["-c:a", "adpcm_ms"]),
    case("wav-adpcm-ima.wav", a=["-c:a", "adpcm_ima_wav"]),
    case("wav-adpcm-mono.wav", "-ac", "1", a=["-c:a", "adpcm_ima_wav"], rate=22050),
    case("wav-ac3.wav", a=["-c:a", "ac3"]),
    case("wav-mp2.wav", a=["-c:a", "mp2"]),
    case("wav-w64.w64", a=["-c:a", "pcm_s16le"]),
    case("aiff-f64.aifc", "-f", "aiff", a=["-c:a", "pcm_f64be"]),
    case("aiff-alaw.aifc", "-f", "aiff", a=["-c:a", "pcm_alaw"]),
    case("aiff-mulaw.aifc", "-f", "aiff", a=["-c:a", "pcm_mulaw"]),
    case("aiff8.aiff", a=["-c:a", "pcm_s8"]),
    case("aiff32.aiff", a=["-c:a", "pcm_s32be"]),
    case("aiff-ima4.aifc", "-f", "aiff", a=["-c:a", "adpcm_ima_qt"]),
    case("au-51.au", a=["-c:a", "pcm_s24be"], ch="5.1"),
    case("au-f32.au", a=["-c:a", "pcm_f32be"]),
    case("pcm.mov", a=["-c:a", "pcm_s24le"]),
    case("pcm-51.mka", a=["-c:a", "pcm_s24le"], ch="5.1"),
    # Raw and still
    case("raw420.y4m", v=["-c:v", "wrapped_avframe", "-pix_fmt", "yuv420p"]),
    case("raw422.y4m", v=["-pix_fmt", "yuv422p"]),
    case("raw444.y4m", v=["-pix_fmt", "yuv444p"]),
    case("raw420p10.y4m", "-strict", "-1", v=["-pix_fmt", "yuv420p10le"]),
    case("raw411.y4m", v=["-pix_fmt", "yuv411p"]),
    case("rawbgr.avi", v=["-c:v", "rawvideo", "-pix_fmt", "bgr24"], a=["-c:a", "pcm_s16le"]),
    case("rawi420.avi", v=["-c:v", "rawvideo", "-pix_fmt", "yuv420p"]),
    case("rawyuyv.avi", v=["-c:v", "rawvideo", "-pix_fmt", "yuyv422"]),
    case("raw422p10.y4m", "-strict", "-1", v=["-pix_fmt", "yuv422p10le"]),
    case("raw444p12.y4m", "-strict", "-1", v=["-pix_fmt", "yuv444p12le"]),
    case("rawnv12.avi", v=["-c:v", "rawvideo", "-pix_fmt", "nv12"]),
    case("rawuyvy.avi", v=["-c:v", "rawvideo", "-pix_fmt", "uyvy422"]),
    case("rawv210.avi", v=["-c:v", "v210"]),
    case("rawbgra.avi", v=["-c:v", "rawvideo", "-pix_fmt", "bgra"]),
    case("still.jpg", "-frames:v", "1", v=["-c:v", "mjpeg", "-q:v", "2"], tol="idct"),
    case("still-422.jpg", "-frames:v", "1",
         v=["-c:v", "mjpeg", "-pix_fmt", "yuvj422p", "-huffman", "optimal"], tol="idct",
         s="333x215"),
    case("still-444.jpg", "-frames:v", "1", v=["-c:v", "mjpeg", "-pix_fmt", "yuvj444p"], tol="idct",
         s="333x215"),
    case("still.png", "-frames:v", "1", v=["-c:v", "png"]),
    case("still16.png", "-frames:v", "1", v=["-c:v", "png", "-pix_fmt", "rgb48be"]),
    case("still.bmp", "-frames:v", "1", v=["-c:v", "bmp"]),
    case("still32.bmp", "-frames:v", "1", v=["-c:v", "bmp", "-pix_fmt", "bgra"]),
    case("anim.gif", v=["-c:v", "gif"], r=10),
]


def run(args, **kw):
    return sp.run(args, capture_output=True, **kw)


def generate(c, path):
    cmd = ["ffmpeg", "-nostdin", "-loglevel", "error", "-y"]
    n = 0
    if c["v"]:
        cmd += ["-f", "lavfi", "-i", VIDEO.format(s=c["s"], r=c["r"], d=c["d"], h=c["d"] / 2)]
        n = 1
    if c["a"]:
        src = SOUND.format(rate=c["rate"], d=c["d"])
        if c["ch"]:
            channels = {"quad": 4, "5.0": 5, "5.1": 6, "7.1": 8}[c["ch"].split("(")[0]]
            tones = "|".join(f"0.2*sin(2*PI*{300 + 170 * i}*t)" for i in range(channels))
            src = f"aevalsrc='{tones}':c={c['ch']}:s={c['rate']}:d={c['d']}"
        cmd += ["-f", "lavfi", "-i", src]
    if c["v"]:
        cmd += ["-map", "0:v", *c["v"]]
    if c["a"]:
        cmd += ["-map", f"{n}:a", *c["a"]]
    cmd += ["-threads", "2", *c["args"], str(path)]
    p = run(cmd)
    return None if p.returncode == 0 else p.stderr.decode(errors="replace").strip()[-300:]


def reference(path, info, tmp, matrix="auto"):
    """Decode with FFmpeg into the player's output format."""
    out = {}
    if info.get("w"):
        q = json.loads(run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
                            "stream=codec_name,pix_fmt,color_range,color_space,width,height", "-of",
                                "json", str(path)]).stdout)
        s = (q.get("streams") or [{}])[0]
        out["pix"] = s.get("pix_fmt", "")
        filters = (
            "scale=flags=neighbor+accurate_rnd+full_chroma_int:in_color_matrix="
            + matrix + ",format=rgb24"
        )
        # Several threads give FFmpeg wrong B pictures of interlaced MPEG-4.
        alone = ["-threads", "1"] if s.get("codec_name") == "mpeg4" else []
        p = run(["ffmpeg", "-nostdin", "-v", "error", *alone, "-i", str(path), "-map", "0:v:0",
                 "-fps_mode", "passthrough",
                 "-vf", filters, "-f", "rawvideo", str(tmp)])
        out["video_error"] = p.stderr.decode(errors="replace")[-200:]
    return out


def compare_video(path, result, ref, rgb, tolerance):
    if not result["w"]:
        return ["no picture"]
    problems = []
    # DV of high definition has no mark of its colours, which SMPTE ST 370 sets.
    reference(path, result, ref, "bt709" if tolerance == "709" else "auto")
    size = result["w"] * result["h"] * 3
    a = np.fromfile(rgb, np.uint8)
    b = np.fromfile(ref, np.uint8)
    na, nb = a.size // size, b.size // size
    if na != nb or b.size % size:
        problems.append(f"{na} frames, reference has {b.size / size:g}")
    worst = 99.0
    for i in range(min(na, nb)):
        e = a[i * size:(i + 1) * size].astype(np.int32) - b[i * size:(i + 1) * size]
        mse = float(np.mean(e * e))
        psnr = 99.0 if mse == 0 else 10 * np.log10(65025 / mse)
        if psnr < worst:
            worst, result["worst_frame"] = psnr, i
    result["psnr"] = round(worst, 1)
    if tolerance != "skip-color" and worst < 38:
        problems.append(f"picture differs from frame {result['worst_frame']} ({worst:.1f} dB)")
    return problems


def compare_audio(path, result, pcm):
    if not result["samples"]:
        return ["no sound"]
    problems = []
    # The player scales a downmix so that it cannot clip, which is also
    # FFmpeg's behaviour for integer output but not for float output.
    layout = ["-af", "aresample=rematrix_maxval=1", "-ac", "2"]
    p = run(["ffmpeg", "-nostdin", "-v", "error", "-i", str(path), "-map", "0:a:0", *layout,
             "-ar", str(result["rate"]), "-f", "f32le", "-"])
    b = np.frombuffer(p.stdout, np.float32).reshape(-1, 2)
    a = np.fromfile(pcm, np.float32).reshape(-1, 2)
    corr, lag, gain = align(a, b)
    result.update(corr=round(corr, 4), lag=lag, gain=round(gain, 3))
    if corr < 0.985:
        problems.append(f"sound differs (correlation {corr:.3f})")
    if abs(len(a) - len(b)) > result["rate"] * 0.12:
        problems.append(f"{len(a)} samples, reference has {len(b)}")
    return problems


def compare(c, folder):
    path = c.get("path") or folder / c["name"]
    result = dict(name=c["name"], ok=False)
    error = None if c.get("path") else generate(c, path)
    if error:
        return dict(result, skipped="encoder: " + error)
    # Files from different folders may share a name.
    stem = f"{abs(hash(str(path)))}-{path.name}"
    rgb, pcm, ref = (folder / (stem + ext) for ext in (".rgb", ".f32", ".ref"))
    try:
        p = run([str(EXE), str(path), str(rgb), str(pcm)], timeout=400)
    except sp.TimeoutExpired:
        return dict(result, error="timed out")
    if p.returncode or not p.stdout:
        return dict(result, error="crashed: " + p.stderr.decode(errors="replace")[-300:])
    info = json.loads(p.stdout)
    result.update(info)
    problems = [info["error"]] if info["error"] else []
    if c["v"] and not info["error"]:
        problems.extend(compare_video(path, result, ref, rgb, c["tol"]))
    if c["a"] and not info["error"]:
        problems.extend(compare_audio(path, result, pcm))
    for f in (rgb, pcm, ref):
        f.unlink(missing_ok=True)
    result["ok"] = not problems
    if problems:
        result["error"] = "; ".join(problems)
    return result


def kinds(path):
    """Which streams of an existing file have to be compared."""
    p = run(["ffprobe", "-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0",
             str(path)])
    found = p.stdout.decode()
    return dict(v="video" in found, a="audio" in found)


def align(a, b):
    """Best correlation of the two signals within 4096 samples, and its lag."""
    if not len(a) or not len(b):
        return 0.0, 0, 0.0
    if not a.any() and not b.any():
        return 1.0, 0, 1.0
    if min(len(a), len(b)) < 8192:
        a, b = (np.pad(v, ((0, max(0, 8192 - len(v))), (0, 0))) for v in (a, b))
    n = min(len(a), len(b), 1 << 17)
    x, y = a[:n], b[:n]
    size = 2 * n
    cross = sum(np.fft.irfft(np.fft.rfft(x[:, i], size) * np.conj(np.fft.rfft(y[:, i], size)),
                             size) for i in (0, 1))
    lags = np.concatenate([cross[:4097], cross[-4096:]])
    k = int(np.argmax(lags))
    lag = k if k <= 4096 else k - 8193
    if lag > 0:
        x, y = x[lag:], y[:len(y) - lag]
    elif lag < 0:
        x, y = x[:len(x) + lag], y[-lag:]
    den = float(np.sqrt(np.sum(x * x) * np.sum(y * y))) or 1.0
    return float(np.sum(x * y) / den), lag, float(np.sqrt(np.sum(x * x) / (np.sum(y * y) or 1)))


REFERENCE = Path(__file__).resolve().parents[1] / "data/baselines/compat.json"


def print_results(results, expected=None):
    for r in results:
        state = "skip" if r.get("skipped") else "ok  " if r["ok"] else "FAIL"
        note = r.get("skipped") or r.get("error") or ""
        quality = " ".join(f"{k}={r[k]}" for k in ("psnr", "corr", "lag", "gain") if k in r)
        print(f"{state} {r['name']:28} {quality}  {note}")
    failed = not results or any(
        not r["ok"] or r.get("skipped") for r in results
    )
    if expected is not None:
        missing = Counter(expected) - Counter(r["name"] for r in results)
        for name, count in missing.items():
            print(f"FAIL missing reference case {name} ({count})")
        failed = failed or bool(missing)
    print(f"\n{sum(r['ok'] for r in results)} of {len(results)} play correctly")
    return bool(failed)


def main():
    args = sys.argv[1:]
    dest = None
    if "--json" in args:
        i = args.index("--json")
        dest = args[i + 1]
        del args[i:i + 2]
    sp.run(["cargo", "build", "--release", "--locked", "--quiet", "--example", "survey"],
           check=True)
    files = [Path(a) for a in args if Path(a).is_file()]
    args = [a for a in args if not Path(a).is_file()]
    cases = [c for c in CASES if any(w in c["name"] for w in args) or not (args or files)]
    cases += [dict(case(f.name, tol="idct") | kinds(f), path=f.resolve()) for f in files]
    jobs = int(os.environ.get("JOBS") or os.cpu_count())
    with tempfile.TemporaryDirectory() as folder, ThreadPoolExecutor(jobs) as pool:
        results = list(pool.map(lambda c: compare(c, Path(folder)), cases))
    expected = None if args or files else json.loads(REFERENCE.read_text())
    failed = print_results(results, expected)
    if dest:
        Path(dest).write_text(json.dumps(results, indent=1))
    return bool(failed)


if __name__ == "__main__":
    sys.exit(main())

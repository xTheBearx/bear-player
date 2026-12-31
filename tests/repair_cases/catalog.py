"""Recording presets used by the repair regression groups."""


def x265(preset="ultrafast", pixels="yuv420p", params="log-level=error"):
    return [
        "-c:v", "libx265", "-preset", preset,
        "-pix_fmt", pixels, "-x265-params", params,
    ]


X264 = ["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"]
X265 = x265()
AAC = ["-c:a", "aac"]
CASES = {
    "avc-aac.mp4": [*X264, *AAC],
    "avc-mono.mp4": [*X264, *AAC, "-ac", "1"],
    "avc-bframes.mov": [
        *X264,
        "-bf",
        "4",
        "-x264-params",
        "b-pyramid=normal:ref=4:slices=3",
        *AAC,
        "-ac",
        "6",
    ],
    "avc-fields.mp4": [
        *X264, "-flags", "+ildct+ilme", "-x264-params", "interlaced=1", *AAC,
    ],
    "avc-pcm.mov": [*X264, "-bf", "0", "-c:a", "pcm_s16le"],
    "avc-pcm24.mov": [*X264, "-c:a", "pcm_s24be", "-ac", "2"],
    "avc-alac.mov": [*X264, "-c:a", "alac"],
    "avc-mp3.mp4": [*X264, "-c:a", "libmp3lame"],
    "avc-ac3.mp4": [*X264, "-c:a", "ac3"],
    "avc-silent.mp4": [*X264, "-an"],
    "avc-timecode.mov": [*X264, "-timecode", "01:00:00:00", *AAC],
    "hevc-aac.mp4": [*X265, *AAC],
    "hevc-pcm.mov": [
        *x265(pixels="yuv420p10le", params="log-level=error:bframes=3"),
        "-c:a",
        "pcm_s16le",
    ],
    "prores-pcm.mov": [
        "-c:v", "prores_ks", "-profile:v", "1", "-c:a", "pcm_s16le",
    ],
    "jpeg-pcm.mov": [
        "-c:v", "mjpeg", "-q:v", "5", "-pix_fmt", "yuvj420p",
        "-c:a", "pcm_s16le",
    ],
    "aac.m4a": ["-vn", *AAC],
    "alac.m4a": ["-vn", "-c:a", "alac"],
}
# Size, rate and options. Nothing in these files tells their settings.
BARE = ["-bsf:v", "filter_units=remove_types=6"]
BARE5 = ["-bsf:v", "filter_units=remove_types=39"]
SEARCH = {
    "avc-1080p25": ("1920x1080", 25, 48000, [*X264, *BARE, *AAC]),
    "avc-1080p30-medium": (
        "1920x1080",
        "30000/1001",
        48000,
        [
            "-c:v", "libx264", "-preset", "medium",
            "-pix_fmt", "yuv420p", *BARE, *AAC,
        ],
    ),
    "avc-720p60-44k": ("1280x720", 60, 44100, [*X264, *BARE, *AAC]),
    "avc-2160p24": (
        "3840x2160",
        24,
        48000,
        [
            "-c:v", "libx264", "-preset", "superfast",
            "-pix_fmt", "yuv420p", *BARE, *AAC,
        ],
    ),
    "avc-portrait-main": (
        "1080x1920", 30, 44100,
        [*X264, "-profile:v", "main", *BARE, *AAC],
    ),
    "avc-480p-baseline": (
        "640x480", 25, 48000,
        [*X264, "-profile:v", "baseline", *BARE, *AAC],
    ),
    "avc-480p-cavlc-high": (
        "640x480", 30, 48000,
        [*X264, "-x264-params", "cabac=0", *BARE, *AAC],
    ),
    "avc-720p-nob-bitrate": (
        "1280x720", 30, 48000,
        [*X264, "-bf", "0", "-b:v", "3M", *BARE, *AAC],
    ),
    "avc-720p-slow": (
        "1280x720",
        25,
        48000,
        [
            "-c:v", "libx264", "-preset", "slow",
            "-pix_fmt", "yuv420p", *BARE, *AAC,
        ],
    ),
    "avc-1080i": (
        "1920x1080",
        25,
        48000,
        [
            *X264, "-flags", "+ildct+ilme",
            "-x264-params", "interlaced=1", *BARE, *AAC,
        ],
    ),
    "avc-576i-slices": (
        "720x576",
        25,
        48000,
        [
            *X264, "-flags", "+ildct+ilme",
            "-x264-params", "interlaced=1:slices=4", *BARE, *AAC,
        ],
    ),
    "avc-odd-size": ("854x480", 30, 48000, [*X264, *BARE, *AAC]),
    "openh264-720p": (
        "1280x720",
        30,
        48000,
        [
            "-c:v", "libopenh264", "-pix_fmt", "yuv420p",
            "-b:v", "3M", *BARE, *AAC,
        ],
    ),
    "openh264-1080p-cabac": (
        "1920x1080",
        30,
        44100,
        [
            "-c:v",
            "libopenh264",
            "-pix_fmt",
            "yuv420p",
            "-b:v",
            "6M",
            "-coder",
            "cabac",
            *BARE,
            *AAC,
        ],
    ),
    "hevc-1080p25": ("1920x1080", 25, 48000, [*X265, *BARE5, *AAC]),
    "hevc-720p30-medium": (
        "1280x720",
        30,
        48000,
        [*x265("medium"), *BARE5, *AAC],
    ),
    "hevc-2160p24-10": (
        "3840x2160",
        24,
        48000,
        [*x265(pixels="yuv420p10le"), *BARE5, *AAC],
    ),
    "hevc-portrait-nowpp": (
        "1080x1920",
        30,
        44100,
        [*x265("fast", params="log-level=error:wpp=0"), *BARE5, *AAC],
    ),
    "hevc-480p-slow": (
        "640x480",
        25,
        48000,
        [*x265("slow"), *BARE5, *AAC],
    ),
    "kvazaar-720p": (
        "1280x720",
        30,
        48000,
        ["-c:v", "libkvazaar", "-pix_fmt", "yuv420p", *BARE5, *AAC],
    ),
    "kvazaar-720p-bare": (
        "1280x720",
        30,
        48000,
        [
            "-c:v",
            "libkvazaar",
            "-pix_fmt",
            "yuv420p",
            "-bsf:v",
            "filter_units=remove_types=32-34|39",
            *AAC,
        ],
    ),
    "avc-inband": (
        "1280x720",
        25,
        48000,
        [
            *X264,
            "-tag:v",
            "avc3",
            "-bsf:v",
            "filter_units=remove_types=6,dump_extra=freq=keyframe",
            *AAC,
        ],
    ),
    "hevc-inband": (
        "1280x720",
        25,
        48000,
        [
            *X265,
            "-tag:v",
            "hev1",
            "-bsf:v",
            "filter_units=remove_types=39,dump_extra=freq=keyframe",
            *AAC,
        ],
    ),
    "avc-told": (
        "1280x720",
        25,
        48000,
        ["-c:v", "libx264", "-preset", "slower", "-pix_fmt", "yuv420p", *AAC],
    ),
    "hevc-told": (
        "1280x720",
        25,
        48000,
        [
            *x265("slow"),
            "-bsf:v",
            "dump_extra=freq=keyframe,filter_units=remove_types=32-34",
            *AAC,
        ],
    ),
}
XVID = ["-c:v", "libxvid", "-bf", "2", "-g", "30", "-q:v", "4"]
DIVX3 = ["-c:v", "msmpeg4", "-g", "30", "-q:v", "4"]
# Such pictures do not say their size, so without the header only another file
# helps.
BLIND = {"divx3-mp3.avi"}
ISLANDS = {
    "avc-aac.mp4": [*X264, "-g", "30", *AAC],
    "avc-pcm.mov": [*X264, "-g", "25", "-c:a", "pcm_s16le"],
    "hevc-aac.mp4": [*X265, "-g", "30", *AAC],
    "avc-inband.mp4": [
        *X264,
        "-g",
        "30",
        "-tag:v",
        "avc3",
        "-bsf:v",
        "dump_extra=freq=keyframe",
        *AAC,
    ],
    "avc-aac.ts": [*X264, "-g", "30", *AAC],
    "mpeg2-ac3.ts": [
        "-c:v", "mpeg2video", "-q:v", "4", "-g", "15", "-c:a", "ac3",
    ],
    "mpeg2-mp2.mpg": [
        "-c:v", "mpeg2video", "-q:v", "4", "-g", "15", "-c:a", "mp2",
    ],
    "avc-aac.mkv": [*X264, "-g", "30", *AAC],
    "vp9-opus.webm": [
        "-c:v",
        "libvpx-vp9",
        "-deadline",
        "realtime",
        "-cpu-used",
        "8",
        "-b:v",
        "2M",
        "-g",
        "30",
        "-c:a",
        "libopus",
    ],
    "jpeg-pcm.avi": [
        "-c:v", "mjpeg", "-q:v", "5", "-pix_fmt", "yuvj420p",
        "-c:a", "pcm_s16le",
    ],
    "avc-mp3.avi": [*X264, "-g", "30", "-bf", "0", "-c:a", "libmp3lame"],
    "xvid-mp3.avi": [*XVID, "-c:a", "libmp3lame"],
    "xvid-front.avi": [*XVID, "-c:a", "libmp3lame"],
    "xvid-mp3.ts": [*XVID, "-c:a", "libmp3lame"],
    "divx3-mp3.avi": [*DIVX3, "-c:a", "libmp3lame"],
    "divx3-front.avi": [*DIVX3, "-c:a", "libmp3lame"],
    "divx3-torn.avi": [*DIVX3, "-c:a", "libmp3lame"],
    "avc-aac.flv": [*X264, "-g", "30", *AAC, "-ar", "44100"],
    "avc.h264": [*X264, "-g", "30", "-an"],
    "hevc.h265": [*X265, "-g", "30", "-an"],
    "mpeg2.m2v": ["-c:v", "mpeg2video", "-q:v", "4", "-g", "15", "-an"],
    "sound.mp3": ["-vn", "-c:a", "libmp3lame"],
    "sound.aac": ["-vn", *AAC],
    "sound.ac3": ["-vn", "-c:a", "ac3"],
}

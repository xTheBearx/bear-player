"""Default stream properties and encoder arguments for the survey."""


def case(name, *args, **options):
    """Apply encoder and source defaults, rejecting unknown options."""
    defaults = dict(
        v=None, a=None, s="320x180", r=25, d=2, rate=48000, ch=None, tol=None,
        raw=False, build=None,
    )
    unknown = options.keys() - defaults.keys()
    if unknown:
        raise TypeError(f"Unexpected case options {sorted(unknown)}")
    return dict(name=name, args=args, **(defaults | options))


def x264(params="", *more):
    flags = ["-x264-params", params] if params else []
    return ["-c:v", "libx264", "-pix_fmt", "yuv420p", *flags, *more]


def x265(params="", *more, pix="yuv420p"):
    p = "log-level=error" + (":" + params if params else "")
    return ["-c:v", "libx265", "-pix_fmt", pix, "-x265-params", p, *more]


AAC = ["-c:a", "aac"]
MP3 = ["-c:a", "libmp3lame"]
XVID = ["-c:v", "libxvid", "-b:v", "1M"]
PART2 = ["-c:v", "mpeg4", "-b:v", "1M"]
DTS = ["-strict", "-2", "-c:a", "dca"]
PCM16, PCM24 = ["-c:a", "pcm_s16le"], ["-c:a", "pcm_s24le"]

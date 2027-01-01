"""Compare partial and complete playback with the existing quick fixtures."""

from contextlib import chdir, contextmanager
import os
from pathlib import Path

FILMS = ("camera.avi", "avc.mkv", "avc.ts", "wmv2.wmv")


@contextmanager
def clean_fixtures():
    """Keep the inherited profiling configuration but discard fixture flags."""
    flags = ("BEAR_WAITS", "BEAR_LATE", "BEAR_FILM", "BEAR_TEST_WORKER")
    stale = {k: os.environ[k] for k in flags if k in os.environ}
    try:
        for key in stale:
            del os.environ[key]
        yield
    finally:
        os.environ.update(stale)


def run(folder: Path, binary: Path):
    """Run the library parity cases inside the scenario's temporary folder."""
    import quick

    programs = (binary.resolve(), None, None)
    folder = folder.resolve()
    # quick splits its fixture arguments on spaces. Keep the subtitle path
    # relative even when the temporary directory contains spaces.
    with chdir(folder), clean_fixtures():
        subtitles = Path("text.srt")
        subtitles.write_text(quick.TEXT, encoding="utf-8")
        for name in FILMS:
            print(f"Checking partial playback of {name}", flush=True)
            # Keep all 60 seconds, seek points and sound. Smaller frames
            # bound the cost of instrumenting the inner decoder loops.
            options = quick.JOBS[name].replace("320x180", "96x64")
            _, good, detail = quick.compare_case(
                (name, options), folder, subtitles, programs
            )
            if not good:
                raise RuntimeError(f"Partial playback failed {name} {detail}")

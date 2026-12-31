"""Inventory SDK formats and generate, capture or verify each fixture."""

from dataclasses import dataclass
from pathlib import Path
import hashlib
import json
import shutil
import subprocess

from .compare import audio_format, invoke, replay, source

CASES = {
    # Media tag, rate, channels, VBR, ordinal within matching formats.
    "voice8": (10, 8000, 1, 0, 0),
    "voice16": (10, 16000, 1, 0, 0),
    "pro": (0x162, 44100, 2, 0, 0),
    "pro-vbr": (0x162, 48000, 2, 1, 0),
    "lossless": (0x163, 44100, 2, 1, 0),
    "lossless48": (0x163, 48000, 2, 1, 0),
    "legacy": (0x160, 44100, 2, 0, 0),
}

# Keep the original default fixture set compatible with earlier runs.
DEFAULT_CASES = tuple(CASES)
CASES.update(
    {
        "legacy16": (0x160, 16000, 1, 0, 0),
        "legacy22": (0x160, 22050, 1, 0, 0),
        "legacy48": (0x160, 48000, 2, 0, 0),
        "pro32": (0x162, 32000, 2, 0, 0),
        "pro48": (0x162, 48000, 2, 0, 0),
        "pro51": (0x162, 44100, 6, 0, 0),
        "pro71": (0x162, 48000, 8, 0, 0),
        "pro44-vbr": (0x162, 44100, 2, 1, 0),
    }
)
for rate in (8, 16):
    for mode in ("speech", "music", "mixed"):
        CASES[f"voice{rate}-{mode}"] = (*CASES[f"voice{rate}"], mode)


def digest(path):
    checksum = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            checksum.update(block)
    return checksum.hexdigest()


def capture_fixture(folder, name, media):
    case = CASES[name]
    info = audio_format(media)
    if not info or info[0] != case[:3]:
        raise ValueError(f"input does not match {name}")
    directory = folder / name
    directory.mkdir()
    target = directory / "sample.wma"
    shutil.copyfile(media, target)
    log = invoke(
        [folder / "windows_wma.exe", "--reference", *map(str, case[1:3])],
        directory,
    )
    (directory / "profile.txt").write_bytes(log)
    metadata = dict(
        source="windows-decoder",
        sample_sha256=digest(target),
        reference_sha256=digest(directory / "reference.s16"),
    )
    catalog = {name: {"formats": [metadata]}}
    (directory / "generated.json").write_text(
        json.dumps(metadata) + "\n", encoding="utf-8"
    )
    (folder / "formats.json").write_text(
        json.dumps(catalog, indent=2) + "\n", encoding="utf-8"
    )
    return catalog


def _format_row(line, case):
    fields = line.split()
    if (
        fields[::2]
        != ["codec", "format", "tag", "rate", "channels", "bytes/sec"]
        or len(fields) != 12
    ):
        raise ValueError(f"invalid encoder format row {line!r}")
    codec, index, tag, rate, channels, speed = (
        int(value, 16 if i == 2 else 10)
        for i, value in enumerate(fields[1::2])
    )
    if (tag, rate, channels) != case[:3] or min(codec, index, speed) < 0:
        raise ValueError(f"unexpected encoder profile {line!r}")
    return dict(codec=codec, format=index, bytes_per_second=speed)


def format_rows(log, case):
    """Validate SDK output before using its ordering for selection."""
    rows = []
    for line in log.splitlines():
        if line.startswith("requested WMA Voice class "):
            continue
        rows.append(_format_row(line, case))
    if len({(row["codec"], row["format"]) for row in rows}) != len(rows):
        raise ValueError("duplicate encoder format")
    return rows


def inventory(folder, names, all_formats):
    catalog = {}
    for name in names:
        case = CASES[name]
        try:
            output = invoke(
                [folder / "windows_wma.exe", *map(str, case[:4]), "list"],
                folder,
            )
            rows = format_rows(output.decode("ascii"), case)
            catalog[name] = dict(formats=rows if all_formats else rows[:1])
        except (
            ValueError,
            RuntimeError,
            OSError,
            subprocess.TimeoutExpired,
        ) as error:
            catalog[name] = dict(error=str(error))
    (folder / "formats.json").write_text(
        json.dumps(catalog, indent=2) + "\n", encoding="utf-8"
    )
    return catalog


def generate_fixture(directory, case, expected):
    directory.mkdir()
    (directory / "source.s16").write_bytes(source(case[1], case[2]))
    cmd = [directory.parent / "windows_wma.exe", *map(str, case)]
    proc = subprocess.run(cmd, cwd=directory, capture_output=True, timeout=120)
    (directory / "profile.txt").write_bytes(proc.stdout + proc.stderr)
    if proc.returncode:
        detail = proc.stderr[-1200:].decode(errors="replace")
        raise RuntimeError(f"SDK exited {proc.returncode} {detail}")
    if format_rows(proc.stdout.decode("ascii"), case) != [expected]:
        raise ValueError("selected encoder format changed after enumeration")
    metadata = dict(expected, sha256=fixture_digests(directory))
    (directory / "generated.json").write_text(
        json.dumps(metadata) + "\n", encoding="utf-8"
    )


def fixture_digests(directory):
    return {
        name: digest(directory / name)
        for name in ("sample.wma", "source.s16", "reference.s16", "profile.txt")
    }


def saved_metadata(directory, expected):
    if not isinstance(expected, dict):
        raise ValueError("invalid encoder metadata")
    saved = json.loads(
        (directory / "generated.json").read_text(encoding="utf-8")
    )
    if not isinstance(saved, dict):
        raise ValueError("invalid generated fixture metadata")
    checksums = saved.pop("sha256", None)
    if saved != expected:
        raise ValueError("fixture differs from format inventory")
    return saved, checksums


def verify_fixture(directory, saved, checksums):
    if checksums is not None and checksums != fixture_digests(directory):
        raise ValueError("generated fixture checksum mismatch")
    if saved.get("source") == "windows-decoder":
        for filename, field in (
            ("sample.wma", "sample_sha256"),
            ("reference.s16", "reference_sha256"),
        ):
            if digest(directory / filename) != saved.get(field):
                raise ValueError(f"{filename} differs from Windows capture")


def _check_rate(result, case, expected):
    # For constant-rate formats the encoder's selected byte rate
    # must survive muxing. VBR rates can change after encoding.
    if (
        expected
        and not case[3]
        and "bytes_per_second" in expected
        and result.get("bytes_per_second") != expected["bytes_per_second"]
    ):
        result.update(
            passed=False,
            error="ASF byte rate differs from encoder selection",
        )


@dataclass(frozen=True)
class FixtureRun:
    folder: Path
    examples: Path
    catalog: dict | None
    generate: bool = False
    verbose: bool = False


def check_case(run, key, case, expected):
    directory = run.folder / key
    stage = "generation"
    try:
        if run.generate:
            generate_fixture(directory, case, expected)
        if run.catalog is not None:
            saved, checksums = saved_metadata(directory, expected)
            stage = "fixture"
            verify_fixture(directory, saved, checksums)
        stage = "fixture"
        result = replay(directory, run.examples, case)
        _check_rate(result, case, expected)
        result["stage"] = "verified" if result["passed"] else "playback"
    except (
        ValueError,
        RuntimeError,
        OSError,
        subprocess.TimeoutExpired,
    ) as error:
        result = dict(passed=False, stage=stage, error=str(error))
    result["encoder"] = expected
    return result


def _inventory_problem(entry):
    if not isinstance(entry, dict) or not isinstance(
        entry.get("formats"), list
    ):
        reason = entry.get("error") if isinstance(entry, dict) else None
        return dict(
            passed=False,
            stage="inventory",
            error=reason or "missing format list",
        )
    if not entry["formats"]:
        return dict(
            passed=False,
            stage="unavailable",
            error="no matching installed format",
        )
    return None


def run_cases(run, names):
    catalog = run.catalog
    report = {}
    for name in names:
        entry = (
            catalog.get(name) if catalog is not None else {"formats": [None]}
        )
        problem = _inventory_problem(entry)
        if problem:
            report[name] = problem
            continue
        for ordinal, expected in enumerate(entry["formats"]):
            case = (*CASES[name][:4], ordinal, *CASES[name][5:])
            key = name if not ordinal else f"{name}-format-{ordinal}"
            result = check_case(run, key, case, expected)
            report[key] = result
            if run.verbose:
                print(key, result, flush=True)
    return report

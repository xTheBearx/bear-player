"""Generate or capture Windows Media fixtures on Windows.
Replay on Windows or Linux.
"""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

if __package__:
    from . import wma_cases
else:
    # Isolated Python omits the script directory from its module search.
    scripts = str(Path(__file__).resolve().parent)
    if scripts not in sys.path:
        sys.path.insert(0, scripts)
    import wma_cases

# tests/codecs.py also runs this comparison in its synthetic stream suite.
self_test = wma_cases.self_test
CASES = wma_cases.CASES
DEFAULT_CASES = wma_cases.DEFAULT_CASES
ROOT = Path(__file__).resolve().parents[1]


def _parser():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "mode", choices=["generate", "capture", "replay", "self-test"]
    )
    parser.add_argument("directory", nargs="?", type=Path)
    parser.add_argument(
        "--input", type=Path, help="existing short ASF signal for capture"
    )
    parser.add_argument(
        "--examples", type=Path, default=ROOT / "target/release/examples"
    )
    parser.add_argument(
        "--all-formats",
        action="store_true",
        help="generate every matching installed format per selected case",
    )
    parser.add_argument("--case", choices=list(CASES), action="append")
    parser.add_argument(
        "--require-mode",
        action="append",
        default=[],
        metavar="MODE",
        help="require a passing fixture with this decoder mode (repeatable)",
    )
    return parser


def arguments():
    parser = _parser()
    args = parser.parse_args()
    if args.mode == "capture":
        if (
            not args.input
            or not args.input.is_file()
            or not args.case
            or len(args.case) != 1
        ):
            parser.error("capture requires --input and one --case")
        if CASES[args.case[0]][0] == 0x163:
            parser.error(
                "lossless verification also needs source PCM, use generate"
            )
    elif args.input:
        parser.error("--input requires capture")
    if args.all_formats and args.mode != "generate":
        parser.error(
            "--all-formats applies to generation only, replay uses formats.json"
        )
    return parser, args


def _read_catalog(parser, folder):
    try:
        catalog = json.loads(
            (folder / "formats.json").read_text(encoding="utf-8")
        )
    except (OSError, ValueError) as error:
        parser.error(f"cannot read fixture inventory {error}")
    if (
        not isinstance(catalog, dict)
        or not catalog
        or not catalog.keys() <= CASES.keys()
    ):
        parser.error("invalid fixture inventory")
    return catalog


def open_inventory(parser, args, folder):
    names = tuple(dict.fromkeys(args.case or DEFAULT_CASES))
    catalog = None
    if args.mode == "generate":
        catalog = wma_cases.inventory(folder, names, args.all_formats)
    elif args.mode == "capture":
        try:
            catalog = wma_cases.capture_fixture(folder, names[0], args.input)
        except (
            OSError,
            ValueError,
            RuntimeError,
            subprocess.TimeoutExpired,
        ) as error:
            parser.error(f"Windows reference capture failed: {error}")
    elif (folder / "formats.json").is_file():
        catalog = _read_catalog(parser, folder)
        if not args.case:
            names = tuple(catalog)
    return names, catalog


def _fixture_directory(parser, args):
    if not args.directory:
        parser.error("specify a fixture directory")
    folder = args.directory.resolve()
    if args.mode in ("generate", "capture"):
        if os.name != "nt":
            parser.error(
                "generation and capture need a Windows SDK "
                "Developer Command Prompt"
            )
        folder.mkdir(parents=True, exist_ok=False)
        wma_cases.invoke(
            [
                "cl", "/nologo", "/EHsc", "/std:c++17", "/O2",
                Path(__file__).with_suffix(".cpp").resolve(),
                "wmvcore.lib", "ole32.lib",
            ],
            folder,
        )
    elif not folder.is_dir():
        parser.error("missing fixture directory")
    return folder


def _write_reports(folder, args, report):
    for key, result in report.items():
        if result["stage"] in ("inventory", "unavailable"):
            print(key, result)
    summary = wma_cases.coverage(report, args.require_mode)
    for filename, content in (
        ("results.json", report),
        ("coverage.json", summary),
    ):
        data = json.dumps(content, indent=2) + "\n"
        (folder / filename).write_text(data, encoding="utf-8")
        if args.mode in ("generate", "capture"):
            (folder / ("generation-" + filename)).write_text(
                data, encoding="utf-8"
            )
    print("Coverage", summary)
    return int(
        bool(summary["missing"])
        or not all(x["passed"] for x in report.values())
    )


def main():
    parser, args = arguments()
    examples = args.examples.resolve()
    if args.mode == "self-test":
        self_test(examples, args.require_mode)
        return 0
    folder = _fixture_directory(parser, args)
    names, catalog = open_inventory(parser, args, folder)
    run = wma_cases.FixtureRun(
        folder, examples, catalog,
        generate=args.mode == "generate", verbose=True,
    )
    report = wma_cases.run_cases(run, names)
    return _write_reports(folder, args, report)


if __name__ == "__main__":
    sys.exit(main())

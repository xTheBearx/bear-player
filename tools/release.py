"""Assemble changes and verify release artifacts and test records."""

import argparse
import base64
import hashlib
import json
import re
import subprocess
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
HEADINGS = ("New", "Changed", "Fixed")
STABLE = re.compile(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}")
VERSION = re.compile(STABLE.pattern + r"(?:-rc\.[1-9][0-9]*)?")
SIGNED = "bear-player-update.txt"
CERT = "Bear-Player.cer"
PUBLISHER = ROOT / "packaging" / "Bear-Windows.cer"
SUMS = "SHA256SUMS"
STEPS = ("install", "upgrade", "uninstall")


def version(root):
    """Require the release to match both Cargo files."""
    manifest = tomllib.loads((root / "Cargo.toml").read_text("utf8"))
    package = manifest["package"]
    value = package["version"]
    if package["name"] != "bear-player" or not VERSION.fullmatch(value):
        raise ValueError(
            "Expected a stable or RC Bear Player version in Cargo.toml"
        )
    locked = tomllib.loads((root / "Cargo.lock").read_text("utf8"))
    copies = [p for p in locked["package"] if p["name"] == package["name"]]
    if len(copies) != 1 or copies[0]["version"] != value:
        raise ValueError("Refresh Cargo.lock for the release version")
    return value


def check_tag(value, tag):
    if tag != f"v{value}":
        raise ValueError(f"Expected tag v{value}")


def add_entry(entries, line):
    if line.startswith("- ") and line[2:].strip():
        entries.append(line.rstrip())
        return True
    if entries and line.startswith("  "):
        entries[-1] += "\n" + line.rstrip()
        return True
    return False


def read_fragment(path):
    groups = {}
    current = []
    for number, line in enumerate(path.read_text("utf8").splitlines(), 1):
        if not line.strip():
            continue
        if line.startswith("## "):
            heading = line[3:].strip()
            if heading in HEADINGS and heading not in groups:
                current = groups[heading] = []
                continue
        elif groups and add_entry(current, line):
            continue
        raise ValueError(f"Invalid release entry in {path.name} line {number}")
    if not groups or not all(groups.values()):
        raise ValueError(f"Empty release section in {path.name}")
    return groups


def notes(folder):
    """Use a stable order across operating systems and independent writers."""
    groups = {name: [] for name in HEADINGS}
    for path in sorted(folder.glob("*.md")):
        for name, entries in read_fragment(path).items():
            groups[name].extend(entries)
    parts = []
    for name, entries in groups.items():
        if entries:
            parts.append(f"## {name}\n\n" + "\n".join(entries))
    if not parts:
        raise ValueError("Add release notes to changes/*.md")
    return "\n\n".join(parts)


def installers(value):
    return {
        "windows-x64": "bear-player-setup.exe",
        "linux-amd64": f"bear-player_{value}_amd64.deb",
        "linux-arm64": f"bear-player_{value}_arm64.deb",
    }


def expected(value):
    extras = ["bear-player.exe", CERT, "LICENSE.txt", "THIRD-PARTY.txt", SIGNED]
    return [*installers(value).values(), *extras]


def digest(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size == 0:
        raise ValueError(f"Missing or empty artifact {path.name}")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def checked_file(folder, name):
    path = folder / name
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 65536:
        raise ValueError(f"Invalid or missing {name}")
    return path.read_bytes()


def hashes(folder, value):
    """Compare every release filename and byte digest to the public list."""
    for name in installers(value).values():
        path = folder / name
        if path.is_file() and path.stat().st_size > 256 << 20:
            raise ValueError(f"Installer exceeds the download limit on {name}")
    sums = {name: digest(folder / name) for name in expected(value)}
    lines = checked_file(folder, SUMS).decode("ascii").splitlines()
    wanted = [f"{sha}  {name}" for name, sha in sums.items()]
    if sorted(wanted) != sorted(lines):
        raise ValueError("SHA256SUMS must match every published artifact once")
    return sums


def verify_signature(public, content, signature):
    """Verify with the repository certificate using the release toolchain."""
    args = ["openssl", "x509", "-inform", "DER", "-pubkey", "-noout"]
    key = subprocess.check_output(args, input=public)
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        keyfile = folder / "key"
        sigfile = folder / "signature"
        keyfile.write_bytes(key)
        sigfile.write_bytes(signature)
        command = [
            "openssl", "dgst", "-sha256", "-verify", keyfile,
            "-signature", sigfile,
        ]
        subprocess.run(command, input=content, capture_output=True, check=True)


def signed_update(folder, value, sums, certificate):
    if checked_file(folder, CERT) != certificate:
        raise ValueError("Release certificate differs from the player")
    content = f"Bear Player update {value}\n"
    for name in installers(value).values():
        content += f"{sums[name]}  {name}\n"
    payload = checked_file(folder, SIGNED)
    prefix = content.encode("ascii") + b"signature "
    if not payload.startswith(prefix):
        raise ValueError("Signed installer list differs from this release")
    signature = base64.b64decode(payload[len(prefix):].strip(), validate=True)
    if payload != prefix + base64.b64encode(signature) + b"\n":
        raise ValueError("Unexpected signature line in the installer list")
    verify_signature(certificate, content.encode("ascii"), signature)


def check_debs(folder, value):
    for arch in ("amd64", "arm64"):
        path = folder / installers(value)[f"linux-{arch}"]
        expected_fields = {
            "Package": "bear-player",
            "Architecture": arch,
            "Version": value.replace("-rc.", "~rc."),
        }
        for field, wanted in expected_fields.items():
            command = ["dpkg-deb", "-f", path, field]
            actual = subprocess.check_output(command, text=True).strip()
            if wanted != actual:
                raise ValueError(f"Wrong {field} in {path.name}")


def candidate(folder, value):
    """Validate all local packages before the production signing workflow."""
    names = installers(value)
    sums = {name: digest(folder / name) for name in names.values()}
    setup = names["windows-x64"]
    stamp = checked_file(folder, setup + ".version")
    if stamp != f"{value}  {sums[setup]}\n".encode("ascii"):
        raise ValueError("Windows version stamp differs from this installer")
    check_debs(folder, value)
    return sums


def evidence(value, commit, sums):
    """Create an unfinished record tied to these three exact installers."""
    targets = {}
    for key, name in installers(value).items():
        targets[key] = {
            "sha256": sums[name],
            "system": "",
            "previous_version": "",
            **dict.fromkeys(STEPS, "pending"),
        }
    return {
        "tag": f"v{value}",
        "commit": commit,
        "full_check": "pending",
        "targets": targets,
    }


def validate_evidence(record, template):
    if not isinstance(record, dict):
        raise ValueError("The test record must be a JSON object")
    for key in ("tag", "commit"):
        if record.get(key) != template[key]:
            raise ValueError(f"Wrong release {key} in evidence")
    if record.get("full_check") != "pass":
        raise ValueError("Full gate has not passed")
    targets = record.get("targets")
    platforms = set(template["targets"])
    if not isinstance(targets, dict) or set(targets) != platforms:
        raise ValueError("Missing or unknown platform evidence")
    for key, expected_target in template["targets"].items():
        validate_target(key, targets[key], expected_target, template["tag"])


def version_key(value):
    core, _, candidate = value.partition("-rc.")
    return (*map(int, core.split(".")), not candidate, int(candidate or 0))


def validate_target(key, record, expected_target, tag):
    if not isinstance(record, dict):
        raise ValueError(f"Missing test record for {key}")
    if record.get("sha256") != expected_target["sha256"]:
        raise ValueError(f"Different installer tested on {key}")
    system = record.get("system")
    if not isinstance(system, str) or not system.strip():
        raise ValueError(f"Record the tested operating system on {key}")
    previous = record.get("previous_version", "")
    if not isinstance(previous, str) or not VERSION.fullmatch(previous):
        raise ValueError(f"Record the previous version on {key}")
    if version_key(previous) >= version_key(tag[1:]):
        raise ValueError(f"Upgrade needs an older version on {key}")
    for run in STEPS:
        if record.get(run) != "pass":
            raise ValueError(f"Unverified {run} on {key}")


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def fresh(tag):
    if git("status", "--porcelain"):
        raise ValueError("Check the exact clean commit being released")
    if git("tag", "--list", tag):
        raise ValueError(f"{tag} already exists locally")
    refs = git("ls-remote", "--tags", "--refs", "origin", f"refs/tags/{tag}")
    if refs:
        raise ValueError(f"{tag} already exists on origin")


def parse():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--tag", required=True)
    source = cli.add_mutually_exclusive_group()
    source.add_argument("--artifacts", type=Path)
    source.add_argument("--candidate", type=Path)
    cli.add_argument("--evidence", type=Path)
    cli.add_argument("--template", action="store_true")
    cli.add_argument("--ready", action="store_true")
    args = cli.parse_args()
    if args.ready and not args.evidence:
        cli.error("--ready needs --evidence")
    if args.template and args.evidence:
        cli.error("Choose either --template or --evidence")
    if (args.template or args.evidence) and not args.candidate:
        cli.error("Evidence needs --candidate")
    return args


def main():
    args = parse()
    value = version(ROOT)
    check_tag(value, args.tag)
    text = notes(ROOT / "changes")
    if args.artifacts:
        folder = args.artifacts
        sums = hashes(folder, value)
        signed_update(folder, value, sums, PUBLISHER.read_bytes())
        check_debs(folder, value)
    if args.candidate:
        sums = candidate(args.candidate, value)
        if args.template or args.evidence:
            template = evidence(value, git("rev-parse", "HEAD"), sums)
            if args.template:
                print(json.dumps(template, indent=2))
                return
            record = json.loads(args.evidence.read_text("utf8"))
            validate_evidence(record, template)
    if args.ready:
        fresh(args.tag)
    print(text)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from None

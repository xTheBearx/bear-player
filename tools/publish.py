"""Publish a complete Bear Player draft after checking native test receipts."""

import argparse
import json
import os
import re
import subprocess
from pathlib import Path

import release
import upgrade

REPO = "xTheBearx/bear-player"
ROOT = f"repos/{REPO}"
FILES = f"https://github.com/{REPO}/releases/download"
MANUAL = """**Upgrading from 0.6.7 or earlier on Windows or Linux?**
Download the installer below and install it manually once. The signing
certificate changed. Your existing player cannot verify the new key.
After installing, use **Help → Check for updates** for future releases."""


def notes(tag, changes):
    windows, amd, arm = release.installers(tag[1:]).values()

    def link(label, name):
        return f"[{label}]({FILES}/{tag}/{name})"

    links = [
        "## Download Bear Player", "",
        "| System | Installer |", "|---|---|",
        f"| Windows x64 | {link('Windows setup (.exe)', windows)} |",
        "| Debian 8, Ubuntu 16.04, Mint 18 or later · Intel/AMD 64-bit | "
        + link("Linux amd64 (.deb)", amd) + " |",
        "| Debian 9, Ubuntu 16.04 or later · ARM64 | "
        + link("Linux ARM64 (.deb)", arm) + " |", "",
        link("Standalone Windows player", "bear-player.exe") + " · "
        + link("Public signing certificate", release.CERT) + " · "
        + link("Checksums", release.SUMS) + " · "
        + link("Signed update list", release.SIGNED), "",
        "Bear Player is free software under the GNU GPL, version 3. "
        + link("License", "LICENSE.txt") + " · "
        + link("Third-party notices", "THIRD-PARTY.txt"),
    ]
    return "\n\n".join([MANUAL, "\n".join(links), changes])


def api(endpoint, method="GET", data=None, pages=False):
    args = ["gh", "api", f"{ROOT}/{endpoint}", "--method", method]
    if pages:
        args.extend(["--paginate", "--slurp"])
    payload = None
    if data is not None:
        args.extend(["--input", "-"])
        payload = json.dumps(data)
    return json.loads(subprocess.check_output(args, input=payload, text=True))


def verify_tag(tag, commit):
    actual = api(f"commits/{tag}")["sha"]
    if actual != commit:
        raise ValueError("The remote tag no longer names the tested commit")


def draft_for(tag, commit, body):
    marker = f"<!-- bear-player {tag} {commit} -->"
    target = {
        "tag_name": tag, "name": f"Bear Player {tag}",
        "prerelease": "-rc." in tag, "draft": True,
        "body": f"{body}\n\n{marker}", "target_commitish": commit,
    }
    pages = api("releases?per_page=100", pages=True)
    found = [r for page in pages for r in page if r["tag_name"] == tag]
    if not found:
        draft = api("releases", "POST", target)
    elif len(found) == 1 and found[0]["draft"] is True:
        draft = found[0]
    else:
        raise ValueError("Release already published or ambiguous")
    verify_draft(draft, target)
    return draft["id"], target


def verify_draft(draft, target):
    for key in ("tag_name", "name", "draft", "prerelease", "body"):
        actual = draft.get(key)
        if key == "body" and isinstance(actual, str):
            actual = actual.replace("\r\n", "\n")
        if actual != target[key]:
            raise ValueError(f"Unrecognized draft or changed {key}")


def asset_url(url, tag, name, draft):
    if url == f"{FILES}/{tag}/{name}":
        return True
    if not draft or not isinstance(url, str):
        return False
    # Draft assets may have a temporary, repository-local download path.
    pattern = re.escape(FILES) + r"/untagged-[a-fA-F0-9]+/" + re.escape(name)
    return re.fullmatch(pattern, url) is not None


def verify_assets(assets, tag, files, *, draft=False):
    if len(assets) != len(files) or {a["name"] for a in assets} != set(files):
        raise ValueError("Incomplete or unexpected release assets")
    for item in assets:
        name = item["name"]
        sha, size = files[name]
        url = item.get("browser_download_url")
        if (item.get("state") != "uploaded" or item.get("size") != size
                or item.get("digest") != f"sha256:{sha}"
                or not asset_url(url, tag, name, draft)):
            raise ValueError(f"GitHub did not verify {name}")


def publish(tag, commit, folder, files):
    body = notes(tag, release.notes(release.ROOT / "changes"))
    verify_tag(tag, commit)
    number, target = draft_for(tag, commit, body)
    endpoint = f"releases/{number}"
    draft = api(endpoint)
    verify_draft(draft, target)
    if any(a["name"] not in files for a in draft["assets"]):
        raise ValueError("Unexpected asset in draft")
    subprocess.run([
        "gh", "release", "upload", tag, "--repo", REPO, "--clobber",
        *(folder / name for name in files),
    ], check=True)
    verify_tag(tag, commit)
    uploaded = api(endpoint)
    verify_draft(uploaded, target)
    verify_assets(uploaded["assets"], tag, files, draft=True)
    flags = {
        "draft": False, "prerelease": target["prerelease"],
        "make_latest": "false" if target["prerelease"] else "true",
    }
    public = api(endpoint, "PATCH", flags)
    verify_draft(public, {**target, "draft": False})
    verify_assets(public["assets"], tag, files)
    print(public["html_url"])


def verify_receipts(folder, value, commit, sums):
    template = release.evidence(value, commit, sums)
    for platform, expected in template["targets"].items():
        path = folder / f"{platform}.json"
        record = json.loads(path.read_text("utf8"))
        if (record.get("platform") != platform or record.get("commit") != commit
                or record.get("previous_version") != upgrade.PREVIOUS
                or record.get("tag") != template["tag"]):
            raise ValueError(f"Unrelated test evidence for {platform}")
        release.validate_target(platform, record, expected, template["tag"])


def verified_files(folder, value):
    expected = {*release.expected(value), release.SUMS}
    if {p.name for p in folder.iterdir()} != expected:
        raise ValueError("Unexpected local release files")
    sums = release.hashes(folder, value)
    release.signed_update(folder, value, sums, release.PUBLISHER.read_bytes())
    release.check_debs(folder, value)
    sums[release.SUMS] = release.digest(folder / release.SUMS)
    return sums


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("tag")
    cli.add_argument("folder", type=Path)
    cli.add_argument("receipts", type=Path)
    args = cli.parse_args()
    value = release.version(release.ROOT)
    release.check_tag(value, args.tag)
    commit = release.git("rev-parse", "HEAD")
    if (os.environ["GITHUB_SHA"] != commit
            or os.environ["GITHUB_REPOSITORY"] != REPO
            or os.environ["GITHUB_EVENT_NAME"] != "push"
            or os.environ["GITHUB_REF"] != f"refs/tags/{args.tag}"):
        raise ValueError("Expected the tested tag push")
    sums = verified_files(args.folder, value)
    verify_receipts(args.receipts, value, commit, sums)
    files = {n: (s, (args.folder / n).stat().st_size) for n, s in sums.items()}
    publish(args.tag, commit, args.folder, files)


if __name__ == "__main__":
    main()

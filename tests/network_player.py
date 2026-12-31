"""Build the network test executable before starting loopback deadlines."""

import json
import subprocess


def executable(records):
    for line in records:
        item = json.loads(line)
        if item.get("reason") != "compiler-artifact":
            continue
        if item["target"]["name"] != "bear-player":
            continue
        if item["profile"]["test"] and item.get("executable"):
            return item["executable"]
    raise RuntimeError("Cargo did not produce the Bear Player test executable")


def build():
    build_tests = [
        "cargo", "test", "--locked", "--bin", "bear-player",
        "--no-run", "--message-format=json-render-diagnostics",
    ]
    output = subprocess.check_output(build_tests, text=True)
    path = executable(output.splitlines())
    listing = subprocess.check_output([path, "--list", "--ignored"], text=True)
    available = set(listing.splitlines())

    def run(name, env, timeout):
        test = f"engine::tests::{name}"
        if f"{test}: test" not in available:
            raise RuntimeError(f"Missing network test {test}")
        subprocess.run(
            [path, "--ignored", "--exact", test],
            env=env,
            check=True,
            timeout=timeout,
        )

    return run

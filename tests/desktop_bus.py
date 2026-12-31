"""Check whether this host can start the private desktop test bus."""

import os
import shutil
import subprocess
import sys


def missing():
    """Only skip known missing prerequisites, never an MPRIS test failure."""
    if sys.platform != "linux":
        return "Linux"
    for tool in ("dbus-run-session", "dbus-daemon", "gdbus"):
        if not shutil.which(tool):
            return tool

    # Keep the probe independent of the player. Unknown errors must reach
    # the real command, where its exit status and log decide the result.
    try:
        probe = subprocess.run(
            ["dbus-run-session", "--", "true"],
            capture_output=True,
            env={**os.environ, "LC_ALL": "C"},
            text=True,
            errors="replace",
            timeout=5,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    if probe.returncode == 127:
        return denied_socket(probe.stderr)
    return None


def denied_socket(errors):
    for line in errors.splitlines():
        if "Failed to start message bus" not in line or "socket" not in line:
            continue
        for reason in ("Operation not permitted", "Permission denied"):
            if reason in line:
                return f"a private D-Bus socket ({reason})"
    return None

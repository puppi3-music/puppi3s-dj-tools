"""`dj-track-analyzer` from a 1.x launcher (`uv run dj-track-analyzer …`): runs the binary with the same arguments.

The binary is the release zip's bin/<system>/, else a checkout's build in target/release/, as the launchers look. A
computer the binary can't run on (an Intel Mac, Linux on ARM) is told so, as the 2.0 launcher tells it, with any exit
code but 75, so a 1.x launcher's loop stops there instead of starting it again.
"""

from __future__ import annotations

import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path

APP = Path(__file__).resolve().parents[2]  # src/dj_track_analyzer/cli.py -> the app folder
RELEASES = "https://github.com/puppi3-music/puppi3s-track-analyzer/releases"


def binary() -> Path | None:
    system = {"darwin": "macos-arm64", "win32": "windows-x86_64"}.get(sys.platform, "linux-x86_64")
    name = "dj-track-analyzer.exe" if sys.platform == "win32" else "dj-track-analyzer"
    return next((p for p in (APP / "bin" / system / name, APP / "target" / "release" / name) if p.is_file()), None)


def cant_run() -> str | None:
    """Why the binary can't run on this computer (the 2.0 launcher's checks), or None."""
    if sys.platform == "darwin":
        # an Intel Mac has no hw.optional.arm64 (sysctl prints nothing); Rosetta's says 1 too
        try:
            arm = subprocess.run([shutil.which("sysctl") or "/usr/sbin/sysctl", "-n", "hw.optional.arm64"],
                                 capture_output=True, text=True).stdout.strip()
        except OSError:
            return None
        if arm != "1":
            return ("This version needs a Mac with Apple silicon (M1 or later). On an Intel Mac, keep using version "
                    f"1.5: download the newest 1.5 zip from {RELEASES}, unzip it, and move this folder's data/ "
                    "into it (your scans, models and settings).")
    elif sys.platform.startswith("linux") and platform.machine() not in ("x86_64", "AMD64"):
        return ("On Linux the analyzer needs an x86_64 (Intel/AMD) computer: its audio library has no build for "
                f"{platform.machine()}.")
    return None


def main() -> None:
    why = cant_run()
    if why:
        raise SystemExit(why)
    exe = binary()
    if exe is None:
        raise SystemExit(f"No dj-track-analyzer binary in {APP}: download the release zip "
                         "(see README.md), or build it with scripts/app-build.sh.")
    args = [str(exe), *sys.argv[1:]]
    if sys.platform == "win32":
        raise SystemExit(subprocess.call(args))
    os.execv(exe, args)


if __name__ == "__main__":
    main()

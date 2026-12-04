"""`dj-track-analyzer` from a 1.x launcher (`uv run dj-track-analyzer …`): runs the binary with the same arguments.

The binary is the release zip's bin/<system>/, else a checkout's build in target/release/, as the launchers look.
"""

import os
import subprocess
import sys
from pathlib import Path

APP = Path(__file__).resolve().parents[2]  # src/dj_track_analyzer/cli.py -> the app folder


def binary() -> Path | None:
    system = {"darwin": "macos-arm64", "win32": "windows-x86_64"}.get(sys.platform, "linux-x86_64")
    name = "dj-track-analyzer.exe" if sys.platform == "win32" else "dj-track-analyzer"
    return next((p for p in (APP / "bin" / system / name, APP / "target" / "release" / name) if p.is_file()), None)


def main() -> None:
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

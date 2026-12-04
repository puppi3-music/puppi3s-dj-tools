"""The CLI's commands and options, read from the built binary (crates/app; since 2.0 it is the app).

`DJTA_DUMP_SPEC=1 dj-track-analyzer` prints {command: [[option strings], choices, default, help]} (a positional's
"strings" are its dest); `DJTA_PARSE_ONLY=1 dj-track-analyzer …` parses a command line without running it (exit 2 and
argparse's message on stderr when it's rejected). Run the scripts from the repo's root after building the binary
(sh scripts/app-build.sh, or cargo build --release -p app --features tf).
"""
import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path.cwd()
EXE = ROOT / "target/release" / ("dj-track-analyzer.exe" if sys.platform == "win32" else "dj-track-analyzer")


def run(args: list[str], **env: str) -> subprocess.CompletedProcess:
    if not EXE.exists():
        raise SystemExit(f"No binary at {EXE}: build it first (sh scripts/app-build.sh), from the repo's root.")
    # a plain cargo build keeps the FFmpeg wheel's install names: its dylibs are beside the binary
    lib = {"DYLD_LIBRARY_PATH": str(EXE.parent)} if sys.platform == "darwin" else {}
    return subprocess.run([str(EXE), *args], env={**os.environ, **lib, **env}, capture_output=True, text=True)


def spec() -> dict[str, list[tuple[list[str], list | None, object, str]]]:
    """{command: [(option strings, choices, default, help)]}; a hidden two-word command as typed (`clips describe`)."""
    r = run([], DJTA_DUMP_SPEC="1")
    if r.returncode:
        raise SystemExit(f"{EXE} DJTA_DUMP_SPEC=1 failed: {r.stderr.strip()}")
    return {cmd: [(s, c, d, h) for s, c, d, h in opts] for cmd, opts in json.loads(r.stdout).items()}


def rejected(args: list[str]) -> str | None:
    """argparse's last line when the CLI rejects `args`, else None."""
    r = run(args, DJTA_PARSE_ONLY="1")
    return (r.stderr.strip().splitlines() or ["?"])[-1] if r.returncode else None

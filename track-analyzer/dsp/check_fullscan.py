"""Stage 13's closing gate (docs/RUST.md): a full scan with workers > 1, Rust against traktor.python_only() (the
workers' analysis on Python's code too), each side in its own process on its own copy of the data folder
(collection.db and the settings and models; an empty cache.db, so every file is analysed). The real audio is only
read: no tags are written. Compared: the scan's answer, every log line, the whole collection.db and the CSV byte
for byte. Slow (only when asked for): `--steps fullscan`; `--fullscan-root` picks a smaller folder for a smoke run.

The plant `fullscan` drops a row from Rust's collection.db; a spy fails the step if Rust's scan never answered.
"""
from __future__ import annotations

import os
import pickle
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from check_scanloop import _first_diff

PLANTS = ("fullscan",)
ROOT = "/Users/Shared/Traktor/Tracks"
STAMP = re.compile(rb"\d{4}-\d\d-\d\d \d\d:\d\d(:\d\d)?")
PROG = re.compile(r"\[\d+/")
LEFT = re.compile(r"~\S+ left|\d+(\.\d+)? (files|tracks)/(s|min)|\d+(\.\d+)? ?(s|min)\b")


def _home(src: Path, d: Path) -> None:
    d.mkdir()
    for p in src.iterdir():
        if p.name == "models":
            (d / "models").symlink_to(p.resolve())
        elif p.is_file() and not p.name.startswith("cache.db") and ".before-" not in p.name and p.suffix != ".csv":
            shutil.copy2(p, d / p.name)


def check(plant: str | None, root: str | None = None, workers: int = 8) -> int:
    from dj_track_analyzer import analysis

    root = root or ROOT
    side_py = Path(__file__).with_name("fullscan_side.py")
    outs = {}
    with tempfile.TemporaryDirectory() as t:
        t = Path(t).resolve()
        home = t / "home"  # the same path on both sides: it shows in logs and rows
        for side in ("rs", "py"):
            _home(analysis.HOME, home)
            env = os.environ | {"TRACK_ANALYZER_HOME": str(home)}
            env.pop("FULLSCAN_PLANT", None)
            if plant == "fullscan":
                env["FULLSCAN_PLANT"] = "1"
            t0 = time.time()
            r = subprocess.run([sys.executable, str(side_py), str(home), side, str(workers), str(t / f"{side}.pickle"),
                                root], env=env)
            print(f"fullscan: {side} side done in {(time.time() - t0) / 60:.1f} min (exit {r.returncode})", flush=True)
            if r.returncode:
                print("fullscan: FAIL")
                return 1
            outs[side] = pickle.loads((t / f"{side}.pickle").read_bytes())
            shutil.rmtree(home)
    rs, py = outs["rs"], outs["py"]
    bad = total = 0
    for k in ("answer", "logs", "db", "csv"):
        a, b = rs[k], py[k]
        if k == "logs":  # workers finish in any order: the progress lines as a sorted list, their counter masked
            a, b = ([LEFT.sub("<t>", x) for x in a if not PROG.match(x)] + sorted(LEFT.sub("<t>", PROG.sub("[<n>/", x)) for x in a if PROG.match(x))
                    for a in (a, b))
        if k == "csv" and a and b:  # scanned_at is the clock's
            a, b = (STAMP.sub(b"<time>", x) for x in (a, b))
        if k == "csv" and a and b and a != b:
            la, lb = a.decode().splitlines(), b.decode().splitlines()
            bad += 1
            total += 1
            diff = [(i, x, y) for i, (x, y) in enumerate(zip(la, lb)) if x != y]
            print(f"  csv: {len(diff)} lines differ ({len(la)} vs {len(lb)} lines)")
            for i, x, y in diff[:3]:
                j = next(n for n, (c, d) in enumerate(zip(x, y)) if c != d) if x[:len(y)] != y[:len(x)] else min(len(x), len(y))
                print(f"    line {i} col {j}: Rust …{x[max(0, j - 80):j + 120]}\n                Python …{y[max(0, j - 80):j + 120]}")
            continue
        total += 1
        if a != b:
            bad += 1
            where, x, y = _first_diff(a, b)
            print(f"  {k} at {where}: Rust {str(x)[:400]}\n  {' ' * len(k)}  Python {str(y)[:400]}")
    if "collection_scan" not in rs["ran"]:
        print(f"  Rust never answered the scan (ran: {rs['ran']})")
        bad += 1
    if py["ran"]:
        print(f"  Rust answered on the Python side: {py['ran']}")
        bad += 1
    n = len(next((rows for name, _, rows in rs["db"] if name == "tracks"), []))
    print(f"fullscan: {total - bad} of {total} identical ({n} tracks, workers {workers}); {'FAIL' if bad else 'OK'}")
    return 1 if bad else 0

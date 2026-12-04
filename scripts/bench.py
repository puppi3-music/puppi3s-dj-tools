"""Time the last Python release against the Rust binary on the same collection, for docs/SPEED.md.

Each side runs in its own copy of everything it could write: HOME (the DJ app's collection.nml, Traktor's settings
and History, nothing else) and the data folder (empty, like a new user's, with the model files linked read-only).
The music is only read: no tags are written, nothing goes into the real Traktor or Rekordbox.

    python3 scripts/bench.py                      # every step, the whole Tracks folder (hours)
    python3 scripts/bench.py --root <small folder> --steps scan,rescan --work /tmp/b   # a smoke run
    python3 scripts/bench.py --doc docs/SPEED.md  # also put the table into the doc (between its bench markers)
    python3 scripts/bench.py --report --doc docs/SPEED.md   # the table again from <work>/results.json, no runs

Steps, in this order, each run on both sides (which side goes first alternates per step):
  scan     a first scan of --root, empty cache (every file analysed), the default workers
  rescan   the same scan again: nothing new to do
  keys     `keys --rescan`: MusicalKeyCNN on every track
  cues     `cues scan`: cue and loop suggestions for every track
  grids    `grids check`: every beat grid measured
  colors   `colors train`: the colour scale learned, with the deep listening pass
  mix      `analyze <--mix> --tracklist [--history]`: a recorded mix with its tracklist (only with --mix)

Per run: wall time, CPU time (user + system of the whole process tree) and peak memory (the summed RSS of the
process group, sampled every 0.25 s). Afterwards both collection.db files are compared column by column.
The baseline (--base, default v1.5.0) is installed from its git tag into --work with its own `uv sync`; the new
side is target/release/dj-track-analyzer (build it with scripts/dsp-rust-mac.sh first). The new side gets
TRACK_ANALYZER_PYTHON=/nonexistent, so a command still handed to Python fails instead of timing Python.
Progress: `tail -f <work>/bench.log`.
"""
from __future__ import annotations

import argparse
import json
import os
import platform
import resource
import shutil
import signal
import sqlite3
import subprocess
import sys
import threading
import time
from pathlib import Path

PROJECT = Path(__file__).resolve().parents[1]
REPO = PROJECT.parent
TRAKTOR = Path("Documents/Native Instruments/Traktor 4.5.0")
STEPS = ("scan", "rescan", "keys", "cues", "grids", "colors", "mix")
COMPARE = ("bpm", "key", "camelot", "lufs", "genre", "genre_2", "genre_3", "styles", "cnn_camelot", "color", "hype")
LABEL = {"scan": "First scan (every file analysed)", "rescan": "Scan again, nothing new",
         "keys": "Keys (MusicalKeyCNN, every track)", "cues": "Cue suggestions (`cues scan`)",
         "grids": "Beat-grid check (`grids check`)", "colors": "Learn the colour scale (`colors train`)",
         "mix": "A recorded mix with its tracklist"}
LOG: list = []


def say(msg: str) -> None:
    line = f"{time.strftime('%H:%M:%S')} {msg}"
    print(line, flush=True)
    LOG[0].write(line + "\n")
    LOG[0].flush()


def sh(cmd: list[str], **kw) -> None:
    r = subprocess.run(cmd, **kw)
    if r.returncode:
        sys.exit(f"bench: failed ({r.returncode}): {' '.join(map(str, cmd))}")


def install_base(tag: str, work: Path) -> Path:
    """The baseline release as a user gets it: the tag's files and `uv sync --inexact` (what its launcher runs)."""
    dest = work / tag
    exe = dest / "track-analyzer/.venv/bin/dj-track-analyzer"
    if exe.exists():
        return exe
    shutil.rmtree(dest, ignore_errors=True)
    dest.mkdir(parents=True)
    say(f"installing {tag} into {dest}")
    arc = subprocess.run(["git", "-C", str(REPO), "archive", tag, "track-analyzer"], capture_output=True, check=True)
    subprocess.run(["tar", "-x", "-C", str(dest)], input=arc.stdout, check=True)
    t0 = time.time()
    env = {k: v for k, v in os.environ.items() if k not in ("VIRTUAL_ENV", "UV_PROJECT_ENVIRONMENT")}
    sh(["uv", "sync", "--inexact"], cwd=dest / "track-analyzer", env=env)
    say(f"{tag} installed in {time.time() - t0:.0f} s")
    return exe


def make_home(side: Path, data_src: Path) -> dict:
    """This side's HOME and data folder; returns the env for its runs."""
    shutil.rmtree(side, ignore_errors=True)
    real = Path.home() / TRAKTOR
    home = side / "home"
    tk = home / TRAKTOR
    tk.mkdir(parents=True)
    shutil.copy2(real / "collection.nml", tk)
    shutil.copy2(real / "Traktor Settings.tsi", tk)
    for d in ("History", "Settings"):
        if (real / d).is_dir():
            shutil.copytree(real / d, tk / d)
    data = side / "data"
    (data / "models").mkdir(parents=True)
    for f in (data_src / "models").iterdir():
        if f.suffix in (".pb", ".onnx"):
            (data / "models" / f.name).symlink_to(f.resolve())  # big and only read
        elif f.is_file():
            shutil.copy2(f, data / "models")  # small, and training may write next to them
    env = {k: v for k, v in os.environ.items() if not k.startswith(("TRACK_ANALYZER_", "DJTA_", "VIRTUAL_ENV"))}
    env |= {"HOME": str(home), "TRACK_ANALYZER_HOME": str(data), "COLUMNS": "120", "PYTHONUNBUFFERED": "1"}
    return env


def _tree_rss(pgid: int) -> tuple[int, int]:
    """The process group's biggest single process and its process count. (A sum would count shared pages, like a
    model file every worker maps, once per worker.)"""
    out = subprocess.run(["ps", "-A", "-o", "pgid=,rss="], capture_output=True, text=True).stdout
    rss = [int(b) * 1024 for a, b in (ln.split() for ln in out.splitlines() if ln.strip()) if int(a) == pgid]
    return max(rss, default=0), len(rss)


def run(argv: list[str], env: dict, log: Path) -> dict:
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    t0 = time.perf_counter()
    with open(log, "wb") as out:
        p = subprocess.Popen(argv, env=env, stdout=out, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                             start_new_session=True, cwd=env["HOME"])
        peak, procs, done = [0], [0], threading.Event()

        def sample():
            while not done.is_set():
                big, n = _tree_rss(p.pid)
                peak[0], procs[0] = max(peak[0], big), max(procs[0], n)
                done.wait(0.25)
        th = threading.Thread(target=sample, daemon=True)
        th.start()
        try:
            code = p.wait()
        except KeyboardInterrupt:
            os.killpg(p.pid, signal.SIGTERM)
            raise
        finally:
            done.set()
            th.join()
    wall = time.perf_counter() - t0
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    cpu = (after.ru_utime - before.ru_utime) + (after.ru_stime - before.ru_stime)
    return {"wall_s": round(wall, 2), "cpu_s": round(cpu, 2), "peak_mb": round(peak[0] / 2**20), "procs": procs[0],
            "exit": code}


def compare(a: Path, b: Path) -> dict:
    """The tracks both sides scanned, and how many agree on each column (floats to 2 decimals)."""
    def rows(db: Path) -> dict:
        con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
        cols = {r[1] for r in con.execute("PRAGMA table_info(tracks)")}
        use = [c for c in COMPARE if c in cols]
        return {r[0]: dict(zip(use, r[1:])) for r in con.execute(f"SELECT path, {', '.join(use)} FROM tracks")}
    ra, rb = rows(a), rows(b)
    both = sorted(set(ra) & set(rb))
    norm = lambda v: round(v, 2) if isinstance(v, float) else v
    res = {"tracks_base": len(ra), "tracks_new": len(rb), "both": len(both), "same": {}}
    for c in COMPARE:
        if both and c in ra[both[0]] and c in rb[both[0]]:
            res["same"][c] = sum(norm(ra[p][c]) == norm(rb[p][c]) for p in both)
    return res


def fmt_t(s: float) -> str:
    return f"{s:.1f} s" if s < 60 else f"{s / 60:.1f} min" if s < 3600 else f"{s // 3600:.0f} h {s % 3600 / 60:.0f} min"


def table(res: dict, base: str) -> str:
    lines = [f"| Task | {base} | 2.0 | Faster | Biggest process ({base} → 2.0) |", "|---|---:|---:|---:|---:|"]
    for step in STEPS:
        r = res["runs"].get(step)
        if not r or "base" not in r or "new" not in r or r["base"]["exit"] or r["new"]["exit"]:
            continue  # a failed run measured nothing
        a, b = r["base"], r["new"]
        x = a["wall_s"] / b["wall_s"] if b["wall_s"] else 0
        gb = lambda m: "–" if m is None else f"{m / 1024:.1f} GB"
        lines.append(f"| {LABEL[step]} | {fmt_t(a['wall_s'])} | {fmt_t(b['wall_s'])} | {x:.1f}× | "
                     f"{gb(a['peak_mb'])} → {gb(b['peak_mb'])} |")
    done = [r for r in res["runs"].values() if "base" in r and "new" in r and not r["base"]["exit"] and not r["new"]["exit"]]
    if len(done) > 1:  # each step builds on the side's own scan, so the total is the fair headline
        a, b = (sum(r[s]["wall_s"] for r in done) for s in ("base", "new"))
        lines.append(f"| **All of the above** | **{fmt_t(a)}** | **{fmt_t(b)}** | **{a / b:.1f}×** | |")
    return "\n".join(lines)


def write_doc(doc: Path, text: str) -> None:
    s = doc.read_text()
    a, b = "<!-- bench:start -->", "<!-- bench:end -->"
    if a not in s or b not in s:
        sys.exit(f"bench: {doc} has no {a} … {b} markers")
    doc.write_text(s[:s.index(a) + len(a)] + "\n" + text + "\n" + s[s.index(b):])


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--base", default="v1.5.0", help="git tag of the baseline release")
    ap.add_argument("--root", default="/Users/Shared/Traktor/Tracks", help="the folder scanned")
    ap.add_argument("--steps", default=",".join(s for s in STEPS if s != "mix"))
    ap.add_argument("--mix", help="a recorded mix for the mix step")
    ap.add_argument("--history", help="its Traktor History .nml (default: found by date, as the app does)")
    ap.add_argument("--work", type=Path, default=PROJECT / "logs/bench", help="where the copies and logs go")
    ap.add_argument("--keep", action="store_true", help="reuse the sides' copies from an earlier run (skip setup)")
    ap.add_argument("--doc", type=Path, help="write the table into this file between its bench markers")
    ap.add_argument("--report", action="store_true", help="only print (and --doc write) the table from results.json")
    args = ap.parse_args()
    if args.report:
        res = json.loads((args.work / "results.json").read_text())
        text = table(res, res["base"])
        print(text + ("\n\nresults: " + json.dumps(res["compare"]) if "compare" in res else ""))
        if args.doc:
            write_doc(args.doc, text)
        return
    steps =[s for s in STEPS if s in args.steps.split(",")]
    if "mix" in steps and not args.mix:
        sys.exit("bench: the mix step needs --mix <recording>")
    if subprocess.run(["pgrep", "-xi", "traktor|rekordbox"], capture_output=True).returncode == 0:
        sys.exit("bench: close Traktor and Rekordbox first")
    new_exe = PROJECT / "target/release/dj-track-analyzer"
    if not new_exe.exists():
        sys.exit("bench: build the binary first: sh scripts/dsp-rust-mac.sh")
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    LOG.append(open(work / "bench.log", "a"))
    base_exe = install_base(args.base, work)

    data_src = Path(os.environ.get("TRACK_ANALYZER_HOME", PROJECT / "data"))
    sides = {"base": base_exe, "new": new_exe}
    envs = {}
    for side in sides:
        d = work / side
        if args.keep and (d / "home").is_dir():
            envs[side] = json.loads((d / "env.json").read_text())
        else:
            envs[side] = make_home(d, data_src)
            (d / "env.json").write_text(json.dumps(envs[side]))
    envs["new"] |= {"TRACK_ANALYZER_PYTHON": "/nonexistent"}

    argv = {"scan": ["scan", "--rescan", args.root], "rescan": ["scan", args.root], "keys": ["keys", "--rescan"],
            "cues": ["cues", "scan"], "grids": ["grids", "check"], "colors": ["colors", "train"],
            "mix": ["analyze", args.mix or "", "--tracklist", *([args.history] if args.history else []),
                    "--out", "mix.json"]}
    out = work / "results.json"
    res = json.loads(out.read_text()) if args.keep and out.exists() else {}
    res |= {"base": args.base, "root": args.root, "machine": f"{platform.machine()} {platform.mac_ver()[0]}",
            "cpus": os.cpu_count(), "runs": res.get("runs", {})}
    for i, step in enumerate(steps):
        order = ("base", "new") if i % 2 == 0 else ("new", "base")
        res["runs"][step] = {}
        for side in order:
            say(f"{step}: {side} …")
            r = run([str(sides[side]), *argv[step]], envs[side], work / side / f"{step}.log")
            res["runs"][step][side] = r
            say(f"{step}: {side} {fmt_t(r['wall_s'])}, cpu {fmt_t(r['cpu_s'])}, biggest process {r['peak_mb']} MB, "
                f"{r['procs']} processes, exit {r['exit']}")
            if r["exit"]:
                say(f"  see {work / side / f'{step}.log'}")
        out.write_text(json.dumps(res, indent=1))
    dbs = [work / s / "data/collection.db" for s in sides]
    if all(d.exists() for d in dbs):
        res["compare"] = compare(*dbs)
        out.write_text(json.dumps(res, indent=1))
        say(f"results: {json.dumps(res['compare'])}")
    text = table(res, args.base)
    print("\n" + text)
    if args.doc:
        write_doc(args.doc, text)
        say(f"table written into {args.doc}")


if __name__ == "__main__":
    main()

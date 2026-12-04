"""Live checks for the track analyzer, run against the real models and data in data/ (TRACK_ANALYZER_HOME).
Read-only: never writes to the caches, databases, Traktor or files. Plain python3 (stdlib only); `timing` runs the
built binary (target/release, or bin/<system>/) in a temporary data folder.

  python3 .claude/skills/audit-analysis/scripts/checks.py            all checks
  python3 .claude/skills/audit-analysis/scripts/checks.py rules cache  only some

Checks: rules, heads, calibration, cache, timing. (Until 2.0 a `bpm` check fed the colour model a changed BPM through
the Python app's internals; the binary has no command for that.)
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from array import array
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]
HOME = Path(os.environ.get("TRACK_ANALYZER_HOME") or ROOT / "data").expanduser()
M = HOME / "models"
CACHE_VERSION = "effnet-bs64-1/v2-main"  # crates/app native.rs CACHE_VERSION: part of every cache key


def _classes(name: str) -> list[str]:
    return json.loads((M / name).read_text())["classes"]


def _maest_present() -> bool:
    return (M / "discogs-maest-30s-pw-519l-2.pb").exists()


def _db(name: str) -> sqlite3.Connection:
    con = sqlite3.connect(f"file:{HOME / name}?mode=ro", uri=True)
    con.row_factory = sqlite3.Row
    return con


def _tracks(con: sqlite3.Connection, where: str = "") -> list[sqlite3.Row]:
    return con.execute(f"SELECT * FROM tracks WHERE type='track' AND error IS NULL {where}").fetchall()


def _key(p: Path) -> str:
    """store::cache_key: sha1 of "version|path|size|whole seconds of mtime"."""
    st = p.stat()
    return hashlib.sha1(f"{CACHE_VERSION}|{p}|{st.st_size}|{int(st.st_mtime)}".encode()).hexdigest()


def rules() -> None:
    """Every style in dj_genres.json exists, and which ones only one model knows."""
    eff = _classes("genre_discogs400-discogs-effnet-1.json")
    mae = _classes("discogs-maest-30s-pw-519l-2.json") if _maest_present() else []
    el = {c.split("---")[1] for c in eff if c.startswith("Electronic---")}
    ml = {c.split("---")[1] for c in mae if c.startswith("Electronic---")}
    rules_file = HOME / "dj_genres.json"  # your own rules, else the shipped ones (as the binary reads them)
    rules_file = rules_file if rules_file.exists() else ROOT / "resources/dj_genres.json"
    print(f"  rules: {rules_file}")
    for g, rule in json.loads(rules_file.read_text())["genres"].items():
        for grp in rule["needs"]:
            for s in grp:
                where = ("EffNet " if s in el else "") + ("MAEST" if s in ml else "")
                if s not in el or s not in ml:
                    print(f"  {g:24} {s:20} only in: {where or 'NEITHER (ignored!)'}")
    print("  (a style only MAEST knows stands in for EffNet at the track's EffNet/MAEST ratio; see calibration)")


def heads() -> None:
    """Input/output node names and positive-class index of every head, from its metadata."""
    for js in sorted(M.glob("*.json")):
        meta = json.loads(js.read_text())
        sch = meta.get("schema", {})
        ins = [i["name"] for i in sch.get("inputs", [])]
        outs = [(o["name"], o.get("output_purpose")) for o in sch.get("outputs", [])]
        cls = meta.get("classes", [])
        print(f"  {js.stem:45} in={ins} out={[o for o, p in outs if p == 'predictions'] or outs[:2]} "
              f"classes={cls[:4]}{'…' if len(cls) > 4 else ''}")
    print("  compare with the hard-coded names in crates/analysis (the heads, MAEST) and crates/nets")


def calibration() -> None:
    """Are EffNet and MAEST scores on the same scale? (label_scores blends them 40/60.)"""
    eff = _classes("genre_discogs400-discogs-effnet-1.json")
    mae = _classes("discogs-maest-30s-pw-519l-2.json")
    rows = _db("cache.db").execute("SELECT e.styles, d.maest_styles FROM emb e JOIN deep d ON d.k=e.k "
                                   "WHERE d.maest_styles IS NOT NULL").fetchall()
    E = [array("f", a) for a, _ in rows]
    Mm = [array("f", b) for _, b in rows]
    if not rows:
        print("  no tracks with both EffNet and MAEST styles cached")
        return
    mean = lambda xs: sum(xs) / len(xs)  # noqa: E731
    mi = {c: i for i, c in enumerate(mae)}
    print(f"  {len(rows)} tracks. top score per track: EffNet {mean([max(e) for e in E]):.3f}, "
          f"MAEST {mean([max(m) for m in Mm]):.3f}; sum: EffNet {mean([sum(e) for e in E]):.2f}, "
          f"MAEST {mean([sum(m) for m in Mm]):.2f}")
    for s in ["Trance", "Progressive Trance", "Techno", "House", "Progressive House", "Neo Trance"]:
        c = "Electronic---" + s
        e = f"{mean([r[eff.index(c)] for r in E]):.3f}" if c in eff else "  -  "
        print(f"  {s:20} EffNet {e}  MAEST {mean([r[mi[c]] for r in Mm]):.3f}")


def cache() -> None:
    """Scanned tracks missing cached pieces (those fall back to EffNet-only genres in regenre/tempo)."""
    cache = _db("cache.db")
    emb = {r[0] for r in cache.execute("SELECT k FROM emb")}
    emb_paths = {r[0] for r in cache.execute("SELECT path FROM emb")}
    maest = {r[0] for r in cache.execute("SELECT k FROM deep WHERE maest_styles IS NOT NULL")}
    miss: dict[str, list[str]] = {}
    n = 0
    for r in _tracks(_db("collection.db")):
        p = Path(r["path"])
        if not p.exists():
            miss.setdefault("file gone", []).append(p.name)
            continue
        n += 1
        k = _key(p)
        if k not in emb and str(p) in emb_paths:
            # the file changed since (tags): the app's next read moves the row to the new key if the length matches
            miss.setdefault("EffNet cache under the file's old key", []).append(p.name)
        elif k not in emb:
            miss.setdefault("no EffNet cache", []).append(p.name)
        elif k not in maest:
            miss.setdefault("no MAEST styles", []).append(p.name)
        if "sync-conflict" in p.name:
            miss.setdefault("Syncthing conflict copy scanned as a track", []).append(p.name)
    print(f"  {n} tracks checked")
    for k, v in miss.items():
        print(f"  {k}: {len(v)}  e.g. {v[:3]}")


def _binary() -> Path:
    system = {"darwin": "macos-arm64", "win32": "windows-x86_64"}.get(sys.platform, "linux-x86_64")
    name = "dj-track-analyzer.exe" if sys.platform == "win32" else "dj-track-analyzer"
    for p in (ROOT / "bin" / system / name, ROOT / "target/release" / name):
        if p.is_file():
            return p
    raise SystemExit("no binary: build it (sh scripts/app-build.sh)")


def timing() -> None:
    """Seconds for the binary's `analyze` of one ~5-7 min track, in a temporary data folder (the real one untouched)."""
    r = _db("collection.db").execute(
        "SELECT path FROM tracks WHERE type='track' AND error IS NULL AND duration_sec BETWEEN 300 AND 420 "
        "AND filename NOT LIKE '%.sync-conflict-%' ORDER BY path LIMIT 1").fetchone()
    p = Path(r["path"])
    print(f"  {p.name}")
    exe = _binary()
    with tempfile.TemporaryDirectory() as tmp:
        models = Path(tmp) / "models"
        models.mkdir()
        for f in M.iterdir():  # the models (and TensorFlow's download) linked, not copied
            (models / f.name).symlink_to(f)
        env = {**os.environ, "TRACK_ANALYZER_HOME": tmp}
        if sys.platform == "darwin":
            env["DYLD_LIBRARY_PATH"] = str(exe.parent)  # a plain cargo build: FFmpeg's dylibs beside it
        t0 = time.time()
        out = subprocess.run([str(exe), "analyze", str(p)], env=env, capture_output=True, text=True)
        wall = time.time() - t0
    if out.returncode:
        print(f"  failed ({out.returncode}): {(out.stderr.strip().splitlines() or ['?'])[-1]}")
        if not shutil.which("rubberband"):
            print("  (no rubberband on PATH either)")
        return
    j = json.loads(out.stdout[out.stdout.index("{"):])
    print(f"  analysis_seconds {j.get('analysis_seconds')}, wall {wall:.1f}s (first run loads the models)")


CHECKS = {"rules": rules, "heads": heads, "calibration": calibration, "cache": cache, "timing": timing}

if __name__ == "__main__":
    os.chdir(ROOT)
    for name in sys.argv[1:] or CHECKS:
        print(f"\n== {name}: {CHECKS[name].__doc__.splitlines()[0]}")
        try:
            CHECKS[name]()
        except Exception as err:
            print(f"  failed: {type(err).__name__}: {err}")

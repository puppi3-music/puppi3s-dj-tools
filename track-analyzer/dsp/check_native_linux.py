"""Linux-only gate (docs/RUST.md stage 15-4b): names that aren't UTF-8, which macOS (APFS) can't make. Each case
runs the binary twice on its own made-up home, once handing the command to the Python app (DJTA_NATIVE=0) and once
on its own (TRACK_ANALYZER_PYTHON=/nonexistent/python), and compares stdout, stderr, the exit code and
collection.db. No real data: the library, Traktor's folder, stand-in model files and stand-in embeddings are made
here.

Kinds of case:
  same  everything identical (the home's path written HOME)
  fail  Python stops with a traceback whose last line is Python's error; the binary prints that line followed by
        " (<the file>: a name that isn't UTF-8; rename it to use it)". Compared without the traceback and that
        ending, and without collection.db (Python may have stored other files before failing).
  rust  the binary's own choice where Python carries the name on (Traktor's own folder, a genre's name; stage
        15-4b): its exit code 1 and its message checked; Python's result printed for the record.
  web / webrust  the same on /api/setup (the tempo views, the newest backup), both servers on their own home.

On a Mac: `sh scripts/linux-gate.sh [case-name ...]` (a linux/amd64 container; docs/RUST.md, "Stage 15-4b"). On Linux:
  NATIVE_NEW_DSP=<the current module's .so> .venv/bin/python dsp/check_native_linux.py [case-name ...]
(NATIVE_SHOW=1 prints both sides of a difference; without NATIVE_NEW_DSP the Python side uses the .venv's module.)
"""
from __future__ import annotations

import json
import os
import re
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BINARY = Path(os.environ.get("NATIVE_BINARY", ROOT / "target/release/dj-track-analyzer"))
PY = ROOT / ".venv/bin/python"
NO_PYTHON = "/nonexistent/python"
E, F = b"\xe9", b"\xff"  # bytes that aren't UTF-8 on their own
NI = b"user/Documents/Native Instruments"


def p(h: Path, *parts: bytes | str) -> bytes:
    """A path under the home as bytes (names that aren't UTF-8 can't be str here)."""
    return os.fsencode(h) + b"".join(b"/" + (x if isinstance(x, bytes) else x.encode()) for x in parts)


def touch(path: bytes, data: bytes = b"") -> None:
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data)


def models(h: Path) -> None:
    """Stand-in model files: the scan checks they're there, and nothing here is analysed."""
    out = subprocess.run([str(PY), "-c", "from dj_track_analyzer import analysis as a; print('\\n'.join(a.MODEL_FILES))"],
                         capture_output=True, text=True, check=True).stdout.split()
    for n in out:
        touch(p(h, "data/models", n))


NML = """<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="20"><HEAD COMPANY="www.native-instruments.com" PROGRAM="Traktor Pro 4"></HEAD>
<COLLECTION ENTRIES="0"></COLLECTION>
<SETS ENTRIES="0"></SETS>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="0"></SUBNODES></NODE></PLAYLISTS>
<INDEXING></INDEXING>
</NML>
"""


def tsi(recordings: str) -> bytes:
    """A Traktor Settings.tsi with Browser.Dir.Recordings set (Traktor's macOS path form)."""
    v = "Macintosh HD" + recordings.replace("/", ":") + ":"
    return f'<?xml version="1.0"?><NIXML><TraktorSettings><Entry Name="Browser.Dir.Recordings" Type="3" Value="{v}"></Entry></TraktorSettings></NIXML>'.encode()


# ---- the fixtures ---------------------------------------------------------------------------------------------

def lib_skips(h: Path) -> None:
    """A library whose only names that aren't UTF-8 are a text file, a hidden folder's audio, an empty folder."""
    models(h)
    os.makedirs(p(h, "lib/sub"))
    touch(p(h, b"lib/caf" + E + b".txt"))
    touch(p(h, b"lib/.h" + F + b"/a.mp3"))
    os.makedirs(p(h, b"lib/d" + E + b"/inner"))
    touch(p(h, b"lib/d" + E + b"/inner/notes" + F))


def lib_bad_audio(h: Path) -> None:
    lib_skips(h)
    touch(p(h, b"lib/d" + E + b"/x" + F + F + b".mp3"))


def lib_bad_sub(h: Path) -> None:
    """The file that isn't UTF-8 in a folder --exclude leaves out (given as UTF-8: the binary's argv is text)."""
    lib_skips(h)
    touch(p(h, b"lib/sub/x" + F + b".mp3"))


def lib_file_link(h: Path) -> None:
    """A file to scan given through a link whose target isn't UTF-8."""
    lib_bad_audio(h)
    os.symlink(p(h, b"lib/d" + E + b"/x" + F + F + b".mp3"), p(h, "f.mp3"))


def lib_link(h: Path) -> None:
    models(h)
    touch(p(h, b"lib/d" + E + b"/notes.txt"))
    os.symlink(p(h, b"lib/d" + E), p(h, "link"))


def lib_link_audio(h: Path) -> None:
    lib_link(h)
    touch(p(h, b"lib/d" + E + b"/x.mp3"))


def cwd_bad(h: Path) -> None:
    models(h)
    os.makedirs(p(h, b"c" + F))


def traktor_junk(h: Path) -> None:
    """Traktor's folder with names that aren't UTF-8 next to it, and a .tsi named so that sets the recordings."""
    models(h)
    touch(p(h, NI, "Traktor 4.5.0/collection.nml"), NML.encode())
    touch(p(h, NI, b"junk" + F))
    touch(p(h, NI, b"Traktor 4.5.0/notes" + F))
    touch(p(h, NI, b"Traktor 4.5.0/x" + F + b".tsi"), tsi(str(h / "lib" / "rec")))
    touch(p(h, "lib/rec/take.mp3"))


def traktor_bad(h: Path) -> None:
    traktor_junk(h)
    touch(p(h, NI, b"Traktor 9" + F + b"/collection.nml"), NML.encode())


def views(h: Path) -> None:
    """Tempo views: one a name that isn't UTF-8 (left out), one real; Traktor backups, the newest fine."""
    traktor_junk(h)
    for n in (b"at-145", b"at-1" + F):
        os.makedirs(p(h, b"data/" + n), exist_ok=True)
        sqlite3.connect(os.fsdecode(p(h, b"data/" + n + b"/collection.db"))).close()
    pre = b"Traktor 4.5.0/collection.nml.before-track-analyzer-"
    touch(p(h, NI, pre + b"2026-01-01" + F))
    touch(p(h, NI, pre + b"2026-02-01"))


def backup_bad(h: Path) -> None:
    views(h)
    touch(p(h, NI, b"Traktor 4.5.0/collection.nml.before-track-analyzer-2026-03-01" + F))


TRAIN_SEED = r"""
import os, sys, sqlite3, numpy as np
from pathlib import Path
from dj_track_analyzer import analysis as a, collection as c
h = sys.argv[1]
rng = np.random.default_rng(7)
centre = {g: rng.normal(size=1280).astype(np.float32) for g in ("House", "Techno", "bg")}
def put(path, g):
    p = Path(os.fsdecode(path))
    a.cache_put(p, 180.0, (centre[g] + 0.3 * rng.normal(size=1280)).astype(np.float32), rng.random(400).astype(np.float32))
for g in ("House", "Techno"):
    for i in range(4):
        put(f"{h}/ex/{g}/{g.lower()}{i}.mp3".encode(), g)
con = c.db()
for i in range(40):
    f = f"{h}/lib/bg{i:02d}.mp3"
    put(f.encode(), "bg")
    con.execute("INSERT INTO tracks (path, type) VALUES (?, 'track')", (f,))
con.commit()
"""


def train_fix(h: Path, bad_dir: bool = False, all_bad: bool = False) -> None:
    models(h)
    for g in ("House", "Techno"):
        for i in range(4):
            touch(p(h, f"ex/{g}/{g.lower()}{i}.mp3"), b"x" * (100 + i))
    for i in range(40):
        touch(p(h, f"lib/bg{i:02d}.mp3"), b"y" * (200 + i))
    touch(p(h, b"ex/House/b" + F + b".mp3"))      # an example whose name isn't UTF-8: skipped_files
    touch(p(h, b"ex/House/n" + F + b".txt"))      # not audio: never listed
    touch(p(h, b"ex/.h" + F + b"/x.mp3"))         # a hidden folder: never a genre
    if bad_dir:
        touch(p(h, b"ex/Te" + F + b"/c.mp3"))     # a genre named with bytes that aren't UTF-8
    env = {**os.environ, "HOME": str(h / "user"), "TRACK_ANALYZER_HOME": str(h / "data")}
    if not all_bad:
        subprocess.run([str(PY), "-c", TRAIN_SEED, str(h)], env=env, check=True)


def train_none(h: Path) -> None:
    """No example readable (every one's name isn't UTF-8): Python's ValueError comes before any report."""
    models(h)
    touch(p(h, b"ex/A/a" + F + b".mp3"))
    touch(p(h, b"ex/B/b" + E + b".mp3"))


CASES = [
    # (name, kind, fixture, argv, cwd under the home or None[, extra environment])
    ("scan-skips", "same", lib_skips, ["scan", "@/lib", "--workers", "1"], None),
    ("scan-skips-again", "same", lib_skips, ["scan", "@/lib", "--workers", "1", "--csv", "@/out.csv"], None),
    ("scan-bad-audio", "fail", lib_bad_audio, ["scan", "@/lib", "--workers", "1"], None),
    ("scan-bad-excluded", "same", lib_bad_sub, ["scan", "@/lib", "--workers", "1", "--exclude", "@/lib/sub"], None),
    ("scan-bad-file-root", "fail", lib_file_link, ["scan", "@/f.mp3", "--workers", "1"], None),
    ("scan-link", "same", lib_link, ["scan", "@/link", "--workers", "1"], None),
    ("scan-link-audio", "fail", lib_link_audio, ["scan", "@/link", "--workers", "1"], None),
    ("scan-cwd", "same", cwd_bad, ["scan", "sub", "--workers", "1"], b"c" + F),
    ("traktor-junk", "same", traktor_junk, ["scan", "--traktor", "@/lib", "--workers", "1"], None),
    ("traktor-junk-hype", "same", traktor_junk, ["hype", "--limit", "2"], None),
    ("traktor-bad-folder", "rust", traktor_bad, ["scan", "--traktor", "--workers", "1"], None),
    ("setup-views", "web", views, ["/api/setup"], None),
    ("setup-backup-bad", "webrust", backup_bad, ["/api/setup"], None),
    # the report's skipped_files hold the name: Python's stdout writes its bytes in a C.UTF-8 locale (surrogateescape)
    # and raises in another UTF-8 locale, after the model is saved
    ("train", "same", train_fix, ["train", "@/ex"], None),
    ("train-strict-locale", "fail", train_fix, ["train", "@/ex"], None, {"LANG": "en_US.UTF-8"}),
    ("train-by-tag", "same", train_fix, ["train", "@/ex", "--by-tag"], None),
    ("train-none", "same", train_none, ["train", "@/ex"], None),
    ("train-bad-genre", "rust", lambda h: train_fix(h, bad_dir=True), ["train", "@/ex"], None),
]

TRACEBACK = re.compile(r"Traceback \(most recent call last\):\n(?:[ ].*\n)*")
SUFFIX = re.compile(r" \([^\n]*: a name that isn't UTF-8; rename it to use it\)$", re.M)
STAMP = re.compile(r"\d{4}-\d\d-\d\d[ T]\d\d:\d\d(:\d\d)?")
TF_LOG = re.compile(r"^STAMP\.\d+: [IWE] external/.*\n", re.M)  # TensorFlow's start-up lines (either side may load it)


SHIM = r'''"""The Python side's track_analyzer_dsp for the Linux gate: the published wheel (so Python's path code runs as
Python, not through the library ports under test) plus the current module's ml_* and cache_* functions and Ml* classes (train's fit, and its cache lookup as the app makes it)."""
import importlib.machinery as _m
import importlib.util as _u
import os as _os


def _load(path):
    loader = _m.ExtensionFileLoader("track_analyzer_dsp", path)
    spec = _u.spec_from_file_location("track_analyzer_dsp", path, loader=loader)
    mod = _u.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


_old = _load(_os.environ["DJTA_OLD_DSP"])
_new = _load(_os.environ["DJTA_NEW_DSP"])
globals().update({k: getattr(_old, k) for k in dir(_old) if not k.startswith("__")})
globals().update({k: getattr(_new, k) for k in dir(_new) if k.startswith(("ml_", "Ml", "cache_"))})
'''
SHIM_DIR: Path | None = None


def shim(tmp: Path) -> None:
    """NATIVE_NEW_DSP=<the current module's .so>: the Python side gets the .venv's published module (its path code
    then runs as Python, not through the library ports this checks) plus the current ml_* functions (train's fit)."""
    global SHIM_DIR
    new = os.environ.get("NATIVE_NEW_DSP")
    if not new:
        return
    SHIM_DIR = tmp / "shim"
    (SHIM_DIR / "track_analyzer_dsp").mkdir(parents=True)
    (SHIM_DIR / "track_analyzer_dsp" / "__init__.py").write_text(SHIM)
    old = subprocess.run([str(PY), "-c", "import track_analyzer_dsp as m; print(m.__file__)"], capture_output=True, text=True,
                         check=True).stdout.strip()
    if old.endswith("__init__.py"):  # a package: its extension next to it
        old = next(str(x) for x in Path(old).parent.glob("*.so"))
    os.environ.update(DJTA_OLD_DSP=old, DJTA_NEW_DSP=new)


def env_for(h: Path, rust: bool, extra: dict | None = None) -> dict:
    env = {k: v for k, v in os.environ.items() if k not in ("DJTA_NATIVE", "DJTA_PARSE_ONLY", "TRACK_ANALYZER_TRAKTOR_CLOSED")}
    env.update(HOME=str(h / "user"), TRACK_ANALYZER_HOME=str(h / "data"), COLUMNS="80", LANG="C.UTF-8")
    env.update(extra or {})
    if rust:
        env["TRACK_ANALYZER_PYTHON"] = NO_PYTHON
    else:
        env["DJTA_NATIVE"] = "0"
        if SHIM_DIR:
            env["PYTHONPATH"] = str(SHIM_DIR)
    return env


def norm(s: str, h: Path) -> str:
    return TF_LOG.sub("", STAMP.sub("STAMP", s.replace(str(h), "HOME")))


def tables(h: Path) -> dict:
    db = h / "data" / "collection.db"
    if not db.exists():
        return {}
    con = sqlite3.connect(db)
    out = {}
    for (t,) in con.execute("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name"):
        rows = [tuple("HOME" + v[len(str(h)):] if isinstance(v, str) and v.startswith(str(h)) else v for v in r)
                for r in con.execute(f"SELECT * FROM {t}")]
        out[t] = sorted(map(repr, rows))
    con.close()
    return out


def run_cli(h: Path, argv: list[str], cwd: bytes | None, rust: bool, extra: dict | None = None) -> dict:
    args = [a.replace("@", str(h), 1) if a.startswith("@") else a for a in argv]
    r = subprocess.run([str(BINARY), *args], capture_output=True, env=env_for(h, rust, extra),
                       cwd=p(h, cwd) if cwd else str(h))
    dec = lambda b: b.decode("utf-8", "backslashreplace")  # noqa: E731
    return {"out": norm(dec(r.stdout), h), "err": norm(dec(r.stderr), h), "code": r.returncode, "db": tables(h)}


def free_port() -> int:
    with socket.socket() as k:
        k.bind(("127.0.0.1", 0))
        return k.getsockname()[1]


def run_web(h: Path, route: str, rust: bool) -> dict:
    port = free_port()
    log = open(h / "web.log", "wb")
    proc = subprocess.Popen([str(BINARY), "web", "--no-open", "--port", str(port)], env=env_for(h, rust), cwd=str(h),
                            stdout=log, stderr=subprocess.STDOUT)
    try:
        for _ in range(600):
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{port}{route}", timeout=60) as r:
                    return {"status": r.status, "body": norm(r.read().decode("utf-8", "backslashreplace"), h)}
            except urllib.error.HTTPError as e:
                return {"status": e.code, "body": norm(e.read().decode("utf-8", "backslashreplace"), h)}
            except (urllib.error.URLError, ConnectionError):
                time.sleep(0.2)
        return {"status": None, "body": (h / "web.log").read_text(errors="replace")[-2000:]}
    finally:
        proc.terminate()
        proc.wait(10)


def setup_parts(body: str) -> dict:
    """The parts of /api/setup the names reach: the tempo views and the newest Traktor backup."""
    try:
        st = json.loads(body)
    except ValueError:
        return {"body": body}
    return {"views": st.get("tempo", {}).get("views"), "backup": st.get("traktor_backup")}


def main(only: list[str]) -> int:
    if sys.platform != "linux":
        raise SystemExit("check_native_linux: Linux only (names that aren't UTF-8)")
    total = bad = 0
    show = os.environ.get("NATIVE_SHOW")
    with tempfile.TemporaryDirectory() as t:
        shim(Path(t))
        for name, kind, fix, argv, cwd, *more in CASES:
            if only and name not in only:
                continue
            total += 1
            sides = {}
            for side in ("python", "rust"):
                h = Path(t) / f"{name}-{side[:2]}"  # the same length: Python's positions in a path match
                (h / "user").mkdir(parents=True)
                (h / "data").mkdir()
                fix(h)
                if kind.startswith("web"):
                    sides[side] = run_web(h, argv[0], side == "rust")
                else:
                    sides[side] = run_cli(h, argv, cwd, side == "rust", *more)
            py, rs = sides["python"], sides["rust"]
            if kind == "same":
                ok = py == rs
            elif kind == "fail":
                pe, re_ = TRACEBACK.sub("", py["err"]), SUFFIX.sub("", rs["err"])
                ok = (py["code"], pe, py["out"]) == (rs["code"], re_, rs["out"]) and "isn't UTF-8" in rs["err"]
                py, rs = {**py, "err": pe, "db": None}, {**rs, "err": re_, "db": None}
            elif kind == "rust":
                ok = rs["code"] == 1 and "a name that isn't UTF-8" in rs["err"] and "\\udc" in rs["err"]
            elif kind == "web":
                py, rs = setup_parts(py["body"]) | {"status": py["status"]}, setup_parts(rs["body"]) | {"status": rs["status"]}
                ok = py == rs
            else:  # webrust: Python can't encode the page's JSON; the binary says why
                ok = rs["status"] not in (200, None) and "a name that isn't UTF-8" in rs["body"]
            bad += not ok
            print(f"u15 {name}: {'ok' if ok else 'DIFFERENT'}" + ("" if kind in ("same", "fail", "web") else f" ({kind}: Python {py.get('code', py.get('status'))})"))
            if (not ok or kind in ("rust", "webrust")) and show:
                for k in ("python", "rust"):
                    x = py if k == "python" else rs
                    print(f"  --- {k}: " + json.dumps(x, ensure_ascii=False, indent=1)[:3000])
    print(f"native-linux: {total - bad} of {total} identical")
    return bad


if __name__ == "__main__":
    raise SystemExit(1 if main(sys.argv[1:]) else 0)

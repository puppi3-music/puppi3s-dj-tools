"""Stage 13-7 (docs/RUST.md): comments.py's `with_hype`, model_files.py's tables, download plan and curl commands,
_warnings.py's route decision and log append in Rust (crates/library text.rs, model_files.rs, warnlog.rs) against the
Python code inside traktor.python_only().

with_hype on odd comments and hypes (Unicode digits and spaces, '·', non-str, bools, huge ints); the tables against
the Python dicts; the plan on made-up model folders (empty files, directories, links, all there, none there); the curl
commands; route on every warnoptions/PYTHONWARNINGS mix; append to new, existing, unwritable and odd targets (the file
bytes after). Every answer and error (type and text) must be the same. The plant `smalls` changes one Rust answer; a
spy fails the step if any of the 6 Rust functions never answered.
"""
from __future__ import annotations

import os
import tempfile
from pathlib import Path

PLANTS = ("smalls",)
FUNCS = ("comments_with_hype", "model_files_tables", "model_files_plan", "model_files_curl_attempts", "warnings_route",
         "warnings_append")

COMMENTS = [None, "", " ", "x", "Hype 07", "x · Hype 07", "x·Hype 07", "x Hype 07 ", "x · Hype 7", "x · Hype 100",
            "x · Hype ٠٧", "x · Hype ²7", "x　·　Hype 07　", "x\nHype 07\n", "Hype 07 · Hype 08",
            " a  b ", "x · ", "·", "· Hype 01", "Purchased at Beatport.com · Hype 10", "x\x1cHype 01", "日本 · Hype 05",
            0, [], 5, b"x", "x\udcff"]
HYPES = [None, 0, 1, 7, 10, 11, 100, -1, -10, True, False, 7.0, "7", 2 ** 70]


def _call(f, *a):
    try:
        r = f(*a)
    except (ValueError, OSError, TypeError, AttributeError) as e:
        return (type(e).__name__, str(e))
    return r


def check(plant: str | None) -> int:
    import track_analyzer_dsp as m

    from dj_track_analyzer import _warnings, comments, model_files, traktor

    if getattr(m, "comments_with_hype", None) is None:
        print("smalls: the module has no comments_with_hype (built before stage 13-7); FAIL")
        return 1
    ran = set()
    real = {f: getattr(m, f) for f in FUNCS}

    def wrap(name):
        def g(*a):
            r = real[name](*a)
            ran.add(name)
            if plant == "smalls" and name == "comments_with_hype" and a[1] == 7:
                r += " "
            return r
        return g

    bad = total = 0

    def same(what, f, *a, after=None):
        nonlocal bad, total
        total += 1
        for k in FUNCS:
            setattr(m, k, wrap(k))
        try:
            mine = (_call(f, *a), after() if after else None)
        finally:
            for k, v in real.items():
                setattr(m, k, v)
        with traktor.python_only():
            ref = (_call(f, *a), after() if after else None)
        if mine != ref or type(mine[0]) is not type(ref[0]):
            bad += 1
            if bad <= 10:
                print(f"  {what}: Rust {mine!r}\n  {' ' * len(what)}  Python {ref!r}")

    for c in COMMENTS:
        for h in HYPES:
            same(f"with_hype {c!r} {h!r}", comments.with_hype, c, h)

    py = [model_files.MODEL_FILES, model_files.MAEST_FILES, model_files.MOOD_FILES, model_files.INSTRUMENT_FILES,
          model_files.EXTRA_HEAD_FILES]
    total += 1
    rs = real["model_files_tables"]()
    ran.add("model_files_tables")
    if [dict(t) for t in rs] != py or [list(t) for t in py] != [[k for k, _ in t] for t in rs]:
        bad += 1
        print("  tables differ")

    with tempfile.TemporaryDirectory() as td:
        t = Path(td)
        all_names = [n for d in py for n in d]
        layouts = {"none": {}, "all": {n: b"x" for n in all_names}, "empty": {n: b"" for n in all_names},
                   "some": {n: b"x" for n in all_names[::3]}, "dirs": {n: None for n in all_names[1::2]},
                   "links": {n: "link" for n in all_names[::2]}}
        for what, lay in layouts.items():
            f = t / what
            f.mkdir()
            (t / "target").write_bytes(b"abc")
            for n, v in lay.items():
                if v is None:
                    (f / n).mkdir()
                    (f / n / "x").write_bytes(b"x")
                elif v == "link":
                    os.symlink(t / ("target" if hash(n) % 2 else "nowhere"), f / n)
                else:
                    (f / n).write_bytes(v)
            for maest in (True, False):
                same(f"plan {what} {maest}", lambda f=f, maest=maest: list(map(tuple, model_files._rs("model_files_plan", f, maest)))
                     if not traktor._python_only.get() else model_files._plan(f, maest))
        same("plan missing folder", lambda: list(map(tuple, model_files._rs("model_files_plan", t / "nope", True)))
             if not traktor._python_only.get() else model_files._plan(t / "nope", True))

        import subprocess
        import shutil
        seen = []
        for curl in ("/usr/bin/curl", "curl", "/a b/curl"):
            for url in ("https://x/y.pb", "", "a b"):
                def run(cmd, *a, **k):
                    seen.append(cmd)
                    return subprocess.CompletedProcess(cmd, 1)
                def fake(url=url, curl=curl):
                    seen.clear()
                    old = subprocess.run, shutil.which, model_files.urllib.request.urlopen, model_files.time.sleep
                    old_log, model_files.log = model_files.log, (lambda *a: None)
                    subprocess.run, shutil.which = run, (lambda _: curl)
                    model_files.urllib.request.urlopen = lambda *a, **k: (_ for _ in ()).throw(OSError("offline"))
                    model_files.time.sleep = lambda s: None
                    try:
                        got = model_files._fetch(url, t / "d.pb"), list(seen)
                        if traktor._python_only.get():  # fixed in Rust only (bugs.md, 15-5d): the stall limit
                            for c in got[1]:
                                i = c.index("--connect-timeout") + 2
                                c[i:i] = ["--speed-limit", "1024", "--speed-time", "30"]
                        return got
                    finally:
                        subprocess.run, shutil.which, model_files.urllib.request.urlopen, model_files.time.sleep = old
                        model_files.log = old_log
                same(f"curl {curl!r} {url!r}", fake)

        old_opts, old_env = list(__import__("sys").warnoptions), os.environ.get("PYTHONWARNINGS")
        import sys
        import warnings
        old_show, old_filters = warnings.showwarning, list(warnings.filters)
        try:
            for opts in ([], ["default"]):
                for env in (None, "", "default", " "):
                    sys.warnoptions[:] = opts
                    if env is None:
                        os.environ.pop("PYTHONWARNINGS", None)
                    else:
                        os.environ["PYTHONWARNINGS"] = env
                    same(f"route {opts} {env!r}", _warnings.route_warnings, t / "w.log")
        finally:
            sys.warnoptions[:] = old_opts
            if old_env is None:
                os.environ.pop("PYTHONWARNINGS", None)
            else:
                os.environ["PYTHONWARNINGS"] = old_env
            warnings.showwarning, warnings.filters[:] = old_show, old_filters

        ro = t / "ro"
        ro.mkdir()
        (t / "afile").write_bytes(b"")
        targets = [("new", t / "a" / "b" / "w.log"), ("existing", t / "e.log"), ("dir", t / "adir"),
                   ("under a file", t / "afile" / "w.log"), ("read only", ro / "w.log")]
        (t / "adir").mkdir()
        ro.chmod(0o500)
        lines = ["2026 [pid 1] x.py:1: UserWarning: x\n  warnings.warn(x)\n", "日本 é\n", "", "a\udcffb\n"]
        try:
            for what, tg in targets:
                for i, line in enumerate(lines):
                    def both(tg=tg, line=line):
                        if traktor._python_only.get():
                            return _warnings._append(tg, line)
                        if _warnings._rs("warnings_append", tg, line) is _warnings._NO:
                            return _warnings._append(tg, line)

                    def after(tg=tg):
                        b = tg.read_bytes() if tg.is_file() else None
                        if tg.is_file():
                            tg.unlink()
                        return b
                    same(f"append {what} {i}", both, after=after)
        finally:
            ro.chmod(0o700)
    missing = [f for f in FUNCS if f not in ran]
    print(f"smalls: {total - bad} of {total} identical" + (f"; Rust never answered {', '.join(missing)}" if missing else ""))
    return int(bad > 0 or bool(missing))


if __name__ == "__main__":
    import sys

    sys.exit(check(sys.argv[1] if len(sys.argv) > 1 else None))

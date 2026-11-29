"""Stage 13-4 (docs/RUST.md): collection.py's scan loop in Rust (crates/library scanloop.rs) against the Python code
inside traktor.python_only(). Read only on the real data: each side works on its own copies of collection.db,
cache.db and 20 real audio files in a temp folder; the workers' analysis is a stand-in (each copied file gets its
real row back, some as errors, odd values or a stop), so no audio is decoded.

- scan: tags written (genre, BPM, key), the DJ app's tracks, an excluded folder, a folder not found, a Syncthing
  conflict copy, a removed file; a rescan with odd results (a bool, numpy floats, an error); Ctrl-C at the 4th
  result; an exception at the 3rd; nothing to do; the answer, every log line (the time left masked), the database
  dumps, the CSV and the files byte for byte, the cache re-keys;
- regenre, refresh_my_genres (predicting and not, each switch mode), my_genres_preview (both modes, limits),
  _migrate_genre_switch on an old file, load_traktor_info (the real DJ app, hand BPMs), main_scan's --write-tags
  check on odd text, fold_bpm of infinity.

The plant `scanloop` drops one key of Rust's scan answer; a spy fails the step if a Rust function never answered.
"""
from __future__ import annotations

import contextlib
import re
import shutil
import sqlite3
import tempfile
import types
from pathlib import Path

from check_colledit import _dump, _mask, _pick_files

PLANTS = ("scanloop",)
NEED = ("scan", "traktor_info", "migrate_genre_switch", "regenre", "refresh_my_genres", "my_genres_preview", "scan_fields")
LEFT = re.compile(r"~\S+ left")
FIELDS = ["genre,bpm,key", " Genre , BPM ", "genre,colour,x,colour", "key,camelot", "bpm,", "GENRE", "ｇenre", "camelot"]


def _call(f, *a, **k):
    try:
        return ("ok", _mask(f(*a, **k)))
    except SystemExit as e:
        return ("SystemExit", str(e))
    except (KeyboardInterrupt, Exception) as e:  # noqa: BLE001 - the exception itself is compared
        return (type(e).__name__, str(e))


def _first_diff(a, b, at=""):
    if isinstance(a, (list, tuple)) and isinstance(b, (list, tuple)):
        for i, (x, y) in enumerate(zip(a, b)):
            if x != y:
                return _first_diff(x, y, f"{at}[{i}]")
        return f"{at} len", len(a), len(b)
    if isinstance(a, dict) and isinstance(b, dict):
        for k in list(a) + [k for k in b if k not in a]:
            if a.get(k) != b.get(k):
                return _first_diff(a.get(k), b.get(k), f"{at}[{k!r}]")
        return f"{at} order", list(a), list(b)
    return at, a, b


@contextlib.contextmanager
def _patched(obj, **kw):
    old = {k: getattr(obj, k) for k in kw}
    for k, v in kw.items():
        setattr(obj, k, v)
    try:
        yield
    finally:
        for k, v in old.items():
            setattr(obj, k, v)


def _side(d: Path, real_db: Path, real_cache: Path, picked: list, mode: list) -> list:
    """Everything that writes, on this side's copies; the answers in order."""
    import numpy as np

    from dj_track_analyzer import analysis, collection, hype

    out: list = []
    logs: list = []
    rekeys: list = []
    db = d / "collection.db"
    shutil.copy2(real_db, db)
    shutil.copy2(real_cache, d / "cache.db")
    music = d / "music"
    (music / "skip").mkdir(parents=True)
    rows = {}
    for i, (src, r) in enumerate(picked):
        dst = (music / "skip" if i % 10 == 9 else music) / f"{i:02d} {src.name}"
        shutil.copy2(src, dst)
        rows[str(dst)] = (i, dict(r))
    conflict = music / f"00 {picked[0][0].stem}.sync-conflict-20261129-1.mp3"
    shutil.copy2(picked[0][0], conflict)
    stop = {"at": None, "kind": None, "n": 0}

    def scan_one(job):
        path, bpm = job
        stop["n"] += 1
        if stop["n"] == stop["at"]:
            raise stop["kind"]("stand-in stop")
        if path not in rows:
            return {"path": path, "error": "stand-in: no row"}
        i, r = rows[path]
        p = Path(path)
        st = p.stat()
        row = r | {"path": path, "folder": str(p.parent), "filename": p.name, "size": st.st_size,
                   "mtime": int(st.st_mtime), "scanned_at": "2026-11-29 12:00", "hype": None, "traktor_bpm": None,
                   "traktor_camelot": None, "traktor_color": None}
        if mode[0] == "odd":
            if i % 5 == 1:
                row["bpm_confidence"] = True
            if i % 5 == 2:
                row["bpm"], row["lufs"] = np.float64(row["bpm"] or 0), np.float32(-8.5)
            if i % 5 == 3:
                row["error"], row["genre"] = "RuntimeError: stand-in", None
            if i % 5 == 4:
                row["color"], row["color_confidence"] = None, 0.125
        return row

    def keys():
        return {analysis._cache_key(p) for p in music.rglob("*") if p.is_file()}

    def run(what, f, *a, **k):
        logs.clear()
        before = keys()  # a key holds the file's mtime: the clock's after a tag write
        res = _call(f, *a, **k)
        now = keys()
        moved = sorted(("<a file's key before>" if a in before else a, "<the file's key now>" if b in now else b)
                       for a, b in rekeys)
        out.append((what, res, [LEFT.sub("~<t> left", x) for x in logs], _dump(db), moved, len(rekeys)))
        rekeys.clear()

    def scan(**k):
        r = collection.scan(k.pop("roots", [str(music)]), workers=1, csv_out=d / "out.csv", **k)
        if "this_run" in r:
            r["this_run"]["minutes"] = "<m>"
        return r | {"csv": (d / "out.csv").read_bytes() if (d / "out.csv").exists() else None,
                    "files": sorted((p.name, p.read_bytes()) for p in music.rglob("*") if p.is_file())}

    with _patched(collection, DB=db, NATIVE_DB=db, log=logs.append, _scan_one=scan_one,
                  _rekey_rows=lambda a, b: rekeys.append((a, b))), \
            _patched(analysis, CACHE_DB=d / "cache.db", log=logs.append), _patched(hype, log=logs.append):
        con = collection.db()
        con.execute("INSERT OR REPLACE INTO tracks (path, error) VALUES (?, NULL)", (str(music / "gone.mp3"),))
        con.execute("INSERT OR REPLACE INTO tracks (path) VALUES (?)", (str(conflict),))
        con.commit()
        con.close()
        mode[0] = "plain"
        run("scan tags + DJ app", scan, rescan=False, tag_fields=["genre", "bpm", "key"], use_traktor=True,
            exclude=[str(music / "skip")])
        run("scan not found", scan, roots=[str(music), str(d / "nowhere")])
        mode[0] = "odd"
        run("rescan odd", scan, rescan=True)
        stop.update(at=stop["n"] + 4, kind=KeyboardInterrupt)
        run("rescan stopped", scan, rescan=True, tag_fields=["camelot"])
        stop.update(at=stop["n"] + 3, kind=RuntimeError)
        run("rescan raising", scan, rescan=True)
        stop.update(at=None)
        run("nothing to do", scan)
        run("regenre", collection.regenre, d / "re.csv")
        for m in ("starter", "both", "mine"):
            with _patched(analysis, my_genres_mode=lambda m=m: m):
                con = collection.db()
                run(f"refresh {m}", collection.refresh_my_genres, con, True)
                run(f"refresh {m} switch only", collection.refresh_my_genres, con, False)
                con.close()
        con = collection.db()
        for m, lim in (("both", 500), ("mine", 3), ("both", -2), ("mine", 0)):
            run(f"preview {m} {lim}", collection.my_genres_preview, con, m, lim)
        collection.set_manual(next(iter(rows)), "bpm", "  141 ")
        run("traktor info", collection.load_traktor_info, None)
        con.close()
        old = d / "old.db"
        shutil.copy2(db, old)
        c = sqlite3.connect(old)
        c.execute("UPDATE tracks SET my_genre=trained_genre, my_genre_confidence=trained_genre_confidence")
        c.commit()
        c.close()
        with _patched(collection, DB=old, NATIVE_DB=old):
            con = sqlite3.connect(old)
            run("migrate", collection._migrate_genre_switch, con)
            out.append(("migrated", _dump(old)))
            con.close()
        for f in FIELDS:
            ns = types.SimpleNamespace(write_tags=f, traktor=False, folders=[])
            run(f"main_scan {f!r}", collection.main_scan, ns)
    return out


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, collection, traktor

    if analysis._rust("collection_scan") is None:
        print("scanloop: the module has no collection_scan (built before stage 13-4); FAIL")
        return 1
    orig, ran, left = analysis._rust, set(), {}

    def spy(name, python=False):
        f = orig(name, python)
        if f is None or python or not name.startswith("collection_"):
            return f

        def g(*a):
            try:
                r = f(*a)
            except NotImplementedError:
                left[name] = left.get(name, 0) + 1
                raise
            ran.add(name[len("collection_"):])
            if plant == "scanloop" and name == "collection_scan" and isinstance(r, dict):
                r.pop("genres", None)
            return r
        return g

    bad = total = 0

    def same(what, mine, ref):
        nonlocal bad, total
        total += 1
        if mine != ref:
            bad += 1
            if bad <= 12:
                where, a, b = _first_diff(mine, ref)
                print(f"  {what} at {where}: Rust {str(a)[:400]}\n  {' ' * len(what)}  Python {str(b)[:400]}")

    same("fold_bpm inf", analysis.fold_bpm(float("inf")), float("inf"))
    real = analysis.HOME / "collection.db"
    con = sqlite3.connect(collection.ro_uri(real), uri=True)
    con.row_factory = sqlite3.Row
    rows = con.execute("SELECT * FROM tracks").fetchall()
    con.close()
    picked = [(Path(r["path"]), dict(r)) for r in _pick_files(rows, 16)][:20]
    with tempfile.TemporaryDirectory() as t:
        t = Path(t).resolve()
        outs = []
        for py in (False, True):
            d = t / ("py" if py else "rs")
            d.mkdir()
            # the same folder name on both sides: paths go into logs, rows and the CSV
            work = t / "side"
            work.mkdir()
            with contextlib.ExitStack() as st:
                if py:
                    st.enter_context(traktor.python_only())
                else:
                    analysis._rust = spy
                    st.callback(setattr, analysis, "_rust", orig)
                outs.append(_side(work, real, analysis.CACHE_DB, picked, ["plain"]))
            for c in analysis._db_local.__dict__.pop("cons", {}).values():  # this side's cache.db copy
                c.close()
            shutil.rmtree(work)
        for a, b in zip(outs[0], outs[1]):
            same(str(a[0]), a, b)
        if len(outs[0]) != len(outs[1]):
            same("steps", len(outs[0]), len(outs[1]))
    missing = set(NEED) - ran
    if missing:
        print(f"  Rust never answered: {sorted(missing)}")
        bad += 1
    if left:
        print(f"  left to Python: {left}")
    print(f"scanloop: {total - bad} of {total} identical ({len(picked)} real files per side); {'FAIL' if bad else 'OK'}")
    return 1 if bad else 0

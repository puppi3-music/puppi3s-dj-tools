"""Stage 13-3 (docs/RUST.md): the rest of collection.py in Rust (crates/library colledit.rs) against the Python code
inside traktor.python_only(). Read only on the real data: each side works on its own copy of collection.db and of a
few real audio files, in a temp folder.

- camelot_to_key / camelot_neighbors on odd codes; _wanted on every real row (each field set, held or not);
- summary, search (every filter and order), mix_suggestions (real titles, paths, odd queries) on the copy;
- holds (hold_matching on and off, too many, none, set_hold, held, holds_list), hand values (set_manual, apply_manual
  after a rescan wrote over them, clearing, bad values, a track not scanned), the feedback log (made from old tables
  the first time, numpy data), colour guesses;
- tag_from_db (dry run, genre/BPM/key, Camelot, multi-genre, your genre, a held genre, a file changed since the scan,
  a missing one), write_tags and untag on the copied files: every answer, log line and cache re-key, the database
  dumps (times masked) and the files byte for byte.

The plant `colledit` changes one Rust search answer; a spy fails the step if a Rust function never answered.
"""
from __future__ import annotations

import contextlib
import os
import re
import shutil
import sqlite3
import tempfile
from pathlib import Path

PLANTS = ("colledit",)
TIME = re.compile(r"^\d{4}-\d\d-\d\d \d\d:\d\d(:\d\d)?$")
NEED = ("hold_tables", "held", "set_hold", "holds_list", "hold_matching", "hold_matching_result", "manual",
        "apply_manual", "set_manual", "feedback_table", "log_feedback", "feedback_counts", "guess_table", "add_guesses",
        "unchecked_guesses", "accept_guesses", "camelot_to_key", "camelot_neighbors", "wanted", "write_tags",
        "tag_from_db", "untag", "summary", "search", "mix_suggestions")
CODES = ["8A", "8b", " 12B ", "1A", "13A", "0B", "8C", "A", "", "-3A", "+5B", "08A", "x8A", "8", "١A", "8AA", "99999999999999999999999A"]
FIELD_SETS = [["genre"], ["bpm"], ["key"], ["camelot"], ["genre", "bpm", "key"], ["genre", "bpm", "camelot"], []]


def _mask(x):
    if isinstance(x, str) and TIME.match(x):
        return "<time>"
    if isinstance(x, dict):
        return {k: _mask(v) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return type(x)(_mask(v) for v in x)
    if isinstance(x, set):
        return sorted(x)
    return x


def _call(f, *a, **k):
    try:
        return ("ok", _mask(f(*a, **k)))
    except SystemExit as e:
        return ("SystemExit", str(e))
    except (ValueError, OSError, TypeError, KeyError, IndexError, sqlite3.Error) as e:
        return (type(e).__name__, str(e))


def _dump(db: Path) -> list:
    con = sqlite3.connect(db)
    out = []
    for (name,) in con.execute("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name"):
        rows = con.execute(f"SELECT * FROM \"{name}\"").fetchall()
        cols = [d[0] for d in con.execute(f"SELECT * FROM \"{name}\" LIMIT 0").description]
        if name == "tracks":  # a tag write's mtime is the clock's: right if it is the file's
            mi, pi = cols.index("mtime"), cols.index("path")
            rows = [tuple("<mtime ok>" if i == mi and os.path.exists(r[pi]) and v == int(os.stat(r[pi]).st_mtime) else v
                          for i, v in enumerate(r)) for r in rows]
        out.append((name, cols, sorted((_mask(tuple(r)) for r in rows), key=repr)))
    con.close()
    return out


def _pick_files(rows, n=24) -> list:
    """Real tracks of each extension, small ones first."""
    by_ext: dict[str, list] = {}
    for r in rows:
        p = Path(r["path"])
        if not r["error"] and p.is_file():
            by_ext.setdefault(p.suffix.lower(), []).append((p.stat().st_size, r))
    out = []
    for ext in sorted(by_ext):
        out += [r for _, r in sorted(by_ext[ext], key=lambda x: x[0])[: max(2, n // len(by_ext))]]
    return out[:n + len(by_ext)]


def _other_formats(first, d: Path) -> list:
    """The first real track as 5 s of each other tag format (the collection may be all MP3)."""
    import subprocess

    from dj_track_analyzer import analysis

    ff = analysis.find_tool("ffmpeg")
    if not ff:
        print("  (no ffmpeg: only the collection's own formats tagged)")
        return []
    d.mkdir()
    out = []
    for ext in (".flac", ".wav", ".aiff", ".m4a", ".ogg", ".opus"):
        dst = d / f"clip{ext}"
        subprocess.run([ff, "-v", "error", "-y", "-t", "5", "-i", str(first[0]), "-map", "0:a", str(dst)], check=True)
        for _ in range(2):  # two copies of each
            out.append((dst, first[1] | {"genre": first[1]["genre"] or "House"}))
    return out


def _side(py: bool, d: Path, real_db: Path, picked: list, spy, orig) -> list:
    """Everything that writes, on this side's copy; the answers in order."""
    import numpy as np

    from dj_track_analyzer import analysis, collection, traktor

    out: list = []
    logs: list = []
    rekeys: list = []
    db = d / "collection.db"
    shutil.copy2(real_db, db)
    music = d / "music"
    music.mkdir()
    con = sqlite3.connect(db)
    con.execute("DROP TABLE IF EXISTS feedback")
    for t in ("original_tags", "manual", "genre_keep", "color_keep", "color_guess"):
        con.execute(f"DROP TABLE IF EXISTS {t}")
    con.execute("CREATE TABLE IF NOT EXISTS cue_ignore (path TEXT, hotcue INTEGER, from_ms REAL, to_ms REAL, at TEXT)")
    con.execute("INSERT INTO cue_ignore VALUES ('/x/a.mp3', 2, 1000.5, 2000, '2026-11-01 10:00')")
    con.execute("CREATE TABLE IF NOT EXISTS grid_ignore (path TEXT, bpm REAL, grid_ms REAL, at TEXT)")
    con.execute("INSERT INTO grid_ignore VALUES ('/x/b.mp3', 128.0, 12.25, '2026-11-02 10:00')")
    con.execute("CREATE TABLE genre_keep (path TEXT PRIMARY KEY, genre TEXT, at TEXT)")
    con.execute("INSERT INTO genre_keep VALUES ('/x/c.mp3', 'Trance', '2026-11-03 10:00')")
    new_paths = []
    for i, (src, r) in enumerate(picked):
        dst = music / f"{i:02d} {src.name}"
        shutil.copy2(src, dst)
        st = dst.stat()
        row = dict(r) | {"path": str(dst), "folder": str(music), "size": st.st_size, "mtime": int(st.st_mtime)}
        if i % 7 == 3:
            row["traktor_camelot"] = ["8A", "11B", "13A", "8C"][i % 4]
        if i % 5 == 1:
            row["cnn_key"] = "A"  # a key without its scale
        con.execute(f"INSERT OR REPLACE INTO tracks ({', '.join(row)}) VALUES ({', '.join('?' * len(row))})", list(row.values()))
        new_paths.append(str(dst))
    con.commit()
    con.close()
    old = (collection.DB, collection.HOME, collection.NATIVE_DB, collection.log, collection._rekey_rows)
    collection.DB, collection.HOME, collection.NATIVE_DB = db, d, db
    collection.log = lambda m: logs.append(m)
    collection._rekey_rows = lambda a, b: rekeys.append((a, b))
    if not py:
        analysis._rust = spy
    ctx = traktor.python_only() if py else contextlib.nullcontext()
    try:
        with ctx:
            c = collection.db()
            out.append(_call(collection.summary, c))
            for kw in SEARCHES:
                out.append(_call(collection.search, **kw))
            titles = [r["title"] for _, r in picked if r["title"]][:10] + [r["path"] for _, r in picked[:5]]
            for qy in titles + ["~/nothing", "", "%", "zzzz-no-such"]:
                for kw in ({}, {"same_genre": False}, {"bpm_tolerance_pct": 10, "limit": 3}, {"bpm_tolerance_pct": 2.5}):
                    out.append(_call(collection.mix_suggestions, qy, **kw))
            # holds
            out.append(_call(collection.holds_list))
            out.append(_call(collection.hold_matching, "genre", Path(new_paths[0]).name[:12], True))
            out.append(_call(collection.hold_matching, "colour", Path(new_paths[1]).name[:12], True))
            out.append(_call(collection.hold_matching, "genre", "music", True))  # too many
            out.append(_call(collection.hold_matching, "genre", "no-such-thing", True))
            out.append(_call(collection.held, "genre"))
            out.append(_call(collection.held, "colour"))
            out.append(_call(collection.set_hold, "colour", {new_paths[2]: "Red", new_paths[3]: None}))
            out.append(_call(collection.set_hold, "colour", {new_paths[2]: "Red"}))  # already held: 0
            out.append(_call(collection.holds_list))
            out.append(_call(collection.hold_matching, "colour", Path(new_paths[2]).name[:12], False))
            out.append(_call(collection.hold_matching, "colour", "no-such-thing", False))
            out.append(_call(collection.held, "nope"))
            # hand values
            for p, f, v in ((new_paths[4], "genre", "My Genre"), (new_paths[4], "hype", "7"), (new_paths[5], "bpm", "133.5"),
                            (new_paths[5], "hype", " 8 "), (new_paths[6], "hype", "x"), (new_paths[6], "bpm", "fast"),
                            ("/not/scanned.mp3", "genre", "X"), (new_paths[7], "bpm", "1e2")):
                out.append(_call(collection.set_manual, p, f, v))
            out.append(_call(collection.manual))
            c.execute("UPDATE tracks SET genre='Rescanned', my_genre=NULL, hype=3, traktor_bpm=120 WHERE path IN (?, ?)",
                      (new_paths[4], new_paths[5]))
            c.commit()
            out.append(_call(collection.apply_manual, c))
            out.append(_call(collection.apply_manual, c))  # nothing left to put back
            out.append(_call(collection.set_manual, new_paths[4], "hype", None))
            out.append(_call(collection.set_manual, new_paths[8], "genre", None))  # never set
            # feedback, guesses
            out.append(_call(collection.feedback_counts))
            out.append(_call(collection.log_feedback, "grid_ignore", [(new_paths[0], {"bpm": 128.0, "on": True, "é": "ü"})]))
            out.append(_call(collection.log_feedback, "grid_ignore", [(new_paths[1], {"reading": np.array([1.5, 2.0])})]))
            out.append(_call(collection.log_feedback, "x", []))
            out.append(_call(collection.feedback_counts))
            out.append(_call(collection.add_guesses, {new_paths[0]: 1, new_paths[1]: 7, new_paths[2]: 3}))
            out.append(_call(collection.unchecked_guesses, {new_paths[0]: 1, new_paths[1]: 6, new_paths[2]: 3.0}))
            out.append(_call(collection.accept_guesses, [new_paths[0], "/nope"]))
            out.append(_call(collection.unchecked_guesses, {new_paths[0]: 1, new_paths[2]: 3}))
            # tags
            os.utime(new_paths[9], (1, 1))  # changed since the scan
            os.remove(new_paths[10])  # missing
            for kw in ({"fields": ["genre", "bpm", "key"], "dry_run": True}, {"fields": ["genre", "bpm", "key"], "multi": True, "dry_run": True},
                       {"fields": ["genre"], "min_score": 0.6, "dry_run": True}, {"fields": ["genre"], "use_my_genre": True, "dry_run": True},
                       {"fields": ["genre", "bpm", "key"]}, {"fields": ["genre", "bpm", "key"]},
                       {"fields": ["camelot", "genre"], "multi": True, "multi_ratio": 0.5, "max_genres": 2},
                       {"fields": ["bpm"], "roots": [str(music / "nope")]}):
                out.append(_call(collection.tag_from_db, kw.pop("roots", [str(music)]), **kw))
            r0 = dict(c.execute("SELECT * FROM tracks WHERE path=?", (new_paths[11],)).fetchone())
            out.append(_call(collection.write_tags, Path(new_paths[11]), r0 | {"genre": "Direct"}, ["genre", "camelot"], c))
            out.append(_call(collection.write_tags, Path(new_paths[10]), r0, ["genre"], c))
            out.append(_call(collection.untag, [str(music)], True))
            out.append(_call(collection.untag, [str(music)]))
            out.append(_call(collection.untag, None))
            c.close()
    finally:
        collection.DB, collection.HOME, collection.NATIVE_DB, collection.log, collection._rekey_rows = old
        analysis._rust = orig
    out.append(("logs", [m.replace(str(d), "<d>") for m in logs]))
    out.append(("rekeys", len(rekeys)))
    out.append(("files", [(Path(p).name, Path(p).read_bytes()) if os.path.exists(p) else (Path(p).name, None) for p in new_paths]))
    out.append(("db", _dump(db)))
    return [_strip(x, str(d)) for x in out]


def _strip(x, d):
    if isinstance(x, str):
        return x.replace(d, "<d>")
    if isinstance(x, dict):
        return {_strip(k, d): _strip(v, d) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return type(x)(_strip(v, d) for v in x)
    return x


SEARCHES = [{}, {"genre": "trance"}, {"genre": "house", "order": "genre"}, {"bpm_min": 125, "bpm_max": 130.5},
            {"camelot": "8a"}, {"camelot": " 8A ", "harmonic": True}, {"text": "mix", "track_type": None},
            {"track_type": "mix", "order": "recent"}, {"color": " red ", "order": "color"}, {"order": "key", "limit": 5},
            {"order": "loudness"}, {"order": "artist", "limit": 1000}, {"order": "nope"}, {"exact_genre": "Techno"},
            {"exact_genre": "", "genre": ""}, {"camelot": "x", "harmonic": True}, {"bpm_min": 0, "limit": 0}]


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, collection, traktor

    if analysis._rust("collection_tag_from_db") is None:
        print("colledit: the module has no collection_tag_from_db (built before stage 13-3); FAIL")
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
            if plant == "colledit" and name == "collection_search" and r["tracks"]:
                r["tracks"] = r["tracks"][1:]
            return r
        return g

    bad = total = 0

    def same(what, mine, ref):
        nonlocal bad, total
        total += 1
        if mine != ref:
            bad += 1
            if bad <= 12:
                print(f"  {what}: Rust {str(mine)[:400]}\n  {' ' * len(what)}  Python {str(ref)[:400]}")

    def both(what, f, *a):
        analysis._rust = spy
        try:
            mine = _call(f, *a)
        finally:
            analysis._rust = orig
        with traktor.python_only():
            ref = _call(f, *a)
        same(what, mine, ref)

    for code in CODES:
        both(f"camelot_to_key {code!r}", collection.camelot_to_key, code)
        both(f"camelot_neighbors {code!r}", collection.camelot_neighbors, code)
    real = analysis.HOME / "collection.db"
    con = sqlite3.connect(collection.ro_uri(real), uri=True)
    con.row_factory = sqlite3.Row
    rows = con.execute("SELECT * FROM tracks").fetchall()
    con.close()
    for i, r in enumerate(rows):
        for fields in FIELD_SETS:
            both(f"wanted {r['path']} {fields}", collection._wanted, dict(r), fields, {r["path"]} if i % 4 == 0 else set())
    with tempfile.TemporaryDirectory() as t:
        t = Path(t).resolve()  # as tag_from_db resolves its roots
        picked = [(Path(r["path"]), dict(r)) for r in _pick_files(rows)]
        picked += _other_formats(picked[0], t / "formats")
        outs = []
        for py in (False, True):
            d = t / ("py" if py else "rs")
            d.mkdir()
            outs.append(_side(py, d, real, picked, spy, orig))
        for i, (a, b) in enumerate(zip(outs[0], outs[1])):
            same(f"step {i}", a, b)
        if len(outs[0]) != len(outs[1]):
            same("steps", len(outs[0]), len(outs[1]))
    missing = set(NEED) - ran
    if missing:
        print(f"  Rust never answered: {sorted(missing)}")
        bad += 1
    if left:
        print(f"  left to Python: {left}")
    print(f"colledit: {total - bad} of {total} identical ({len(picked)} real files tagged per side); {'FAIL' if bad else 'OK'}")
    return 1 if bad else 0

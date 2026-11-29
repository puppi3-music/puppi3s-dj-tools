"""Stage 13-2 (docs/RUST.md): collection.py's scan side in Rust (crates/library collection.rs) against the Python code
inside traktor.python_only(). Read only on the real data: nothing real is written.

- find_audio over the real collection's folders, then over a made-up tree (hidden folders and files, "._" files,
  upper-case and double extensions, a decomposed accent, a link to a folder and a broken link, "a b" next to "a",
  a file as a root, a missing root);
- nfc, sync_conflict, under and _missing_for_good on every path in collection.db plus odd ones;
- to_row on every real track with an analysis result rebuilt from its row (and odd results: no loudness, empty
  genres, a string duration, NaN scores, instruments with vocals inside, each genre switch mode);
- on two copies of collection.db (one per side): db() (also on an old file without the genre-switch columns and on a
  new one), save_row of every row with KEEP_ON_RESCAN columns emptied, store_traktor_info with the real DJ app's
  BPM/key and a made-up set, _drop_decomposed_duplicates with planted decomposed rows, and export_csv: the database
  dumps and the CSV files byte for byte.

The plant `collection` changes one Rust CSV byte; a spy fails the step if Rust answered nothing.
"""
from __future__ import annotations

import contextlib
import math
import os
import shutil
import sqlite3
import tempfile
import unicodedata
from pathlib import Path

PLANTS = ("collection",)


def _call(f, *a):
    try:
        r = f(*a)
    except SystemExit as e:
        return ("SystemExit", str(e))
    except (ValueError, OSError, TypeError, KeyError, IndexError, AttributeError) as e:
        return (type(e).__name__, str(e))
    if isinstance(r, dict):
        r = {k: v for k, v in r.items() if k != "scanned_at"} | {"scanned_at?": bool(r.get("scanned_at"))}
    if isinstance(r, list):
        return [str(x) for x in r]
    return r if r is None or isinstance(r, (bool, int, float, str, dict, tuple)) else str(r)


def _eq(a, b) -> bool:
    if isinstance(a, float) and isinstance(b, float) and math.isnan(a) and math.isnan(b):
        return True
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(_eq(a[k], b[k]) and type(a[k]) is type(b[k]) for k in a)
    return a == b and type(a) is type(b)


def _result(row: sqlite3.Row) -> dict:
    """An analyze_file result that gives this row back (as near as the row tells)."""
    r = dict(row)
    sec = int(r["duration_sec"] or 0)
    out = {"type": r["type"], "duration": f"{sec // 60}:{sec % 60:02d}", "bpm": r["bpm"],
           "bpm_confidence": r["bpm_confidence"], "key": r["key"], "camelot": r["camelot"],
           "key_strength": r["key_strength"], "cnn_key": r["cnn_key"], "cnn_camelot": r["cnn_camelot"],
           "cnn_confidence": r["cnn_confidence"], "approachability": r["approachability"],
           "loudness": {"integrated_lufs": r["lufs"], "loudness_range_lu": r["loudness_range"]},
           "dj_genre": [{"genre": r[g], "score": r[s]} for g, s in (("genre", "genre_score"), ("genre_2", "genre_2_score"),
                                                                    ("genre_3", "genre_3_score")) if r[g]],
           "color": {"color": r["color"], "position": r["color_position"], "confidence": r["color_confidence"]},
           "mood": {m[5:]: r[m] for m in r if m.startswith("mood_")}}
    inst = {}
    for part in (r["instruments"] or "").split("; "):
        if " " in part:
            k, v = part.rsplit(" ", 1)
            inst[k] = float(v) + 0.001
    if "vocals" in inst:
        out["vocal_share"] = inst.pop("vocals")
    out["instruments"] = inst
    out["discogs_styles"] = [{"style": p.rsplit(" ", 1)[0], "score": float(p.rsplit(" ", 1)[1]) + 0.004}
                             for p in (r["styles"] or "").split("; ") if " " in p]
    if r["trained_genre"]:
        out["my_genre"] = [{"genre": r["trained_genre"], "confidence": r["trained_genre_confidence"]}]
    if r["nearest_genre"]:
        out["my_genre_nearest"] = {"genre": r["nearest_genre"], "confidence": r["nearest_genre_confidence"]}
    return out


ODD_RESULTS = [
    None, {}, {"duration": "3:05"}, {"loudness": {"integrated_lufs": -8.0, "loudness_range_lu": 5}},
    {"loudness": {"integrated_lufs": -8.0, "loudness_range_lu": 5}, "duration": "1:02:03", "dj_genre": [],
     "instruments": {"piano": 0.125, "bass": 0.125, "synthesizer": 0.5, "vocals": 0.9, "drums": 0.09, "x": 1},
     "vocal_share": 0.375, "discogs_styles": [{"style": "Techno", "score": 0.005}], "styles_error": "styles: x",
     "mood": {"happy": float("nan")}, "color": None, "my_genre": [{"genre": "Mine", "confidence": 0.5}]},
    {"loudness": {"integrated_lufs": None, "loudness_range_lu": None}, "instruments": {"vocal_share": 0.2, "bass": 0.3},
     "vocal_share": 0.4, "dj_genre": [{"genre": "A", "score": 1}, {"genre": "B", "score": True}],
     "my_genre_nearest": {"genre": "Near", "confidence": 0.25}},
    {"loudness": {}}, {"duration": None, "loudness": {"integrated_lufs": 1, "loudness_range_lu": 2}},
    {"dj_genre": "House", "loudness": {"integrated_lufs": 1, "loudness_range_lu": 2}},
    {"color": "Red", "loudness": {"integrated_lufs": 1, "loudness_range_lu": 2}},
    {"instruments": {"bass": "high"}, "loudness": {"integrated_lufs": 1, "loudness_range_lu": 2}},
]

ODD_PATHS = ["/Volumes/NoSuchDisk/Tracks/a.mp3", "/Volumes", "/media/me/disk/a.mp3", "/mnt/x/a.mp3", "relative/a.mp3",
             "/a/b.sync-conflict-20260101-120000-ABC.mp3", "/a/b.sync-conflict-x/c.mp3", "/tmp/Café.mp3",
             "//net/share/a.mp3", "/", "", "/a/./b//c.mp3", "~/Music/x.mp3"]


def _tree(t: Path) -> list[str]:
    (t / "a").mkdir()
    (t / "a b").mkdir()
    (t / ".hidden").mkdir()
    (t / "a" / "sub").mkdir()
    for p in ("a/x.mp3", "a b/x.mp3", "a/sub/Y.MP3", ".hidden/z.mp3", "a/._x.mp3", "a/.y.mp3", "a/w.flac.txt",
              "a/v.tar.flac", "a/Café.mp3", "a/Café 2.m4a", "a/noext", "a/k.WaV", "a/stem.stem.mp4", "top.aiff"):
        (t / p).write_bytes(b"x")
    os.symlink(t / "a", t / "link-to-a")
    os.symlink(t / "nowhere.mp3", t / "a" / "broken.mp3")
    return [str(t), str(t / "a"), str(t / "top.aiff"), str(t / "missing"), str(t / "a b") + "/", "~/nonexistent-root-x"]


def _dump(db: Path) -> list:
    con = sqlite3.connect(db)
    out = [tuple(r) for r in con.execute("SELECT * FROM tracks ORDER BY path")]
    out += [tuple(r) for r in con.execute("SELECT type, name, sql FROM sqlite_master ORDER BY name")]
    con.close()
    return out


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, collection, library, traktor

    if analysis._rust("collection_to_row") is None:
        print("collection: the module has no collection_to_row (built before stage 13-2); FAIL")
        return 1
    orig, ran, left = analysis._rust, [], {}

    def spy(name, python=False):
        f = orig(name, python)
        if f is None or python:
            return f

        def g(*a):
            try:
                r = f(*a)
            except NotImplementedError:
                left[name] = left.get(name, 0) + 1
                raise
            ran.append(name)
            if plant == "collection" and name == "collection_export_csv_text":
                r = r.replace(",", ";", 1)
            return r
        return g

    bad = total = 0

    def same(what, f, *a):
        nonlocal bad, total
        total += 1
        analysis._rust = spy
        try:
            mine = _call(f, *a)
        finally:
            analysis._rust = orig
        with traktor.python_only():
            ref = _call(f, *a)
        if not _eq(mine, ref):
            bad += 1
            if bad <= 10:
                print(f"  {what}: Rust {str(mine)[:300]}\n  {' ' * len(what)}  Python {str(ref)[:300]}")

    real = analysis.HOME / "collection.db"
    con = sqlite3.connect(collection.ro_uri(real), uri=True)
    con.row_factory = sqlite3.Row
    rows = con.execute("SELECT * FROM tracks").fetchall()
    con.close()
    paths = [r["path"] for r in rows]
    folders = sorted({r["folder"] for r in rows if r["folder"]})
    roots = [f for f in folders if not any(f != g and collection.under(f, g) for g in folders)]
    same("find_audio real", collection.find_audio, roots)
    with tempfile.TemporaryDirectory() as t:
        tree = _tree(Path(t).resolve())
        same("find_audio tree", collection.find_audio, tree)
        for r in tree:
            same(f"find_audio {r}", collection.find_audio, [r])
    for p in paths + ODD_PATHS:
        same(f"nfc {p}", collection.nfc, p)
        same(f"sync_conflict {p}", collection.sync_conflict, p)
        same(f"missing_for_good {p}", collection._missing_for_good, p)
        for d in roots[:3] + ["/", "/Volumes", p, p + "/", unicodedata.normalize("NFD", p)]:
            same(f"under {p} {d}", collection.under, p, d)
    modes = ["starter", "both", "mine"]
    for i, r in enumerate(rows):
        if not Path(r["path"]).exists():
            continue
        res = _result(r)
        with mock_mode(analysis, modes[i % 3]):
            same(f"to_row {r['path']}", collection.to_row, Path(r["path"]), res, r["error"])
        if i < 12:
            for j, odd in enumerate(ODD_RESULTS):
                for m in modes:
                    with mock_mode(analysis, m):
                        same(f"to_row odd {j} {m} {r['path']}", collection.to_row, Path(r["path"]), odd, None)

    # the database writes, one copy per side
    try:
        tk_info = collection.load_traktor_info()
    except Exception as e:  # noqa: BLE001
        print(f"  ({library.app_name()}'s BPM/key not read: {e})")
        tk_info = {}
    made_up = {paths[0]: (128.0, "8A"), paths[1]: (None, None), "/not/in/db.mp3": (120.0, None)} if len(paths) > 1 else {}
    with tempfile.TemporaryDirectory() as t:
        t = Path(t)
        for case in ("real", "old", "new"):
            outs = []
            for py in (False, True):
                d = t / f"{case}-{py}"
                d.mkdir()
                db = d / "collection.db"
                if case == "real":
                    shutil.copy2(real, db)
                elif case == "old":
                    c = sqlite3.connect(db)
                    c.execute("CREATE TABLE tracks (path TEXT PRIMARY KEY, my_genre TEXT, my_genre_confidence REAL, genre TEXT)")
                    c.execute("INSERT INTO tracks VALUES ('/x.mp3', 'Mine', 0.5, 'House')")
                    c.commit()
                    c.close()
                ctx = traktor.python_only() if py else contextlib.nullcontext()
                if not py:
                    analysis._rust = spy
                old_db, old_home = collection.DB, collection.HOME
                collection.DB, collection.HOME = db, d
                try:
                    with ctx:
                        c = collection.db()
                        if case == "real":
                            for r in rows[:200]:
                                row = dict(r) | {k: None for k in collection.KEEP_ON_RESCAN}
                                collection.save_row(c, row)
                            c.execute("INSERT OR REPLACE INTO tracks (path, folder, filename) VALUES (?, ?, ?)",
                                      (unicodedata.normalize("NFD", paths[0]), "f", "n"))
                            c.commit()
                            collection._drop_decomposed_duplicates(c)
                            collection.store_traktor_info(c, tk_info)
                            collection.store_traktor_info(c, made_up)
                        collection.export_csv(d / "out.csv")
                        c.close()
                finally:
                    collection.DB, collection.HOME = old_db, old_home
                    analysis._rust = orig
                outs.append((_dump(db), (d / "out.csv").read_bytes()))
            total += 2
            for k, what in enumerate(("collection.db", "CSV")):
                if outs[0][k] != outs[1][k]:
                    bad += 1
                    a, b = outs[0][k], outs[1][k]
                    i = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
                    print(f"  {case} {what} differs at {i}: Rust {a[i:i + 80] if isinstance(a, bytes) else a[i:i + 1]}\n"
                          f"     Python {b[i:i + 80] if isinstance(b, bytes) else b[i:i + 1]}")
    need = {"collection_" + n for n in ("find_audio", "nfc", "sync_conflict", "under", "missing_for_good", "to_row",
                                        "ensure_tracks", "tracks_indexes", "save_row", "store_traktor_info",
                                        "drop_decomposed_duplicates", "export_csv_text")}
    if need - set(ran):
        print(f"  Rust never answered: {sorted(need - set(ran))}")
        bad += 1
    if left:
        print(f"  left to Python: {left}")
    print(f"collection: {total - bad} of {total} identical; {'FAIL' if bad else 'OK'}")
    return 1 if bad else 0


@contextlib.contextmanager
def mock_mode(analysis, mode: str):
    old = analysis.my_genres_mode
    analysis.my_genres_mode = lambda: mode
    try:
        yield
    finally:
        analysis.my_genres_mode = old

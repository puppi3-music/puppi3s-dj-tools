"""check.py --steps rb: crates/library's Rekordbox part against rekordbox.py's own code on pyrekordbox (docs/RUST.md
stage 10).

Reads: every read is run twice on the same master.db, Rust and `python=True` inside `python_only()`, and the
answers compared as their repr (check_traktor.Cmp). Databases: a copy of the real master.db (found as the app finds
it; the real one is never opened for writing) with its share/ folder linked, and a second copy with odd values
planted where the real library has none: text and out-of-range colour IDs, play counts as text, NULL BPMs, paths,
names, sequence numbers and cue ends, a deleted track, unknown key and genre IDs, a broken ANLZ path, and History
sessions with each created_at format pyrekordbox reads (the real History is empty).
"""

import contextlib
import hashlib
import re
import shutil
import tempfile
from pathlib import Path

from check_traktor import Cmp

PLANTS = ("rb-read", "rb-write", "rb-anlz", "rb-plan")
KEY = "".join(chr(b - 1) for b in b"513ge593d49928d46ggb9ggc9d8e:4254c85:f8e426eg8b92843b2gg547195:8")


def connect(p: Path):
    import sqlcipher3  # pyrekordbox's own SQLCipher binding

    c = sqlcipher3.connect(str(p))
    c.execute(f"PRAGMA key='{KEY}'")
    return c


def copy_db(real: Path, d: Path, anlz: bool = False) -> Path:
    """anlz: the .DAT and .EXT files copied (the grid writers write them), else share/ linked read only."""
    d.mkdir(parents=True)
    for name in ("master.db", "masterPlaylists6.xml"):
        if (real.parent / name).exists():
            shutil.copy2(real.parent / name, d / name)
    if anlz and (real.parent / "share").is_dir():
        shutil.copytree(real.parent / "share", d / "share",
                        ignore=lambda dirpath, names: [n for n in names if not Path(dirpath, n).is_dir()
                                                       and not n.endswith((".DAT", ".EXT"))])
    elif (real.parent / "share").is_dir():
        (d / "share").symlink_to(real.parent / "share")  # read only here: the ANLZ files
    return d / "master.db"


def plant_odd(p: Path) -> None:
    """The corners: a few rows of each table changed (by rowid, so it's the same rows each run)."""
    c = connect(p)
    ids = [r[0] for r in c.execute("SELECT ID FROM djmdContent WHERE rb_local_deleted = 0 ORDER BY rowid LIMIT 40")]
    sets = [("ColorID", "' 7 '"), ("ColorID", "'abc'"), ("ColorID", "'12'"), ("ColorID", "NULL"), ("ColorID", "'+3'"),
            ("DJPlayCount", "'12'"), ("DJPlayCount", "'-3'"), ("DJPlayCount", "NULL"), ("DJPlayCount", "'1.5'"),
            ("BPM", "NULL"), ("BPM", "0"), ("FolderPath", "NULL"), ("FolderPath", "''"), ("rb_local_deleted", "1"),
            ("KeyID", "'999999'"), ("GenreID", "NULL"), ("GenreID", "'424242'"), ("AnalysisDataPath", "'/nowhere/ANLZ0000.DAT'"),
            ("AnalysisDataPath", "NULL"), ("ReleaseDate", "''"), ("ReleaseYear", "2001"), ("ReleaseDate", "NULL"),
            ("Title", "NULL"), ("ArtistID", "'0'"), ("Lyricist", "(SELECT ID FROM djmdArtist LIMIT 1)"),
            ("SampleRate", "0"), ("SampleRate", "NULL"), ("TrackNo", "NULL"), ("Rating", "NULL"), ("FileSize", "0")]
    for (col, v), i in zip(sets, ids):
        c.execute(f"UPDATE djmdContent SET {col} = {v} WHERE ID = ?", (i,))
    c.execute("UPDATE djmdContent SET FolderPath = (SELECT FolderPath FROM djmdContent WHERE ID = ?) WHERE ID = ?",
              (ids[35], ids[36]))  # two rows, one path: one entry in the first's place, the cues of both
    c.execute("UPDATE djmdContent SET FolderPath = (SELECT FolderPath FROM djmdContent WHERE ID = ?), "
              "AnalysisDataPath = NULL WHERE ID = ?", (ids[35], ids[37]))  # and a third with no grid: it keeps the grid
    for k, i in enumerate(ids[35:38]):
        c.execute("INSERT INTO djmdCue (ID, ContentID, InMsec, OutMsec, Kind, Comment, created_at, updated_at) "
                  "VALUES (?, ?, ?, -1, ?, ?, '2026-01-01', '2026-01-01')", (f"dup{k}", i, 1000 * (k + 1), k + 1, f"dup {k}"))
    pl = [r[0] for r in c.execute("SELECT ID FROM djmdPlaylist ORDER BY rowid LIMIT 6")]
    for (col, v), i in zip([("Seq", "NULL"), ("Name", "NULL"), ("ParentID", "NULL"), ("Seq", "0")], pl):
        c.execute(f"UPDATE djmdPlaylist SET {col} = {v} WHERE ID = ?", (i,))
    c.execute("UPDATE djmdSongPlaylist SET TrackNo = NULL WHERE rowid IN (SELECT rowid FROM djmdSongPlaylist LIMIT 3)")
    cues = [r[0] for r in c.execute("SELECT ID FROM djmdCue ORDER BY rowid LIMIT 6")]
    for (col, v), i in zip([("Comment", "''"), ("Comment", "NULL"), ("OutMsec", "InMsec + 1000"),
                            ("Kind", "4"), ("ContentID", "'1'"), ("OutMsec", "0")], cues):
        c.execute(f"UPDATE djmdCue SET {col} = {v} WHERE ID = ?", (i,))
    stamp = "'2026-01-01 00:00:00.000 +00:00'"
    c.execute(f"INSERT INTO djmdHistory (ID, Seq, Name, Attribute, ParentID, DateCreated, created_at, updated_at) "
              f"VALUES ('h0', 1, 'Folder', 1, 'root', '2026-01-01', {stamp}, {stamp})")
    times = ["2026-11-01 20:00:00.000 +00:00", "2026-11-01 20:05:30.250 +00:00", "2026-11-01 20:09:00Z",
             "2026-11-01 15:20:00.000 -05:00 (Central Daylight Time)", "2026-11-01 20:30:00.000 +01:00", ""]
    for h, name, start in (("h1", "Session A", 0), ("h2", "Session B", 3), ("h3", "Empty", 6)):
        c.execute(f"INSERT INTO djmdHistory (ID, Seq, Name, Attribute, ParentID, DateCreated, created_at, updated_at) "
                  f"VALUES (?, 2, ?, 0, 'root', '2026-11-01', {stamp}, {stamp})", (h, name))
        for k, t in enumerate(times[start:start + 3]):
            c.execute(f"INSERT INTO djmdSongHistory (ID, HistoryID, ContentID, TrackNo, created_at, updated_at) "
                      f"VALUES (?, ?, ?, ?, ?, {stamp})", (f"{h}s{k}", h, ids[k + start + 1], 3 - k, t))
    c.execute(f"INSERT INTO djmdSongHistory (ID, HistoryID, ContentID, TrackNo, created_at, updated_at) "
              f"VALUES ('gone', 'h1', 'no-such-track', 9, {stamp}, {stamp})")
    c.commit()
    c.close()


def check_reads(c: Cmp, label: str, db: Path) -> None:
    from dj_track_analyzer import rekordbox as r

    s = str(db)
    c(f"{label} read", r.read, s, read=True)
    c(f"{label} track_meta", r.track_meta, s, read=True)
    for ungridded in (False, True):
        r._grids_cache.clear()
        c(f"{label} grids ungridded={ungridded}", lambda *a, python=False: r.grids(s, ungridded, python=python), read=True)
    c(f"{label} histories", r.histories, s, read=True)
    # the rest work on read()'s rows: the same rows give the same answers (checked once, cheaply)
    for name in ("collection_tracks", "track_info", "playlists", "genre_field", "cues", "colors"):
        f = getattr(r, name)
        c(f"{label} {name}", lambda f=f, python=False: f(s, r.read(s, python=python)), read=True)


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, rekordbox as r

    if analysis._rust("rekordbox_load") is None:
        print("rb: the track_analyzer_dsp module has no Rekordbox part (built before stage 10): nothing to check")
        return 1
    c = Cmp("nml-read" if plant == "rb-read" else None)  # Cmp's read-side plant
    real = r.find_collection()
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        copy = copy_db(real, tmp / "real")
        odd = copy_db(real, tmp / "odd")
        plant_odd(odd)
        check_reads(c, "real", copy)
        check_reads(c, "odd", odd)
    print(f"rb: {c.n - c.bad} of {c.n} identical (a copy of the real master.db and one with odd values)"
          + (f", planted {plant}" if plant else ""))
    return ((1 if c.bad else 0) + check_plans(plant == "rb-plan")
            + check_writers(plant if plant in ("rb-write", "rb-anlz") else None))


def check_plans(plant: bool) -> int:
    """Stage 10c: trackfiles.plan / stats and sync's _sorted_out / _listed / text, Rust against python=True, on the
    real library's paths (cache.db's analysed tracks, both apps' collections) and on made-up ones: moved files under
    other case, NFD and ß names, sizes at and past the slack, two candidates, a size given as text, root and "."
    path quirks, the sampler, loops and recordings folders."""
    import unicodedata

    from dj_track_analyzer import rekordbox as r, sync, trackfiles as tf, traktor

    out = {"rust": [], "python": []}
    known = tf.known()
    rb_paths = [p for p, _ in r._live(r.read()).values()]
    try:
        tk_paths = list(sync._values("traktor"))
    except (SystemExit, OSError, ValueError):
        tk_paths = []
    present = {tf.nfc(p) for p in rb_paths}
    free = known[::7][:60]  # as if moved: gone from the app's list, found again by name
    present = present - {t["path"] for t in free[::2]}
    missing = []
    for i, t in enumerate(free[:60]):
        name, size = t["path"].rsplit("/", 1)[-1], t["size"]
        name = [name, name.upper(), unicodedata.normalize("NFD", name), name.casefold()][i % 4]
        size = [None, size, (size or 0) + 1024, (size or 0) - 1025, size][i % 5]
        missing.append((f"k{i}", name, size))
    made = [{"path": f"/m/{d}/{n}", "size": z, "artist": None, "title": n} for d, n, z in
            (("a", "Straße.mp3", 10), ("b", "STRASSE.mp3", 10), ("c", "x.mp3", 5), ("d", "x.mp3", 6),
             ("e", "\u03a3o.mp3", None), ("f", "solo.mp3", 3))]
    made_missing = [("s", "strasse.MP3", 10), ("x", "X.mp3", None), ("x2", "x.mp3", 5), ("sig", "\u03c3O.mp3", 1),
                    ("solo", "solo.mp3", 3), ("solo", "solo.mp3", 3), ("none", "nothing.mp3", None)]
    cases = [(present, missing, known), (set(), made_missing, made), ({"/m/a/Straße.mp3"}, made_missing, made),
             (present, [], known), (set(), [("t", "x.mp3", "5")], made)]
    sampler = str(r.SAMPLER)
    rec = traktor.recording_dirs(settings=("Browser.Dir.Recordings",))
    loops = [d for d in traktor.recording_dirs(settings=("Browser.Dir.Loops",)) if d not in rec]
    odd_paths = [f"{sampler}/kit/a.wav", f"{sampler}x/a.wav", "//Users/x.mp3", "/a/./b.mp3", "/x/TraktorContent/y.wav",
                 "rel/a.mp3", "/Users//Shared/z.mp3"] + [d + "/r.wav" for d in rec + loops]
    texts = [{"app": "Rekordbox", "dry_run": True, "steps": {"tracks": {"skipped": "none"}, "genres": {"changed": 3}},
              "undo": "x"},
             {"app": "Traktor", "from": "Rekordbox", "dry_run": False, "steps": {"cues": {"changed": []}}, "undo": None}]
    for mode in ("rust", "python"):
        py = mode == "python"
        log = out[mode]
        for k, (pr, mi, tr) in enumerate(cases):
            try:
                p = tf.plan(pr, mi, tr, python=py)
                log.append(f"plan {k} {p!r}")
                log.append(f"stats {k} {tf.stats(p, lambda x: 'old ' + str(x), python=py)!r}")
            except Exception as e:  # noqa: BLE001
                log.append(f"plan {k} raised {type(e).__name__}: {e}")
        with r.python_only() if py else contextlib.nullcontext():
            for k, ps in enumerate((rb_paths, tk_paths, odd_paths, rb_paths + tk_paths + odd_paths)):
                log.append(f"sorted_out {k} {sync._sorted_out(dict.fromkeys(ps))!r}")
            log.append("listed " + repr(sync._listed({"folder": "From X", "playlists": {"a": 1, "b / c": 0}})))
        for d in texts:
            log.append("text " + sync.text(d, python=py))
    mine, ref = out["rust"], out["python"]
    if plant:
        mine[0] = mine[0][:-1] + chr(ord(mine[0][-1]) ^ 1)
    diff = [(a, b) for a, b in zip(mine, ref) if a != b] + ([("len", "")] if len(mine) != len(ref) else [])
    for a, b in diff[:6]:
        print(f"  DIFF\n    rust   {a[:300]}\n    python {b[:300]}")
    print(f"rb plans: {len(ref) - len(diff)} of {len(ref)} identical ({len(known)} analysed tracks, {len(rb_paths)} "
          f"Rekordbox and {len(tk_paths)} Traktor paths)" + (", planted rb-plan" if plant else ""))
    return 1 if diff else 0


# ---------------------------------------------------------------------------------------------------------------
# Stage 10b-1: the writers. Each side runs in its own process (TRACK_ANALYZER_HOME is read at import) on its own
# copies of master.db, masterPlaylists6.xml and collection.db, with the clock and IDs fixed (rekordbox.fixed, a new
# seed per step). The logs (results, every table of master.db decrypted and hashed, the XML's bytes, the backups,
# undo's bytes) are compared line by line. master.db's own bytes can't match: SQLCipher pages carry a random IV.
# ---------------------------------------------------------------------------------------------------------------


_D: list[str] = []  # each side's own folder: paths in rows (sync_tracks' moves and adds) read as <D>


def _neutral(v):
    return v.replace(_D[0], "<D>") if _D and isinstance(v, str) else v


def table_lines(p: Path) -> list[str]:
    c = connect(p)
    out = []
    for (n,) in c.execute("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name"):
        rows = [tuple((type(v).__name__, _neutral(v)) for v in r) for r in c.execute(f'SELECT rowid, * FROM "{n}" ORDER BY rowid')]
        out.append(f"  table {n} {len(rows)} {hashlib.sha1(repr(rows).encode()).hexdigest()}")
    c.close()
    return out


_seen: dict[str, str] = {}
WATCH: list[Path] = []  # the ANLZ files the grid steps touch: their bytes go in every snapshot


def snapshot(d: Path, home: Path) -> list[str]:
    _D[:] = [str(d)]
    out = table_lines(d / "master.db")
    x = d / "masterPlaylists6.xml"
    out.append(f"  xml {hashlib.sha1(x.read_bytes()).hexdigest() if x.exists() else None}")
    out.append("  files " + repr(sorted(f.name for f in d.iterdir())))
    bk = home / "rekordbox-backups"
    for b in sorted(bk.iterdir()) if bk.is_dir() else []:
        files = []
        raw = {f.name: f.read_bytes() for f in b.iterdir() if f.is_file()}  # before master.db is opened (its -shm)
        for f in sorted(b.iterdir(), key=lambda f: f.name):
            if f.is_file() and f.name not in raw:
                continue  # made by opening master.db just now
            if f.is_dir():  # anlz/: the ANLZ files a grid write changed, files.json naming where they go
                for g in sorted(f.iterdir()):
                    t = g.read_text().replace(str(d), "<D>") if g.suffix == ".json" else hashlib.sha1(g.read_bytes()).hexdigest()
                    files.append(f"{f.name}/{g.name}:{t}")
                continue
            h = hashlib.sha1(raw[f.name]).hexdigest() if f.name in raw else "gone"
            if f.name == "master.db":  # its tables (each side's bytes differ: the IV)
                if h not in _seen:
                    _seen[h] = hashlib.sha1("".join(table_lines(f)).encode()).hexdigest()[:12]
                h = _seen[h]
            elif f.name == "source":  # each side's own folder
                h = f.read_text().replace(str(d), "<D>")
            elif f.name == "written-sha1":  # master.db's bytes, as left
                h = "mark"
            files.append(f"{f.name}:{h[:40]}")
        out.append(f"  backup {b.name} {files}")
    for f in WATCH:
        out.append(f"  anlz {f.relative_to(d)} {hashlib.sha1(f.read_bytes()).hexdigest() if f.is_file() else None}")
    return out


def writers_run(mode: str, d: Path) -> None:
    """One side's log (python dsp/check_rekordbox.py --writers-run rust|python DIR)."""
    import contextlib
    import datetime
    import logging

    from dj_track_analyzer import analysis, collection, rekordbox as r

    logging.disable(logging.WARNING)  # pyrekordbox's "not in masterPlaylists6.xml" for every playlist
    py = mode == "python"
    home = analysis.HOME
    db = str(d / "master.db")
    log = []
    k = 0

    def step(what, fn, *a, **kw):
        nonlocal k
        k += 1
        now = datetime.datetime(2026, 11, 28, 15, 30, k % 60, 123456 + k)
        try:
            with r.fixed(now, 1000 + k), (r.python_only() if py else contextlib.nullcontext()):
                res = repr(fn(*a, **kw))
        except BaseException as e:  # noqa: BLE001
            res = f"raised {type(e).__name__}: {e}"
        log.append(f"{what}: " + res.replace(str(d), "<D>").replace(str(home), "<H>"))
        log.extend(snapshot(d, home))

    rows = r.read(db)
    tracks = [t for t in rows["tracks"] if t.get("path")]
    paths = [t["path"] for t in tracks]
    cur = {t["path"]: t for t in tracks[::5]}
    colours = {}
    for i, (p, t) in enumerate(cur.items()):
        c = r.RB_TO_OUR.get(t.get("color") or 0)
        colours[p] = [(c, (c or 0) % 7 + 1), (c, c), ((c or 0) % 7 + 1, 3), (None, 2), (c, 7)][i % 5]
    colours["/nowhere/x.mp3"] = (1, 2)
    genres = {}
    for i, (p, t) in enumerate(list(cur.items())[:40]):
        g = (t.get("genre") or "").strip() or None
        genres[p] = [(g, "Techno"), (g, 'A & "b" <c>'), ("Nope", "Trance"), (g, "\u6771\u4eac House"), (g, g or "x")][i % 5]
    step("set_colors dry", r.set_colors, colours, db, dry_run=True)
    step("set_colors", r.set_colors, colours, db)
    step("set_colors again", r.set_colors, colours, db)
    step("set_genres", r.set_genres, genres, db)
    step("set_genres empty", r.set_genres, {}, db)
    hype = {p: (i * 7) % 13 for i, p in enumerate(paths[::3])}
    step("write_hype", r.write_hype, hype, db)
    step("write_hype again", r.write_hype, hype, db)
    step("write_hype comment2_only", r.write_hype, hype, db, comment2_only=True)
    step("set_track", r.set_track, paths[1], colour=4, genre="Hard Trance", hype=9, db=db)
    step("set_track genre off", r.set_track, paths[1], genre="", db=db)
    step("set_track missing", r.set_track, "/nowhere/x.mp3", colour=2, db=db)
    step("set_track same", r.set_track, paths[2], db=db)
    step("write_playlists", r.write_playlists, {"Set A": paths[:6], "Set B": paths[3:5] + ["/nowhere/y.mp3"], "Empty": []}, db=db)
    step("write_playlists again", r.write_playlists, {"Set A": paths[6:9], "Set C": paths[:2]}, db=db, first=False)
    step("write_playlists remove", r.write_playlists, {"Set B": None, "Nope": None}, db=db)
    step("write_playlists crates", r.write_playlists, {"Crate": paths[:3]}, folder="Crates (Track Analyzer)", db=db)
    step("write_playlists all gone", r.write_playlists, {n: None for n in ("Set A", "Set C", "Empty")}, db=db)
    step("write_playlists dry", r.write_playlists, {"Dry": paths[:2]}, db=db, dry_run=True)
    view = {}
    for i, p in enumerate(paths[::4]):
        view[p] = {"genre": ["Techno", None, "Psytrance @145"][i % 3], "colour": [None, 3, lambda c: (c or 1) % 7 + 1][i % 3],
                   "hype": [None, 5, 12][i % 3]}
    got = {}

    def load():
        st, rem = r.tempo_load(view, db)
        got.update(rem)
        return st, rem

    step("tempo_load", load)
    step("tempo_unload", lambda: r.tempo_unload(dict(got), db))
    step("sync", r.sync, db)
    step("sync again", r.sync, db, overwrite_colors=True)
    step("sync from analysis", r.sync, db, genres_from_analysis=True, colors=False)
    step("sync no smartlists", r.sync, db, make_smartlists=False)
    # write_cues: moves, removes, slot swaps and adds (cues, loops, memory cues) on tracks with and without cues
    g = r.grids(db, ungridded=True, python=True)
    with_cues = [p for p in sorted(g) if len(g[p]["cues"]) >= 3][:12]
    bare = [p for p in sorted(g) if not g[p]["cues"]][:3]
    c = connect(d / "master.db")  # a cue with no time on a planned track: write_cues must step over it
    if with_cues:
        cid = c.execute("SELECT ID, UUID FROM djmdContent WHERE FolderPath = ?", (with_cues[0],)).fetchone()
        if cid:
            c.execute("INSERT INTO djmdCue (ID, ContentID, ContentUUID, UUID, InMsec, Kind, created_at, updated_at) "
                      "VALUES ('99', ?, ?, 'u-none', NULL, 1, '2026-01-01 00:00:00.000 +00:00', "
                      "'2026-01-01 00:00:00.000 +00:00')", cid)
    c.commit()
    c.close()

    def plan(p, d, i):
        cs = d["cues"]
        if not cs:
            return [], [({"ms": 1000.0 + 500 * i, "type": "cue", "len_ms": 0, "name": None}, i % 8),
                        ({"ms": 9000.0, "type": "loop", "len_ms": 1875.4, "name": "Loop & <x>"}, -1)], [], []
        rm = [{"hotcue": cs[-1]["hotcue"], "ms": cs[-1]["ms"], "type": cs[-1]["type"]}] if i % 2 else []
        mv = [{"hotcue": cs[0]["hotcue"], "from_ms": cs[0]["ms"], "to_ms": cs[0]["ms"] + 250 * (i + 1)}]
        rn = [{"hotcue": cs[1]["hotcue"], "ms": cs[1]["ms"], "to": [-1, 7, 3][i % 3]}]
        add = [({"ms": cs[1]["ms"] + 4000, "type": ["cue", "loop"][i % 2], "len_ms": 3750.0 if i % 2 else 0,
                 "name": ["", "Drop", "\u6771\u4eac"][i % 3]}, [i % 8, -1][i % 2])]
        return mv, add, rn, rm

    todo = with_cues + bare
    step("write_cues dry", r.write_cues, todo, lambda p, d: plan(p, d, todo.index(p)), db, dry_run=True)
    step("write_cues", r.write_cues, todo, lambda p, d: plan(p, d, todo.index(p)), db)
    step("write_cues none", r.write_cues, todo, lambda p, d: None, db)
    step("write_cues missing", r.write_cues, todo[:1], lambda p, d: ([{"hotcue": 5, "from_ms": -7.0, "to_ms": 1.0}], [], [], []), db)
    step("cues after", lambda: {p: r.grids(db, ungridded=True, python=True).get(p, {}).get("all_cues") for p in todo})
    # write_grids and shift_grids: PQTZ rewritten, PQT2 taken out of the .EXT, BPM set, cues moved
    g = r.grids(db, ungridded=True, python=True)
    gridded = [p for p in sorted(g) if g[p].get("grid_ms") is not None]
    nogrid = [p for p in sorted(g) if g[p].get("grid_ms") is None][:2]
    pick = gridded[:10] + nogrid
    c = connect(d / "master.db")
    for p in pick:
        a = (c.execute("SELECT AnalysisDataPath FROM djmdContent WHERE FolderPath = ?", (p,)).fetchone() or [None])[0]
        if a:
            WATCH.extend((d / "share" / a.lstrip("/\\")).with_suffix(x) for x in (".DAT", ".EXT"))
    c.close()
    tk = {p: {"bpm": round((g[p]["bpm"] or 120) + [0, 0.5, 3, 0][i % 4], 2),
              "grid_ms": (g[p]["grid_ms"] or 250.0) + [0, 37.5, -12, 0.4][i % 4]} for i, p in enumerate(pick)}
    tk["/nowhere/z.mp3"] = {"bpm": 128, "grid_ms": 10}
    tk[pick[-1] if pick else "/nowhere/w.mp3"] = {"bpm": None, "grid_ms": 5}
    step("write_grids dry", r.write_grids, tk, db, dry_run=True)
    step("write_grids", r.write_grids, tk, db)
    step("write_grids again", r.write_grids, tk, db)
    g = r.grids(db, python=True)
    same = lambda plan, bpm, grid: abs(plan["bpm"] - bpm) < 0.005 and abs(plan["grid_ms"] - grid) < 0.5
    fix = {p: {"bpm": g[p]["bpm"], "grid_ms": g[p]["grid_ms"], "shift_ms": [12.4, -30, 250, -99999][i % 4]}
           for i, p in enumerate(gridded[:10]) if p in g}
    if gridded[3:4] and gridded[3] in fix:
        fix[gridded[3]]["grid_ms"] += 40  # changed since approved
    fix["/nowhere/v.mp3"] = {"bpm": 128, "grid_ms": 1, "shift_ms": 5}
    step("shift_grids dry", r.shift_grids, fix, same, db, dry_run=True)
    step("shift_grids", r.shift_grids, fix, same, db)
    step("grids after", lambda: {p: (v["bpm"], v["grid_ms"], v["all_cues"]) for p, v in r.grids(db, python=True).items() if p in tk})
    # sync_tracks: three tracks moved (their FolderPath gone, the file found by name and size), files added
    music = d / "music"
    music.mkdir()
    c = connect(d / "master.db")
    moved = c.execute("SELECT ID, FolderPath, FileSize FROM djmdContent WHERE rb_local_deleted = 0 AND FolderPath "
                      "IS NOT NULL ORDER BY rowid LIMIT 3").fetchall()
    for i, (cid, fp, size) in enumerate(moved):
        name = fp.replace("\\", "/").rsplit("/", 1)[-1]
        with open(music / name, "wb") as f:
            f.truncate(size or 0)
        c.execute("UPDATE djmdContent SET FolderPath = ?, OrgFolderPath = ? WHERE ID = ?",
                  ("/gone/" + name, "/gone/" + name if i == 0 else None, cid))
    c.commit()
    c.close()
    adds = []
    for name, title in (("\u6771\u4eac e\u0301.flac", "\u6771\u4eac"), ("New.Mp3", None), ("notes.txt", "x"),
                        ("sub/./deep.wav", "Deep & <b>")):
        f = music / name
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_bytes(b"\0" * (100 + len(adds)))
        adds.append({"path": f"{music}/{name}", "size": f.stat().st_size, "title": title})
    known = [{"path": str(music / m[1].replace("\\", "/").rsplit("/", 1)[-1]), "size": m[2], "title": None} for m in moved]
    step("sync_tracks dry", r.sync_tracks, db, dry_run=True, tracks=known + adds)
    step("sync_tracks", r.sync_tracks, db, tracks=known + adds)
    step("sync_tracks again", r.sync_tracks, db, tracks=known + adds)
    # undo: each one puts master.db and the XML back byte for byte
    for name in ("undo", "undo 2", "undo 3"):
        bk = sorted((home / "rekordbox-backups").glob("*[0-9]"))
        want = {f.name: hashlib.sha1(f.read_bytes()).hexdigest() for f in bk[-1].iterdir()
                if f.name in ("master.db", "masterPlaylists6.xml")} if bk else {}
        step(name, r.undo, db)
        log.append("  undo bytes " + repr({n: hashlib.sha1((d / n).read_bytes()).hexdigest() == h for n, h in want.items()}))
    step("set_colors for undo", r.set_colors, colours, db)
    c = connect(d / "master.db")
    c.execute("UPDATE djmdContent SET Commnt = 'changed by Rekordbox' WHERE rowid = (SELECT min(rowid) FROM djmdContent)")
    c.commit()
    c.close()
    step("undo changed", r.undo, db)
    step("undo force", r.undo, db, force=True)
    for mark in (home / "rekordbox-backups").glob("*/written-sha1"):
        mark.unlink()
    step("undo no mark", r.undo, db)
    for i in range(12):
        step("undo rest", r.undo, db, force=True)
    for w, code, out in ((False, 0, ""), (False, 1, ""), (False, 2, ""), (True, 0, '"rekordbox.exe","1"\n'),
                         (True, 0, '"rekordboxAgent.exe","2"\r\n"REKORDBOX.EXE","3"'), (True, 1, '"rekordbox.exe"'),
                         (True, 0, "no csv"), (True, 0, '"x\x0b"rekordbox.exe","1"')):
        step(f"running_from {w} {code} {out!r}", r.running_from, w, code, out, python=py)
    con = collection.db()
    log.append("traktor_color " + repr([tuple(x) for x in con.execute("SELECT path, traktor_color FROM tracks ORDER BY path")]))
    log.append("guesses " + repr([tuple(x) for x in con.execute("SELECT path, color FROM color_guess ORDER BY path")]))
    print("\n".join(log))


def check_smart_xml() -> int:
    """SmartList.to_xml against crates/library's, on names with every character ElementTree escapes."""
    from pyrekordbox.masterdb.smartlist import LogicalOperator, Property, SmartList

    from dj_track_analyzer import analysis

    f = analysis._rust("rekordbox_smart_xml")
    bad = n = 0
    for pid in ("123456789", "268435455", "100"):
        for names in ([], ["Techno"], ['A & "b" <c> \'d\'', "\u6771\u4eac House", "tab\tcr\rnl\n", "\U0001f3b5 e\u0301"]):
            sl = SmartList(logical_operator=LogicalOperator.ALL)
            for g in names:
                sl.add_condition(Property.GENRE, 1, g)
            sl.playlist_id = pid
            want = sl.to_xml()
            got = f(int(pid), str(sl.logical_operator), str(sl.auto_update),
                    [[str(c.property), str(c.operator), str(c.unit), str(c.value_left), str(c.value_right)] for c in sl.conditions])
            n += 1
            if got != want:
                bad += 1
                print(f"  DIFF smart xml\n    rust   {got[:300]}\n    python {want[:300]}")
    print(f"rb smart_xml: {n - bad} of {n} identical")
    return 1 if bad else 0


def check_writers(plant: str | None) -> int:
    import os
    import subprocess
    import sys

    from dj_track_analyzer import analysis, rekordbox as r

    if analysis._rust("rekordbox_session") is None:
        print("rb writers: the module has no stage 10b-1 part: nothing to check")
        return 1
    bad = check_smart_xml()
    real = r.find_collection()
    for label in ("real", "odd"):
        logs = {}
        with tempfile.TemporaryDirectory() as tmp:
            for mode in ("rust", "python"):
                d = copy_db(real, Path(tmp) / mode / "db", anlz=True)
                if label == "odd":
                    plant_odd(d)
                home = Path(tmp) / mode / "home"
                home.mkdir()
                for f in ("collection.db", "settings.json", "my_colors.json"):
                    if (analysis.HOME / f).exists():
                        shutil.copy2(analysis.HOME / f, home / f)
                env = dict(os.environ, TRACK_ANALYZER_HOME=str(home), TRACK_ANALYZER_TRAKTOR_CLOSED="1")
                out = subprocess.run([sys.executable, __file__, "--writers-run", mode, str(d.parent)], env=env,
                                     capture_output=True, text=True)
                if out.returncode:
                    print(out.stderr[-3000:])
                    return 1
                logs[mode] = out.stdout.splitlines()
                if os.environ.get("CHECK_LOG_DIR"):
                    Path(os.environ["CHECK_LOG_DIR"], f"rb-{label}-{mode}.log").write_text(out.stdout)
        mine, ref = logs["rust"], logs["python"]
        if plant == "rb-write" and label == "real":
            i = next(k for k, ln in enumerate(mine) if ln.startswith("  table djmdContent ") and k > 60)
            mine[i] = mine[i][:-1] + chr(ord(mine[i][-1]) ^ 1)
        if plant == "rb-anlz" and label == "odd":  # the first ANLZ line after a grid write
            i = next(k for k, ln in enumerate(mine) if ln.startswith("write_grids:")) + 1
            i = next(k for k in range(i, len(mine)) if mine[k].startswith("  anlz ") and not mine[k].endswith("None"))
            mine[i] = mine[i][:-1] + chr(ord(mine[i][-1]) ^ 1)
        diff = [(a, b) for a, b in zip(mine, ref) if a != b] + ([("len", "")] if len(mine) != len(ref) else [])
        for a, b in diff[:12]:
            print(f"  DIFF\n    rust   {a[:300]}\n    python {b[:300]}")
        steps = sum(not ln.startswith("  ") for ln in ref)
        print(f"rb writers ({label}): {len(ref) - len(diff)} of {len(ref)} log lines identical ({steps} steps)"
              + (f", planted {plant}" if plant else ""))
        bad += 1 if diff else 0
    return bad


if __name__ == "__main__":
    import sys

    if sys.argv[1:2] == ["--writers-run"]:
        writers_run(sys.argv[2], Path(sys.argv[3]))

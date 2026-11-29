"""Stage 13-5 (docs/RUST.md): jobs.py's pure parts in Rust (crates/library jobs.rs) against the Python code inside
traktor.python_only().

The page's options for every action turned into CLI arguments (and the ValueError's text) in a made-up folder of
recordings, analyses, clips and odd names, with "~" pointing there; `command_line` on quoting cases;
collection.db's Setup counts on a copy of the real collection.db and on made-up ones (sizes and mtimes as int,
float, text, NULL; files gone; no path column; original_tags); the coloured count of the real collection.nml
(read only) and of made-up NML texts; the tempo views, the newest backup and `_sync_undoable` in the real data
folder (read only) and in a made-up one. Every answer and error (type and text) must be the same. The plant `jobs`
changes one Rust answer; a spy fails the step if any of the 7 Rust functions never answered.
"""
from __future__ import annotations

import json
import os
import shutil
import sqlite3
import tempfile
from pathlib import Path

PLANTS = ("jobs",)
FUNCS = ("jobs_build", "jobs_command_line", "jobs_scan_counts", "jobs_coloured", "jobs_tempo_views",
         "jobs_latest_backup", "jobs_sync_undoable")


def _call(f, *a):
    try:
        r = f(*a)
    except (ValueError, OSError, TypeError, AttributeError, SystemExit) as e:
        return (type(e).__name__, str(e))
    if isinstance(r, set):
        return sorted(r)
    if isinstance(r, tuple):
        return tuple(sorted(x) if isinstance(x, set) else x for x in r)
    return r


def _options(t: Path) -> list[tuple[str, dict]]:
    rec, js = str(t / "rec" / "Mix 1.WAV"), str(t / "rec" / "Mix 1.json")
    files = [rec, str(t / "rec" / "x.txt"), str(t / "rec" / ".flac"), str(t / "nope.wav"), "rec/Mix 1.WAV",
             "~/rec/Mix 1.WAV", f"  {rec}  ", str(t / "rec"), "", "   ", 7, None, True, 1.5, ["a"]]
    out: list[tuple[str, dict]] = []
    for f in files:
        out.append(("analyze_mix", {"file": f}))
    for extra in ({"tracklist": False}, {"start": "2026-11-29 21:00"}, {"start": "2026-11-29T21:00:05"},
                  {"start": "29.11.2026"}, {"start": "٢٠٢٦-11-29 21:00"}, {"start": "it's"}, {"start": "é"},
                  {"standalone": False}, {"standalone_solo": False}, {"standalone_separate": 1},
                  {"standalone_style": "clean"}, {"standalone_style": "clean", "standalone": 0},
                  {"highlights": None}, {"tracklist": [], "start": "2026-11-29 21:00"}):
        out.append(("analyze_mix", {"file": rec, **extra}))
    for fo in ([str(t / "music")], [str(t / "music"), "  ", "~/music", "~"], ["music"], [str(t / "gone")],
               [str(t / "link")], "", str(t), [7], [1.5], {"a": 1}, 3, [None], [str(t / "music") + "/"]):
        for tk in (None, True, 0, "x"):
            out.append(("scan", {"folders": fo, "traktor": tk, "rescan": tk}))
    for bpm in (None, 0, 145, "145.5", " 1_45 ", "abc", "nan", "inf", 59.99, 250, 250.01, True, [1], "١٤٥", 1e300):
        out.append(("tempo_scan", {"bpm": bpm}))
        out.append(("tempo_load", {"bpm": bpm, "lexicon": bpm}))
    for m in ("starter", "both", "mine", "auto", "", None, "Mine", 3):
        out.append(("colors_switch", {"mode": m}))
    for o in ({"playlists": ["A", "B"]}, {"playlists": ["A", " "]}, {"playlists": "AB"}, {"genres": ["x", 2, True]},
              {"genres": [1.5, 2]}, {"folder": str(t / "music")}, {"folder": "~/music", "by_tag": True},
              {"folder": "~/music", "by_tag": 1}, {"folder": str(t / "rec" / "x.txt")}, {"folder": " "}, {},
              {"playlists": [], "folder": str(t)}, {"folder": 5}, {"folder": [str(t)]}):
        out.append(("genres_train", o))
    for o in ({"analysis": js, "clips": str(t / "clips")}, {"analysis": js, "clips": f'"{t / "clips"}"\r\n\n{rec}'},
              {"analysis": js, "clips": '"""'}, {"analysis": js, "clips": "relative"}, {"analysis": js, "clips": ""},
              {"analysis": js, "clips": [str(t)]}, {"analysis": str(t / "rec" / "x.txt"), "clips": rec},
              {"analysis": None}, {"analysis": "~/rec/Mix 1.json", "clips": "~/clips", "offset": "1:05.5"},
              {"analysis": js, "clips": rec, "offset": "1:234"}, {"analysis": js, "clips": rec, "offset": "٣:٠٥"},
              {"analysis": js, "clips": rec, "at": {"1": "0:30", "x": "1:00", "2": "", "²": "1:00", "03": " 2:00 "}},
              {"analysis": js, "clips": rec, "at": {"1": "soon"}}, {"analysis": js, "clips": rec, "at": [1]},
              {"analysis": js, "clips": rec, "at": {"1": 5}}, {"analysis": js, "clips": rec, "at": {"1": 1.5}}):
        out.append(("clips_describe", o))
    for tool in ("ffmpeg", "rubberband", "brew", None, ["ffmpeg"]):
        out.append(("install", {"tool": tool}))
    for o in ({}, {"only": ["cues", "grids"]}, {"only": "ab"}, {"only": {"a": 1, "b": 2}}, {"only": [1]},
              {"only": 5}, {"force": True}, {"force": 1}, {"colours": False, "only_traktor": True},
              {"colours": 0, "only_traktor": 1}, {"multi": False}, {"multi": None}, {"no_maest": 1}, {"views": "y"},
              {"lexicon": True}):
        for action in ("setup", "hype", "colors_train", "cues_train", "cues_scan", "grids_check", "regenre", "tag",
                       "untag", "traktor", "traktor_undo", "hype_traktor", "hype_remove", "colors_apply",
                       "colors_recolour", "colors_write_marked", "tempo_native", "sync", "sync_undo", "copy",
                       "copy_undo", "names", "names_undo", "update", "update_undo"):
            out.append((action, o))
    return out


COMMANDS = [["scan"], ["scan", ""], ["scan", "it's", 'a"b', "a b", "é", "a=b,c:d/e.f-g_h@i%j+k", "$x", "*", "~"],
            ["train", "--traktor-playlist", "My list"], ["analyze", "/x/Mix (live).wav", "--json-only"], []]

NML_TEXTS = ['<INFO COLOR="3"><INFO a COLOR="9"><INFOX COLOR="1"><INFO x COLOR="2" y COLOR="5">',
             '<INFO\nCOLOR="7"', '<INFO <INFO COLOR="1">', '<INFO　COLOR="4"/>', '<INFOé COLOR="4">',
             '<INFO COLOR="4"', '<INFO COLOR="4>"', "", '<INFO\tCOLOR="1" COLOR="2">' * 3, '<INFO\r\nCOLOR="6">']


def _made_up(t: Path) -> None:
    (t / "rec").mkdir()
    for n in ("Mix 1.WAV", "Mix 1.json", "x.txt", ".flac"):
        (t / "rec" / n).write_text("x")
    (t / "music").mkdir()
    (t / "clips").mkdir()
    (t / "link").symlink_to(t / "music")


def _dbs(t: Path) -> list[Path]:
    """Made-up collection.db files."""
    f = t / "rec" / "x.txt"
    st = f.stat()
    out = []
    a = t / "a.db"
    with sqlite3.connect(a) as con:
        con.execute("CREATE TABLE tracks (path TEXT, size, mtime, hype, error, color)")
        rows = [(str(f), st.st_size, int(st.st_mtime), 5, None, "Red"), (str(f), float(st.st_size), float(int(st.st_mtime)), None, "tags: x", None),
                (str(f), st.st_size, int(st.st_mtime) + 1, None, "boom", "Blue"), (str(f), str(st.st_size), int(st.st_mtime), None, None, None),
                (str(t / "gone.mp3"), 1, 1, None, None, None), (str(f), None, None, 1, "x", None),
                (str(t / "link"), 0, 0, None, None, None), (str(f), st.st_size + 0.5, int(st.st_mtime), None, None, None)]
        con.executemany("INSERT INTO tracks VALUES (?,?,?,?,?,?)", rows)
        con.execute("CREATE TABLE original_tags (path TEXT)")
        con.executemany("INSERT INTO original_tags VALUES (?)", [("a",), ("b",)])
    out.append(a)
    b = t / "b.db"
    with sqlite3.connect(b) as con:
        con.execute("CREATE TABLE tracks (file TEXT)")
    out.append(b)
    c = t / "c.db"
    sqlite3.connect(c).close()
    out.append(c)
    return out


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, jobs, sync, traktor

    if analysis._rust("jobs_build") is None:
        print("jobs: the module has no jobs_build (built before stage 13-5); FAIL")
        return 1
    orig, ran = analysis._rust, set()

    def spy(name, python=False):
        f = orig(name, python)
        if f is None or python or not name.startswith("jobs_"):
            return f

        def g(*a):
            r = f(*a)
            ran.add(name)
            if plant == "jobs" and name == "jobs_coloured" and r:
                r += 1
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
        if mine != ref:
            bad += 1
            if bad <= 10:
                print(f"  {what}: Rust {mine!r}\n  {' ' * len(what)}  Python {ref!r}")

    old_home, old_jhome = os.environ.get("HOME"), jobs.HOME
    # the real data folder, read only
    same("real tempo views", jobs._tempo_views)
    same("real sync undoable", jobs._sync_undoable)
    same("real copy undoable", lambda: jobs._sync_undoable(copy=True))
    try:
        nml = traktor.find_collection(None)
        same("real coloured", jobs._coloured, nml)
        same("real latest backup", jobs._latest_backup, nml.parent)
    except SystemExit:
        print("  (no Traktor collection here: real coloured and backup skipped)")
    with tempfile.TemporaryDirectory() as td:
        t = Path(td).resolve()
        _made_up(t)
        from dj_track_analyzer import collection

        dbs = _dbs(t)
        if collection.NATIVE_DB.exists():
            shutil.copy2(collection.NATIVE_DB, t / "real.db")
            dbs.append(t / "real.db")
        for db in dbs:
            with sqlite3.connect(db) as con:
                same(f"scan counts {db.name}", jobs._scan_counts, con)
        os.environ["HOME"] = str(t)
        try:
            for i, (action, o) in enumerate(_options(t)):
                same(f"build {i} {action} {o!r}", jobs.build, action, o)
        finally:
            os.environ["HOME"] = old_home if old_home is not None else ""
        for args in COMMANDS:
            same(f"command_line {args!r}", jobs.command_line, args)
        for i, text in enumerate(NML_TEXTS):
            f = t / f"c{i}.nml"
            f.write_text(text, encoding="utf-8", newline="")
            same(f"coloured {i}", jobs._coloured, f)
        (t / "bad.nml").write_bytes(b'<INFO COLOR="1"> \xff')
        same("coloured not UTF-8", jobs._coloured, t / "bad.nml")
        same("coloured gone", jobs._coloured, t / "gone.nml")
        bk = t / "tk"
        bk.mkdir()
        same("latest backup none", jobs._latest_backup, bk)
        for n in ("2026-01-01", "2026-03-01.restored", "2026-02-01", "2026-04-01" + traktor.WRITTEN_SUFFIX, "Z", "é"):
            (bk / (traktor.BACKUP_PREFIX + n)).write_text("x")
            same(f"latest backup {n}", jobs._latest_backup, bk)
        (bk / "collection.nml.before").write_text("x")
        same("latest backup gone folder", jobs._latest_backup, t / "nope")
        jobs.HOME = t
        try:
            for n in ("at-145", "at-135.5", "at-1.2.3", "at-.", "at-", "at-١٤٥", "at-x", "at-90", "at-0145", "atx"):
                d = t / n
                d.mkdir()
                if n != "at-90":
                    (d / "collection.db").write_text("")
                same(f"tempo views {n}", jobs._tempo_views)
            (t / "at-200").write_text("a file")
            same("tempo views file", jobs._tempo_views)
            for content in (None, b'{"app": "traktor"}', b'{"app": "rekordbox"}', b"[]", b"null", b"{", b"\xef\xbb\xbf{}",
                            b'{"app": "traktor", "app": "x"}', b'{"app": 1}', b"\xff", b'"traktor"'):
                for copy in (False, True):
                    f = t / (sync.COPY_LAST if copy else sync.LAST)
                    f.unlink(missing_ok=True)
                    if content is not None:
                        f.write_bytes(content)
                    same(f"sync undoable {content!r} copy={copy}", jobs._sync_undoable, copy)
        finally:
            jobs.HOME = old_jhome
    missing = [f for f in FUNCS if f not in ran]
    print(f"jobs: {total - bad} of {total} identical" + (f"; Rust never answered {', '.join(missing)}" if missing else ""))
    return int(bad > 0 or bool(missing))


if __name__ == "__main__":
    import sys

    sys.exit(check(sys.argv[1] if len(sys.argv) > 1 else None))

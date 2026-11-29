"""Stage 13-6 (docs/RUST.md): names.py, keys.py, edit.py and mygenres.py's pure parts in Rust (crates/library
names.rs, keys.rs, edit.rs, mygenres.rs) against the Python code inside traktor.python_only().

names: `usable` on odd names, `plan` on a copy of the real collection.db with the DJ app's real names (files read
only) and on a made-up one, `_stamp_text` (no save) on the real collection.nml and made-up texts. keys: `index_of`
on odd codes, `relation` on all 24 x 24 pairs, `compare`, `report` and `report_text` on the real copy and made-up
databases. edit: `parse` on many inputs, `find_track` on the copy, the plan with made-up `current` values.
mygenres: the sets from the real playlists and Genre field and made-up ones, `_tempo_view_loaded` on made-up state
files. Every answer and error (type and text) must be the same. The plant `edits` changes one Rust answer; a spy
fails the step if any of the 14 Rust functions never answered.
"""
from __future__ import annotations

import random
import shutil
import sqlite3
import tempfile
from pathlib import Path

PLANTS = ("edits",)
FUNCS = ("names_usable", "names_plan", "names_stamp_text", "keys_index_of", "keys_relation", "keys_compare",
         "keys_report", "keys_report_text", "edit_parse", "edit_find_track", "edit_plan", "mygenres_playlist_sets",
         "mygenres_genre_sets", "mygenres_tempo_view_loaded")

NAMES = [("/m/Ayū - Song.flac", {"artist": "Ay", "title": "Song"}), ("/m/Ayū - Song.flac", {"artist": "Ayū"}),
         ("/m/A - B.mp3", {"artist": " A ", "title": "A - B"}), ("/m/x.mp3", {"artist": "", "title": None}),
         ("/m/.hidden", {"title": ".hidden"}), ("/m/a.b.c", {"title": "a.b"}), ("/m/Café - x.mp3",
         {"artist": "Café"}), ("/m/x_y - z.mp3", {"artist": "x"}), ("/m/x-y - z.mp3", {"artist": "x"}),
         ("/m/aaa.mp3", {"artist": "aa"}), ("/m/ab ab.mp3", {"artist": "ab"}), ("/m/abab.mp3", {"artist": "bab"}),
         ("/m/x　y.mp3", {"title": "　y"}), ("/m/x.", {"title": "x."}), ("/", {"title": "a"}),
         ("/m/T.mp3", {}), ("/m/T.mp3", {"artist": " x ", "title": "T"}), ("/m/日本 - 曲.flac", {"artist": "日本"}),
         ("/m/日本語 - 曲.flac", {"artist": "日本"}), ("rel/x - y.wav", {"artist": "x", "title": "y"})]

CAMELOTS = [None, "", "A", "B", "1A", "12B", "13A", "0A", "-1A", "+1A", " 1A", "1a", "٨A", "²A", "1_0A", "08B", "8C",
            "8AB", "12", "1 A", "١٢B", "99999999999999999999A"]

PARSE = [("colour", v) for v in ("1", "7", "0", "8", "²", "٣", "red", "RED", " Violet ", "magenta", "x", "", "Rot")] + \
        [("key", v) for v in ("8A", "8a", " 11 b", "13A", "0B", "²A", "٨A", "Am", "A minor", "A Minor", "Eb major",
                              "Eb Major", "F#", "f#m", "Bbm", "H", "m", "minor", "", "C# MINOR", "Cmajor", "ßA",
                              "ﬀ", "1AB", "Dbminor", "e minor", "AM")] + \
        [("genre", v) for v in ("Techno", "  ", " House ", "é")] + \
        [("hype", v) for v in ("1", "10", "11", "0", "5.0", "²", "٥", "-1", "x")] + \
        [("bpm", v) for v in ("145", "145.5", "40", "39.99", "300", "300.5", "nan", "inf", "1_45", "١٤٥", "", "x",
                              "126.49999", " 128 ")] + [("speed", "1"), ("Colour", "1")]

PLANS = [({"colour": "Red"}, []), ({"colour": "2"}, ["colour"]), ({}, ["colour"]), ({"key": "8A"}, []),
         ({"genre": "Techno", "hype": 7, "bpm": 145}, ["hype"]), ({}, ["genre", "bpm", "hype"]), ({}, []),
         (None, ["key"]), ({"colour": "", "hype": None}, []), ({"hype": 0}, []), ({"x": 1}, []), ({}, ["colour", "x"]),
         ({"bpm": "x"}, ["genre"]), ({"genre": "A"}, ["genre"]), ({"colour": True}, []), ({"key": "Am", "colour": 3}, ["colour"])]
NOWS = [("Red", "8A", {}, []), (None, None, {"genre": "House", "hype": "7"}, ["colour", "genre"]),
        ("Blue", "", {"bpm": "128"}, ["colour"]), ("", "8A", {"hype": "3"}, [])]


def _call(f, *a):
    try:
        r = f(*a)
    except (ValueError, OSError, TypeError, AttributeError, SystemExit) as e:
        return (type(e).__name__, str(e))
    return r


def _made_up_db(path: Path, music: Path) -> None:
    con = sqlite3.connect(path)
    con.execute("CREATE TABLE tracks (path TEXT PRIMARY KEY, artist TEXT, title TEXT, camelot TEXT, "
                "traktor_camelot TEXT, cnn_camelot TEXT, cnn_confidence REAL)")
    rnd = random.Random(7)
    codes = [c for c in CAMELOTS if c] + [f"{n}{l}" for n in range(1, 13) for l in "AB"] * 4
    for i in range(120):
        p = music / f"t{i:03d} - x{i % 7}.flac"
        con.execute("INSERT INTO tracks VALUES (?,?,?,?,?,?,?)",
                    (str(p), rnd.choice([None, "", "A"]), rnd.choice([None, "", "T"]), rnd.choice(codes + [None]),
                     rnd.choice(codes + [None]), rnd.choice(codes + [None]), rnd.choice([0.5, 0.25, 0.125, 0.9, 0.5])))
    con.commit()
    con.close()


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, collection, edit, keys, library, mygenres, names, traktor

    if analysis._rust("keys_compare") is None:
        print("edits: the module has no keys_compare (built before stage 13-6); FAIL")
        return 1
    orig, ran = analysis._rust, set()

    def spy(name, python=False):
        f = orig(name, python)
        if f is None or python or not name.startswith(("names_", "keys_", "edit_", "mygenres_")):
            return f

        def g(*a):
            r = f(*a)
            ran.add(name)
            if plant == "edits" and name == "keys_compare" and len(a[0]) > 3:
                r = {**r, "tracks": r["tracks"] + 1}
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
        if mine != ref or type(mine) is not type(ref):
            bad += 1
            if bad <= 10:
                print(f"  {what}: Rust {mine!r}\n  {' ' * len(what)}  Python {ref!r}")

    for i, (p, dj) in enumerate(NAMES):
        same(f"usable {i} {p!r} {dj!r}", names.usable, p, dj)
    for c in CAMELOTS:
        same(f"index_of {c!r}", keys.index_of, c)
    for e in range(24):
        for r in range(24):
            same(f"relation {e} {r}", keys.relation, e, r)
    rnd = random.Random(3)
    for n in (0, 1, 2, 3, 7, 10, 33, 100, 487):
        same(f"compare {n}", keys.compare, [(rnd.randrange(24), rnd.randrange(24)) for _ in range(n)])
    for field, v in PARSE:
        same(f"parse {field} {v!r}", edit.parse, field, v)
    for v in (7, 1.0, True, None, 145.5):
        same(f"parse {v!r}", edit.parse, "hype", v)

    old = collection.DB, collection.NATIVE_DB, analysis.HOME, edit.current
    with tempfile.TemporaryDirectory() as td:
        t = Path(td).resolve()
        music = t / "music"
        music.mkdir()
        dbs = []
        made = t / "made.db"
        _made_up_db(made, music)
        dbs.append(made)
        if old[0].exists():
            shutil.copy2(old[0], t / "real.db")
            dbs.append(t / "real.db")
        try:
            meta = library.track_meta()
        except SystemExit:
            meta = {}
        made_meta = {str(music / f"t{i:03d} - x{i % 7}.flac"): {"artist": "t", "title": f"x{i % 7}"} for i in range(120)}
        try:
            for db in dbs:
                collection.DB = collection.NATIVE_DB = db
                for m in (meta, made_meta, {}):
                    same(f"plan {db.name} {len(m)}", names.plan, m)
                with sqlite3.connect(db) as con:
                    con.row_factory = sqlite3.Row
                    for show in (0, 5, 20, 1000):
                        same(f"report {db.name} {show}", keys.report, con, show)
                    out = keys.report(con, 20)
                    same(f"report_text {db.name}", keys.report_text, out)
                    paths = [r[0] for r in con.execute("SELECT path FROM tracks ORDER BY path")]
                for q in ([paths[0]] if paths else []) + ["t00", "T001", "x3", "nope", "", ".flac", "ĳ"] + \
                         [p[-12:] for p in paths[:40:7]]:
                    same(f"find_track {db.name} {q!r}", edit.find_track, q)
            for i, (ch, cl) in enumerate(PLANS):
                for j, now in enumerate(NOWS):
                    edit.current = lambda p, now=now: {"colour": now[0], "key": now[1], "by_hand": now[2], "held": now[3]}
                    same(f"plan {i} now {j}", edit._plan, "/x", ch, cl)
        finally:
            collection.DB, collection.NATIVE_DB, analysis.HOME, edit.current = old

        texts = []
        try:
            nml = traktor.find_collection(None)
            texts.append(("real", nml.read_text(encoding="utf-8"), set(list(meta)[::3])))
        except SystemExit:
            nml = t / "c.nml"
            print("  (no Traktor collection here: the real stamp text skipped)")
        f1 = music / "t001 - x1.flac"
        f1.write_bytes(b"not audio")
        loc = f'<LOCATION DIR="/:{music.relative_to("/").as_posix().replace("/", "/:")}/:" FILE="t001 - x1.flac" VOLUME="">'
        for i, txt in enumerate([
                "<NML><COLLECTION>" + f"<ENTRY>{loc}</ENTRY>" + "<ENTRY>x</ENTRY></COLLECTION></NML>",
                "<NML>no collection</NML>", "</COLLECTION><COLLECTION>", "<COLLECTION><ENTRYX>" + loc + "</ENTRY></COLLECTION>",
                "<COLLECTION><ENTRY " + loc.replace(">", ' A=">">') + "</ENTRY></COLLECTION>",
                "<COLLECTION><ENTRY>" + loc + "<ENTRY>" + loc + "</ENTRY></COLLECTION>",
                "<COLLECTION><ENTRY><LOCATION DIR=\"unclosed>" + "</ENTRY></COLLECTION>"]):
            texts.append((f"made {i}", txt, {str(f1)}))
        for what, txt, ps in texts:
            same(f"stamp_text {what}", names._stamp_text, txt, ps, nml)

        try:
            pls = library.playlists(None)
            field = library.genre_field(None)["genres"]
        except SystemExit:
            pls, field = [], {}
        real_paths = [p["path"] for p in pls]
        made_pl = [{"path": "a", "name": "G", "files": ["1", "2", "2"]}, {"path": "b", "name": "G", "files": ["3", "1"]},
                   {"path": "c", "name": "H", "files": ["1", "4"]}, {"path": "a", "name": "I", "files": ["5"]}]
        orig_pl, orig_gf = library.playlists, library.genre_field
        try:
            for listed, ticks in ((pls, [real_paths[:3], real_paths[::2], real_paths]), (made_pl, [["a"], ["a", "b"],
                                  ["a", "b", "c"], ["b", "b"], ["c", "zz"], ["zz", "yy"]])):
                library.playlists = lambda nml=None, listed=listed: listed
                for tk in ticks:
                    if tk:
                        same(f"playlist sets {tk[:3]!r}", mygenres.traktor_sets, tk)
            genres_ = list(field)
            for gf, picks in ((field, [genres_[:2], genres_[::3], genres_]), ({"X": ["1"], "Y": []}, [["X"], ["X", "X"],
                              ["Y"], ["Z", "X"]])):
                library.genre_field = lambda nml=None, gf=gf: {"genres": gf, "multi": 0}
                analysis.HOME = t
                for g in picks:
                    if g:
                        same(f"genre sets {g[:3]!r}", mygenres.traktor_sets, None, g)
        finally:
            library.playlists, library.genre_field = orig_pl, orig_gf
            analysis.HOME = old[2]

        analysis.HOME = t
        try:
            st = t / traktor.TEMPO_STATE
            for content in (None, b'{"collection": "x"}', b'{"collection": "x", "app": "rekordbox"}', b'{"collection": ""}',
                            b"[]", b"null", b"{", b"\xef\xbb\xbf{}", b'{"collection": 1, "app": 1}', b"\xff", b'"x"',
                            b'{"collection": [0]}', b'{"collection": "x", "app": "traktor", "app": "y"}'):
                st.unlink(missing_ok=True)
                if content is not None:
                    st.write_bytes(content)
                same(f"tempo view loaded {content!r}", mygenres._tempo_view_loaded)
            st.unlink()
            st.mkdir()
            same("tempo view loaded dir", mygenres._tempo_view_loaded)
        finally:
            analysis.HOME = old[2]
    missing = [f for f in FUNCS if f not in ran]
    print(f"edits: {total - bad} of {total} identical" + (f"; Rust never answered {', '.join(missing)}" if missing else ""))
    return int(bad > 0 or bool(missing))


if __name__ == "__main__":
    import sys

    sys.exit(check(sys.argv[1] if len(sys.argv) > 1 else None))

"""Stage 11a (docs/RUST.md): tempo.py's compare_rows / report / report_text / shifted_colour and lexicon.py's
_paths / smartlist / build / unload plan, Rust against python=True; stage 11b: build_view and unload's entry pass
on the real collection.nml's text (read once, never written), output text byte for byte.

No real tempo view or running Lexicon is needed: the view is made from the normal library's rows (read only) in an
in-memory database, with colour shifts, genre changes, hype moves, source BPMs of 0 and None, and rows the native
side lacks. Lexicon's tracks are made from the same rows in the forms Lexicon writes (/Volumes/<disk>/…, C:/…, NFD,
other case, odd colours, comments with and without hype, energy as int, float, 0 and None), plus tracks not in the
view; the unload plan runs on the remembered changes with some put back, some edited by hand and some gone.
build_view's view is the same made-up one; unload runs on the view as built and on a copy edited "in Traktor"
(genres and colours changed by hand, colours 0 / 8 / ٣, a stamp moved, a remembered key that isn't there).
"""
from __future__ import annotations

import functools
import re
import sqlite3
import unicodedata

PLANTS = ("tempo-report", "lex-plan", "tempo-nml")


def _view(native: dict) -> sqlite3.Connection:
    rows = list(native.values())
    cols = list(rows[0].keys())
    extra = [c for c in ("source_bpm", "native_color_position") if c not in cols]
    con = sqlite3.connect(":memory:")
    con.row_factory = sqlite3.Row
    con.execute("CREATE TABLE tracks (" + ", ".join('"' + c + '"' for c in cols + extra) + ")")
    q = f"INSERT INTO tracks VALUES ({', '.join('?' * len(cols + extra))})"
    for i, r in enumerate(rows):
        d = dict(r)
        d["native_color_position"] = d.get("color_position")
        if d.get("color_position") is not None:
            d["color_position"] = d["color_position"] + ((i * 37) % 23 - 11) / 7.3  # -1.5 .. +1.5, halves too
        if i % 5 == 1 and d.get("genre_2"):
            d["genre"], d["genre_2"] = d["genre_2"], d["genre"]
        if i % 7 == 3:
            d["genre"] = None
        if d.get("hype") is not None:
            d["hype"] = max(1, min(10, d["hype"] + (i % 5) - 2))
        d["source_bpm"] = [d.get("bpm"), d.get("bpm"), 0, None, 126.71, 145.0][i % 6] if i % 6 > 1 else d.get("bpm")
        con.execute(q, [d.get(c) for c in cols + extra])
    for k, p in enumerate(("/nowhere/a.mp3", "/nowhere/b.flac")):  # not in the normal library: left out
        con.execute(q, [p if c == "path" else ("track" if c == "type" else None) for c in cols + extra])
    return con


def _lexicon_tracks(native: dict) -> list[dict]:
    out = []
    colours = ["red", "Orange", "YELLOW", "green", "blue", "violet", "magenta", "red_dark", "", None, "teal"]
    for i, (p, r) in enumerate(native.items()):
        loc = [f"/Volumes/Macintosh HD{p}", p, unicodedata.normalize("NFD", p), "C:/" + p.lstrip("/"),
               f"/Volumes/Other{p}"][i % 5]
        out.append({"id": [i, str(i)][i % 2], "location": loc, "title": [r["title"], None, ""][i % 3],
                    "genre": [r["genre"], "", None, "House; Techno", r["genre_2"]][i % 5],
                    "color": colours[i % len(colours)],
                    "comment": [None, "", "Hype!", "Purchased at Beatport.com Hype 7", f"note Hype {i % 10}"][i % 5],
                    "energy": [None, 0, 7, 6.0, r["hype"], 3.5][i % 6]})
    out += [{"id": 10**6, "location": "/Volumes/X/gone.mp3", "title": "x", "genre": "", "color": "red", "comment": None,
             "energy": 1}, {"id": 10**6 + 1, "location": None, "title": None, "genre": None, "color": None,
                            "comment": None, "energy": None}]
    return out



def _edited(text: str) -> str:
    """The view text as if changed in Traktor while loaded."""
    k = [0]

    def edit(m):
        e, k[0] = m.group(0), k[0] + 1
        i = k[0]
        if i % 6 == 1:
            e = re.sub(r'(<INFO\b[^>]*?\sGENRE=")[^"]*"', r'\1Hand Picked"', e, count=1)
        if i % 6 == 2:
            e = re.sub(r'(<INFO\b[^>]*?\sCOLOR=")[^"]*"', '\\g<1>' + ["0", "8", "\u0663", "5"][i % 4] + '"', e, count=1)
        if i % 9 == 4:
            e = re.sub(r'MODIFIED_TIME="\d+"', 'MODIFIED_TIME="1"', e, count=1)
        return e

    return re.sub(r"<ENTRY\b.*?</ENTRY>", edit, text, flags=re.S)


def _nml(con, held, plant: str | None) -> tuple[list, list, str]:
    """build_view + unload_text, Rust and Python; ([rust lines], [python lines], summary)."""
    from dj_track_analyzer import tempo, traktor

    path = traktor.find_collection(None)
    text = path.read_text(encoding="utf-8")
    real_view_db = tempo.view_db
    out = {"rust": [], "python": []}
    try:
        tempo.view_db = lambda bpm: con
        for mode in ("rust", "python"):
            py = mode == "python"
            log = out[mode]
            with (traktor.python_only() if py else _nothing()):
                for bpm in (145.0, 99.5):
                    new, rem, stats = tempo.build_view(text, bpm, path, python=py)
                    if plant == "tempo-nml" and not py:
                        i = new.index('GENRE="') + 7
                        new = new[:i] + chr(ord(new[i]) ^ 1) + new[i + 1:]
                    log += [f"view {bpm} text " + new, f"view {bpm} remembered {rem!r}", f"view {bpm} stats {stats!r}"]
                    tracks = dict(rem["tracks"])
                    tracks["|/nowhere/|x.mp3"] = {"GENRE": ["a", "b"]}
                    for name, t in (("as built", new), ("edited", _edited(new))):
                        st, kept = {"restored": 0, "kept_your_changes": 0}, []
                        back = tempo.unload_text(t, path, tracks, st, kept, python=py)
                        log += [f"unload {bpm} {name} text " + back, f"unload {bpm} {name} {st!r} {kept!r}"]
    finally:
        tempo.view_db = real_view_db
    n = len(out["python"][2])
    return out["rust"], out["python"], f"build_view + unload on {path.name} ({len(text) // 1024} KB, stats {n} chars)"


class _nothing:
    def __enter__(self):
        return None

    def __exit__(self, *a):
        return False

def check(plant: str | None) -> int:
    from dj_track_analyzer import collection, lexicon, tempo

    native = tempo.native_rows()
    if not native:
        print("tempo: no analysed tracks in the normal library; skipped")
        return 0
    con = _view(native)
    paths = list(native)
    held = {"genre": set(paths[::11]), "colour": set(paths[3::13])}
    real_held = collection.held
    out = {"rust": [], "python": []}
    try:
        collection.held = lambda field: held["genre" if field == "genre" else "colour"]
        lex_tracks = _lexicon_tracks(native)
        for mode in ("rust", "python"):
            py = mode == "python"
            log = out[mode]
            for bpm in (145.0, 128, 99.5):
                log.append(f"compare {bpm} {tempo.compare_rows(bpm, con, python=py, native=native)!r}")
                for limit in (15, 3, 1000):
                    d = tempo.report(bpm, limit, python=py, con=con, native=native)
                    log.append(f"report {bpm} {limit} {d!r}")
                    log.append(f"text {bpm} {limit} " + tempo.report_text(d, python=py))
            for args in ((3, 1.5, 1.0), (3, 0.5, 1.0), (7, 9.0, 0.0), (1, -9.0, 0.0), (None, 1.0, 1.0), (2, None, 1.0)):
                log.append(f"shifted {args} {tempo.shifted_colour(*args, python=py)}")
            for loc in [t["location"] for t in lex_tracks[:40]] + ["/Volumes/D/a\n", "/Volumes//x", "c:/x/y", None, ""]:
                log.append(f"paths {loc!r} {lexicon._paths(loc, python=py)!r}")
            for g in ("Trance", "Drum & Bass (UK)", "a.b*c?[d]{e}|f/g\\h^$"):
                log.append(f"smartlist {g} {lexicon.smartlist(g, python=py)!r}")
            sc = functools.partial(tempo.shifted_colour, python=py)
            changes, stats, genres = lexicon.build(145.0, con, sc, python=py, lex_tracks=lex_tracks)
            log.append(f"build {changes!r}")
            log.append(f"build stats {stats!r}")
            log.append(f"build genres {genres!r}")
            now = []
            for k, t in enumerate(lex_tracks):
                ch = changes.get(str(t["id"]))
                t = dict(t)
                if ch and k % 4 != 3:  # loaded: Lexicon holds the view's values …
                    for f in lexicon.FIELDS:
                        if f in ch:
                            t[f] = ch[f][1]
                    if k % 4 == 1:  # … and you changed one by hand
                        t["genre"], t["energy"] = "Hand Picked", 9
                if k % 9 != 8:  # some gone from Lexicon
                    now.append(t)
            log.append(f"restore {lexicon._restore(changes, now, python=py)!r}")
        nml_rust, nml_py, nml_note = _nml(con, held, plant)
    finally:
        collection.held = real_held
    mine, ref = out["rust"] + nml_rust, out["python"] + nml_py
    if plant == "tempo-report":
        i = next(k for k, s in enumerate(mine) if s.startswith("report"))
        mine[i] = mine[i].replace("'colour_changed': ", "'colour_changed': 1", 1)
    elif plant == "lex-plan":
        i = next(k for k, s in enumerate(mine) if s.startswith("restore"))
        mine[i] = mine[i][:-2] + chr(ord(mine[i][-2]) ^ 1) + mine[i][-1]
    diff = [(a, b) for a, b in zip(mine, ref) if a != b] + ([("len", "")] if len(mine) != len(ref) else [])
    for a, b in diff[:6]:
        print(f"  DIFF\n    rust   {a[:300]}\n    python {b[:300]}")
    n_changes = len(changes)
    print(f"tempo + lexicon: {len(ref) - len(diff)} of {len(ref)} identical ({len(native)} tracks in the made-up view, "
          f"{len(lex_tracks)} Lexicon tracks, {n_changes} Lexicon changes; {nml_note})" + (f", planted {plant}" if plant else ""))
    return 1 if diff else 0

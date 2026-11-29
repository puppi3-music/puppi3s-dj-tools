"""
Whole-collection scanning and search.

  uv run dj-track-analyzer scan ~/Music/Collection            analyze everything (resumable)
  uv run dj-track-analyzer scan ~/Music/Collection --workers 4
  uv run dj-track-analyzer export ~/Desktop/collection.csv    spreadsheet of the results

Results live in data/collection.db. Re-running `scan` only analyzes new or
changed files, and Ctrl-C is safe: everything finished so far is kept.
"""

from __future__ import annotations

import csv
import json
import math
import os
import os as _real_os
import signal
import sqlite3
import sys
import time
import unicodedata
from pathlib import Path

from . import analysis
from .analysis import AUDIO_EXTS, HOME, log

DB = HOME / "collection.db"


def _rs(name: str, *args):
    """crates/library collection.rs's version of a function here (docs/RUST.md stage 13-2), or traktor._NO inside
    traktor.python_only() (the reference, for dsp/check_collection.py and the tests), on a module built before 13-2,
    or where Rust leaves it to Python."""
    from .traktor import _NO, _python_only

    if os is not _real_os:  # tests simulating Windows' os.path: the Python code under those rules
        return _NO
    f = analysis._rust("collection_" + name, _python_only.get())
    if f is None:
        return _NO
    try:
        return f(*args)
    except (NotImplementedError, UnicodeEncodeError):  # a lone surrogate can't cross into Rust: Python's code
        return _NO


def _no(x) -> bool:
    from .traktor import _NO

    return x is _NO
DEFAULT_CSV = HOME / "collection.csv"

COLUMNS = [
    # (name, sql type)
    ("path", "TEXT PRIMARY KEY"), ("folder", "TEXT"), ("filename", "TEXT"),
    ("artist", "TEXT"), ("title", "TEXT"), ("album", "TEXT"), ("tag_genre", "TEXT"),
    ("type", "TEXT"), ("duration_sec", "REAL"),
    ("bpm", "REAL"), ("bpm_confidence", "REAL"), ("key", "TEXT"), ("camelot", "TEXT"),
    ("key_strength", "REAL"), ("traktor_bpm", "REAL"), ("traktor_camelot", "TEXT"),
    # MusicalKeyCNN's key (keycnn.py): our key (OUR_CAMELOT_SQL); Essentia's above stays for the colour model
    ("cnn_key", "TEXT"), ("cnn_camelot", "TEXT"), ("cnn_confidence", "REAL"),
    ("lufs", "REAL"), ("loudness_range", "REAL"),
    ("genre", "TEXT"), ("genre_score", "REAL"), ("genre_2", "TEXT"), ("genre_3", "TEXT"),
    ("genre_2_score", "REAL"), ("genre_3_score", "REAL"),
    ("traktor_color", "TEXT"), ("color", "TEXT"), ("color_position", "REAL"), ("color_confidence", "REAL"),
    ("mood_aggressive", "REAL"), ("mood_happy", "REAL"), ("mood_party", "REAL"), ("mood_relaxed", "REAL"),
    ("mood_sad", "REAL"), ("instruments", "TEXT"), ("approachability", "REAL"), ("hype", "INTEGER"),
    # trained_genre: what your trained genres say (None: none of them fits); nearest_genre: the closest of yours even
    # then. my_genre: per the Setup tab's genre switch (starter: None; both: trained_genre; mine: nearest_genre), or
    # a genre set by hand. Everything that uses your genre reads my_genre.
    ("styles", "TEXT"), ("my_genre", "TEXT"), ("my_genre_confidence", "REAL"),
    ("trained_genre", "TEXT"), ("trained_genre_confidence", "REAL"),
    ("nearest_genre", "TEXT"), ("nearest_genre_confidence", "REAL"),
    ("error", "TEXT"), ("size", "INTEGER"), ("mtime", "INTEGER"), ("scanned_at", "TEXT"),
]
NAMES = [c for c, _ in COLUMNS]

# What the user mixes with: Traktor's BPM/key where Traktor has one (possibly corrected by hand),
# else our own measurement. Used for search, mix suggestions, hype filters and tag writing.
# Our key is MusicalKeyCNN's where it was measured (75% same as Traktor's on a test collection vs 58% for
# Essentia's), else Essentia's; `key`/`camelot` stay Essentia's, which the colour model was trained on.
BPM_SQL = "COALESCE(traktor_bpm, bpm)"
OUR_CAMELOT_SQL = "COALESCE(cnn_camelot, camelot)"
CAMELOT_SQL = "COALESCE(traktor_camelot, cnn_camelot, camelot)"


def mix_bpm(row) -> float | None:
    return row["traktor_bpm"] or row["bpm"]


def our_camelot(row) -> str | None:
    return row["cnn_camelot"] or row["camelot"]


def our_key(row) -> str | None:
    """'A minor': the CNN's where measured, else Essentia's."""
    return row["cnn_key"] or row["key"]


def mix_camelot(row) -> str | None:
    return row["traktor_camelot"] or our_camelot(row)


# Held tracks: the writers (tag, scan --write-tags, traktor, colors review --apply, tempo load, Lexicon) leave
# their genre / colour as it is. Kept in the normal library's database, also while a tempo view is in use.
NATIVE_DB = DB
HOLDS = {"genre": ("genre_keep", "genre"), "colour": ("color_keep", "colour")}  # kind: (table, value column)


def _hold_db() -> sqlite3.Connection:
    con = sqlite3.connect(NATIVE_DB)
    if _no(_rs("hold_tables", con)):
        for table, col in HOLDS.values():
            con.execute(f"CREATE TABLE IF NOT EXISTS {table} (path TEXT PRIMARY KEY, {col} TEXT, at TEXT)")
    return con


def held(kind: str) -> set[str]:
    """Paths whose genre ("genre") or colour ("colour") is held."""
    if not NATIVE_DB.exists():
        return set()
    with _hold_db() as con:
        if not _no(rs := _rs("held", con, kind)):
            return set(rs)
        return {r[0] for r in con.execute(f"SELECT path FROM {HOLDS[kind][0]}")}


def set_hold(kind: str, values: dict[str, str | None], on: bool = True) -> int:
    """Hold (on) or release the genre/colour of these tracks. values: {path: the value held, for display}."""
    table, _col = HOLDS[kind]
    with _hold_db() as con:
        if not _no(n := _rs("set_hold", con, kind, values, on)):
            pass
        elif on:
            now = time.strftime("%Y-%m-%d %H:%M")
            con.executemany(f"INSERT OR IGNORE INTO {table} VALUES (?, ?, ?)", [(p, v, now) for p, v in values.items()])
        else:
            con.executemany(f"DELETE FROM {table} WHERE path=?", [(p,) for p in values])
        if _no(n):
            n = con.total_changes
    log_feedback("hold", [(p, {"what": kind, "on": on, "value": v}) for p, v in values.items()])
    return n


# Values set by hand (`edit`, the page's Edit): field → the columns they replace. The analysis rewrites these
# (scan, regenre, hype, Traktor's BPM), so `apply_manual` puts them back after each; `was` keeps what they
# replaced, put back when the field is cleared. Colour and key go into Traktor itself, which already wins.
MANUAL = {"genre": ("genre", "my_genre"), "hype": ("hype",), "bpm": ("traktor_bpm",)}


def _manual_table(con) -> None:
    if not _no(_rs("manual_table", con)):
        return
    con.execute("CREATE TABLE IF NOT EXISTS manual (path TEXT, field TEXT, value TEXT, was TEXT, at TEXT, "
                "PRIMARY KEY (path, field))")


def _manual_cols(field: str, value: str) -> tuple:
    if field == "genre":
        return value, value  # your genre too, so "your genre, else ours" shows it
    return (int(value),) if field == "hype" else (float(value),)


def manual() -> dict[str, dict[str, str]]:
    """{path: {field: value}} for the values set by hand."""
    if not NATIVE_DB.exists():
        return {}
    out: dict[str, dict[str, str]] = {}
    with sqlite3.connect(NATIVE_DB) as con:
        if not _no(rs := _rs("manual", con)):
            return rs
        _manual_table(con)
        for p, f, v in con.execute("SELECT path, field, value FROM manual"):
            out.setdefault(p, {})[f] = v
    return out


def _is_native(con) -> bool:
    f = con.execute("PRAGMA database_list").fetchone()[2]
    return bool(f) and Path(f).resolve() == NATIVE_DB.resolve()


def apply_manual(con) -> int:
    """Put the hand-set values back over what the analysis just wrote (normal library only). Returns how many."""
    if not _no(rs := _rs("apply_manual", con, str(NATIVE_DB))):
        return rs
    if not _is_native(con):
        return 0
    _manual_table(con)
    n = 0
    for p, field, value, was in con.execute("SELECT path, field, value, was FROM manual").fetchall():
        cols = MANUAL[field]
        cur = con.execute(f"SELECT {', '.join(cols)} FROM tracks WHERE path=?", (p,)).fetchone()
        want = _manual_cols(field, value)
        if cur is None or tuple(cur) == want:
            continue
        # per column: what the analysis wrote now, or (still the hand value there) what it replaced before
        was = [c if c != w else o for c, w, o in zip(cur, want, json.loads(was))]
        con.execute("UPDATE manual SET was=? WHERE path=? AND field=?", (json.dumps(was), p, field))
        con.execute(f"UPDATE tracks SET {', '.join(f'{c}=?' for c in cols)} WHERE path=?", [*want, p])
        n += 1
    con.commit()
    return n


def set_manual(path: str, field: str, value: str | None) -> None:
    """Set a field by hand, or (None) clear it: the columns get back what the hand value replaced."""
    cols = MANUAL[field]
    with sqlite3.connect(NATIVE_DB) as con:
        done = not _no(_rs("set_manual", con, path, field, None if value is None else str(value)))
    if done:
        log_feedback("manual", [(path, {"field": field, "value": value})])
        return
    with sqlite3.connect(NATIVE_DB) as con:
        _manual_table(con)
        had = con.execute("SELECT was FROM manual WHERE path=? AND field=?", (path, field)).fetchone()
        if value is None:
            if had:
                con.execute(f"UPDATE tracks SET {', '.join(f'{c}=?' for c in cols)} WHERE path=?",
                            [*json.loads(had[0]), path])
                con.execute("DELETE FROM manual WHERE path=? AND field=?", (path, field))
        else:
            if not had:
                cur = con.execute(f"SELECT {', '.join(cols)} FROM tracks WHERE path=?", (path,)).fetchone()
                if cur is None:  # was a TypeError (docs/notes/bugs.md)
                    raise ValueError(f"{path} is not in the collection; scan it first")
                con.execute("INSERT INTO manual VALUES (?, ?, ?, ?, ?)",
                            (path, field, None, json.dumps(list(cur)), time.strftime("%Y-%m-%d %H:%M")))
            con.execute("UPDATE manual SET value=?, at=? WHERE path=? AND field=?",
                        (str(value), time.strftime("%Y-%m-%d %H:%M"), path, field))
            con.execute(f"UPDATE tracks SET {', '.join(f'{c}=?' for c in cols)} WHERE path=?",
                        [*_manual_cols(field, str(value)), path])
    log_feedback("manual", [(path, {"field": field, "value": value})])


def holds_list() -> dict:
    with _hold_db() as con:
        if not _no(rs := _rs("holds_list", con)):
            return rs
        return {kind: [{"file": Path(r[0]).name, kind: r[1], "since": r[2], "path": r[0]}
                       for r in con.execute(f"SELECT path, {col}, at FROM {table} ORDER BY at, path")]
                for kind, (table, col) in HOLDS.items()}


def hold_matching(kind: str, text: str, on: bool = True) -> dict:
    """Hold (or release) the scanned tracks whose path contains text. At most 10, so a typo can't hold half
    the collection."""
    t = text.lower()
    rs = None
    if on or NATIVE_DB.exists():  # nothing held without the database: Python's message below
        with (sqlite3.connect(NATIVE_DB) if on else _hold_db()) as con:
            rs = _rs("hold_matching", con, kind, text, on)
    if rs is not None and not _no(rs):
        set_hold(kind, rs, on)
        if not _no(out := _rs("hold_matching_result", kind, rs, on)):
            return out
        return {"held" if on else "released": sorted(Path(p).name for p in rs), "kind": kind}
    if on:
        with sqlite3.connect(NATIVE_DB) as con:
            rows = [r for r in con.execute("SELECT path, tag_genre, traktor_color FROM tracks") if t in r[0].lower()]
        values = {r[0]: r[1] if kind == "genre" else r[2] for r in rows}
    else:
        values = {p: None for p in held(kind) if t in p.lower()}
    if not values:
        raise SystemExit(f'No {"scanned" if on else "held"} track has "{text}" in its path.')
    if len(values) > 10:
        raise SystemExit(f'"{text}" matches {len(values)} tracks; use more of the name.')
    set_hold(kind, values, on)
    return {"held" if on else "released": sorted(Path(p).name for p in values), "kind": kind}


# Every no or ignore you give the app's suggestions, plus the grid fixes you write (which leave no trace once
# written), kept for good so a later experiment can test whether learning from them helps. Append-only; the
# latest row per track and kind is your current answer. Kinds (data): colour_no / colour_keep (review --apply:
# yours, model), hold (what, on), cue_ignore (hotcue, from_ms, to_ms, on), cue_unticked (at write: grid, free
# slots, starter, the suggestions you didn't tick), grid_ignore (bpm, grid_ms, on, the check's reading),
# grid_written (bpm, grid_ms, shift_ms).
def _plain(o):  # numpy numbers and arrays in a reading
    return o.tolist() if hasattr(o, "tolist") else str(o)


def _feedback_table(con) -> None:
    """Make the log; the first time, with the answers given before it existed (holds, ignored corrections and
    grids, at the time you gave them), so they count too."""
    if not _no(_rs("feedback_table", con)):
        return
    if con.execute("SELECT 1 FROM sqlite_master WHERE name='feedback'").fetchone():
        return
    con.execute("CREATE TABLE feedback (at TEXT, kind TEXT, path TEXT, data TEXT)")
    have = {r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type='table'")}
    rows = []
    for kind, (table, col) in HOLDS.items():
        if table in have:
            rows += [(at, "hold", p, json.dumps({"what": kind, "on": True, "value": v}, ensure_ascii=False))
                     for p, v, at in con.execute(f"SELECT path, {col}, at FROM {table}")]
    if "cue_ignore" in have:
        rows += [(at, "cue_ignore", p, json.dumps({"hotcue": h, "from_ms": f, "to_ms": t, "on": True}))
                 for p, h, f, t, at in con.execute("SELECT path, hotcue, from_ms, to_ms, at FROM cue_ignore")]
    if "grid_ignore" in have:
        rows += [(at, "grid_ignore", p, json.dumps({"bpm": b, "grid_ms": g, "on": True}))
                 for p, b, g, at in con.execute("SELECT path, bpm, grid_ms, at FROM grid_ignore")]
    con.executemany("INSERT INTO feedback VALUES (?, ?, ?, ?)", rows)


def log_feedback(kind: str, items: list[tuple[str, dict]]) -> None:
    if not items:
        return
    with sqlite3.connect(NATIVE_DB) as con:
        if not _no(_rs("log_feedback", con, kind, items)):
            return
        now = time.strftime("%Y-%m-%d %H:%M:%S")
        _feedback_table(con)
        con.executemany("INSERT INTO feedback VALUES (?, ?, ?, ?)",
                        [(now, kind, p, json.dumps(d, ensure_ascii=False, default=_plain)) for p, d in items])


def feedback_counts() -> dict[str, int]:
    """Tracks with each kind of answer (latest row per track and kind)."""
    if not NATIVE_DB.exists():
        return {}
    with sqlite3.connect(NATIVE_DB) as con:
        if not _no(rs := _rs("feedback_counts", con)):
            return rs
        _feedback_table(con)
        return dict(con.execute("SELECT kind, COUNT(DISTINCT path) FROM feedback GROUP BY kind").fetchall())


# Colours the app guessed into Traktor (`traktor` / `colors apply` filling in or overwriting a colour) that nobody has
# checked yet. `colors train` leaves such a track out while Traktor still has that colour: changing it in Traktor or
# accepting it (`accept_guesses`, the Tracks tab) makes it yours. Recolours you said yes to (`colors review --apply`)
# are never guesses. In the normal library's database, as the holds.
def _guess_db() -> sqlite3.Connection:
    con = sqlite3.connect(NATIVE_DB)
    if _no(_rs("guess_table", con)):
        con.execute("CREATE TABLE IF NOT EXISTS color_guess (path TEXT PRIMARY KEY, color INTEGER, at TEXT)")
    return con


def add_guesses(guesses: dict[str, int]) -> None:
    """Remember colours just written into Traktor without anyone checking them: {path: COLOR 1-7}."""
    if not guesses:
        return
    with _guess_db() as con:
        if not _no(_rs("add_guesses", con, guesses)):
            return
        now = time.strftime("%Y-%m-%d %H:%M")
        con.executemany("INSERT OR REPLACE INTO color_guess VALUES (?, ?, ?)", [(p, c, now) for p, c in guesses.items()])


def unchecked_guesses(traktor_colors: dict[str, int]) -> dict[str, int]:
    """The guesses Traktor still has, given {path: COLOR} as read from it now. One you changed since is yours."""
    if not NATIVE_DB.exists():
        return {}
    with _guess_db() as con:
        if not _no(rs := _rs("unchecked_guesses", con, traktor_colors)):
            return rs
        return {p: c for p, c in con.execute("SELECT path, color FROM color_guess") if traktor_colors.get(p) == c}


def accept_guesses(paths) -> int:
    """These tracks' colours are right (you checked them): they count as yours from now on."""
    paths = list(paths)
    if not paths or not NATIVE_DB.exists():
        return 0
    with _guess_db() as con:
        if not _no(rs := _rs("accept_guesses", con, paths)):
            return rs
        con.executemany("DELETE FROM color_guess WHERE path=?", [(p,) for p in paths])
        return con.total_changes


def db() -> sqlite3.Connection:
    HOME.mkdir(parents=True, exist_ok=True)
    con = sqlite3.connect(DB)
    con.row_factory = sqlite3.Row
    if not _no(old := _rs("ensure_tracks", con)):
        if old:
            _migrate_genre_switch(con)
        _rs("tracks_indexes", con)
        return con
    con.execute(f"CREATE TABLE IF NOT EXISTS tracks ({', '.join(f'{c} {t}' for c, t in COLUMNS)})")
    have = {r[1] for r in con.execute("PRAGMA table_info(tracks)")}
    for c, t in COLUMNS:  # databases from older versions get new columns added
        if c not in have:
            con.execute(f"ALTER TABLE tracks ADD COLUMN {c} {t}")
    if have and "trained_genre" not in have:
        _migrate_genre_switch(con)
    for idx in ("genre", "bpm", "camelot"):
        con.execute(f"CREATE INDEX IF NOT EXISTS ix_{idx} ON tracks({idx})")
    return con


def _migrate_genre_switch(con: sqlite3.Connection) -> None:
    # Before the genre switch, a trained genre (in my_genre) was used everywhere at once. It's kept as the
    # trained genre, and used again only when switched on (hand-set genres stay where they were).
    if not _no(_rs("migrate_genre_switch", con)):
        apply_manual(con)
        return
    _manual_table(con)
    hand = "path NOT IN (SELECT path FROM manual WHERE field='genre')"  # a hand genre was never a trained one
    con.execute(f"UPDATE tracks SET trained_genre=my_genre, trained_genre_confidence=my_genre_confidence, "
                f"nearest_genre=my_genre, nearest_genre_confidence=my_genre_confidence WHERE {hand}")
    con.execute("UPDATE tracks SET my_genre=NULL, my_genre_confidence=NULL")
    con.commit()
    apply_manual(con)


# ----------------------------------------------------------------------------
# Tags
# ----------------------------------------------------------------------------


def read_tags(p: Path, python: bool = False) -> dict:
    """Artist, title, album and genre from the file's tags ({} when it has none). python=True: mutagen itself (the
    reference for dsp/check.py); otherwise crates/tags, the same values (docs/RUST.md stage 5)."""
    try:
        rs = _rust_tags(p, True, python)
        if rs is not None:
            if rs is False or rs.easy_empty():
                return {}
            return {"artist": rs.easy_first("artist"), "title": rs.easy_first("title"),
                    "album": rs.easy_first("album"), "tag_genre": rs.easy_first("genre")}
        import mutagen

        f = mutagen.File(p, easy=True)
        if not f or not f.tags:
            return {}

        def first(k):
            v = f.tags.get(k)
            return str(v[0]) if v else None

        return {"artist": first("artist"), "title": first("title"),
                "album": first("album"), "tag_genre": first("genre")}
    except Exception:
        return {}


def _rust_tags(p: Path, easy: bool, python: bool = False):
    """The file opened by crates/tags as mutagen.File(p, easy) opens it: False where no type matches, None with
    python=True or on a module built before stage 5 (mutagen does those). Raises where mutagen would, and ValueError
    for a type mutagen picks that isn't one of AUDIO_EXTS' formats (Ogg FLAC/Speex, AAC, APEv2, ...)."""
    tags_open = analysis._rust("tags_open", python)
    if tags_open is None:
        return None
    f = tags_open(str(p), easy)
    return False if f is None else f


STD_KEY = {"major": "", "minor": "m"}


PITCH_NAMES = ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"]


def camelot_to_key(code: str) -> str | None:
    """'8A' -> 'Am', '8B' -> 'C' (standard key tag spelling); None for anything else."""
    if isinstance(code, str) and not _no(rs := _rs("camelot_to_key", code)):
        return rs
    try:
        num, letter = int(code[:-1]), code[-1].upper()
    except (ValueError, IndexError):
        return None
    if letter not in ("A", "B"):  # "8C" was C major (docs/notes/bugs.md)
        return None
    table = analysis.CAMELOT_MINOR if letter == "A" else analysis.CAMELOT_MAJOR
    pc = next((pc for pc, n in table.items() if n == num), None)
    return None if pc is None else PITCH_NAMES[pc] + ("m" if letter == "A" else "")


def _wanted(row: dict, fields: list[str], genre_held: set[str] | None = None) -> dict:
    """The tags to write. genre_held: held("genre"), read here when not given."""
    if "genre" in fields and row.get("genre") and genre_held is None:
        genre_held = held("genre")
    gh = bool(genre_held) and row.get("path") in genre_held
    if not _no(rs := _rs("wanted", row, fields, gh)):
        return rs
    wanted = {}
    our = row.get("cnn_key") or row.get("key")
    bpm = row.get("traktor_bpm") or row.get("bpm")
    cam = row.get("traktor_camelot") or row.get("cnn_camelot") or row.get("camelot")
    if "genre" in fields and row.get("genre") and not gh:
        wanted["genre"] = row["genre"]
    if "bpm" in fields and bpm:
        wanted["bpm"] = str(analysis.round_bpm(bpm))
    if "key" in fields:
        if row.get("traktor_camelot"):
            k = camelot_to_key(row["traktor_camelot"])
            if k:
                wanted["initialkey"] = k
        elif our and " " in our:  # a key without its scale: no key tag (was a ValueError, docs/notes/bugs.md)
            k, scale = our.split(" ", 1)
            wanted["initialkey"] = k + STD_KEY.get(scale, "")
    if "camelot" in fields and cam:
        wanted["initialkey"] = cam
    return wanted


TAG_KEYS = ("genre", "bpm", "initialkey")


def _open_tags(p: Path, python: bool = False):
    """Open a file's tags. Returns (file, mode) where mode is "easy" or "id3" (WAV/AIFF). The file is crates/tags'
    TagFile, or with python=True mutagen's."""
    rs = _rust_tags(p, True, python)
    if rs is False:
        raise ValueError("unsupported file type for tags")
    if rs is not None:
        if not rs.has_tags():
            rs.add_tags()
        return rs, rs.mode
    import mutagen
    from mutagen import id3
    from mutagen.easyid3 import EasyID3
    from mutagen.easymp4 import EasyMP4Tags

    if "initialkey" not in EasyID3.valid_keys:
        EasyID3.RegisterTextKey("initialkey", "TKEY")
        EasyMP4Tags.RegisterFreeformKey("initialkey", "initialkey")
    f = mutagen.File(p, easy=True)
    if f is None:
        raise ValueError("unsupported file type for tags")
    if f.tags is None:
        f.add_tags()
    return f, ("id3" if isinstance(f.tags, id3.ID3) else "easy")


_FRAMES = {"genre": "TCON", "bpm": "TBPM", "initialkey": "TKEY", "artist": "TPE1", "title": "TIT2"}


def _get_tag(f, mode, key):
    if not hasattr(f, "tags"):  # crates/tags' TagFile
        return f.get(key)
    if mode == "id3":
        fr = f.tags.get(_FRAMES[key])
        return str(fr.text[0]) if fr and fr.text else None
    try:
        v = f.tags.get(key)
    except (KeyError, ValueError):
        return None
    return str(v[0]) if v else None


def _set_tag(f, mode, key, value):
    """Set (or with value None, remove) one tag. Raises KeyError if the format has no such field."""
    if not hasattr(f, "tags"):  # crates/tags' TagFile: KeyError/ValueError as mutagen raises them
        f.set(key, value)
        return
    from mutagen import id3

    if mode == "id3":
        f.tags.delall(_FRAMES[key])
        if value is not None:
            f.tags.add(getattr(id3, _FRAMES[key])(encoding=3, text=[value]))
        return
    if value is None:
        if key in f.tags:
            del f.tags[key]
    else:
        f.tags[key] = value


def _backup_originals(con: sqlite3.Connection, p: Path, f, mode) -> None:
    """Remember the file's tags before we first change them, so `untag` can put them back."""
    con.execute("CREATE TABLE IF NOT EXISTS original_tags (path TEXT PRIMARY KEY, genre TEXT, bpm TEXT, "
                "initialkey TEXT, saved_at TEXT)")
    if con.execute("SELECT 1 FROM original_tags WHERE path=?", (str(p),)).fetchone():
        return  # keep the very first backup, never overwrite it with our own values
    con.execute("INSERT INTO original_tags VALUES (?,?,?,?,?)",
                (str(p), *(_get_tag(f, mode, k) for k in TAG_KEYS), time.strftime("%Y-%m-%d %H:%M")))
    con.commit()


def _rekey_cache(old_key: str, p: Path) -> None:
    """Tag edits change a file's size/date; keep its cached analysis (the audio didn't change)."""
    try:
        new_key = analysis._cache_key(p)
        if new_key != old_key:
            _rekey_rows(old_key, new_key)
    except Exception:
        pass


def _rekey_rows(old_key: str, new_key: str) -> None:
    """The cache rows under old_key move to new_key (errors ignored: the analysis runs again then)."""
    try:
        with analysis._db() as c:
            c.execute("UPDATE OR REPLACE emb SET k=? WHERE k=?", (new_key, old_key))
            c.execute("UPDATE OR REPLACE deep SET k=? WHERE k=?", (new_key, old_key))
    except Exception:
        pass


def write_tags(p: Path, row: dict, fields: list[str], con: sqlite3.Connection | None = None,
               genre_held: set[str] | None = None) -> str | None:
    """Write chosen results into the file's own tags (backing up the originals first).
    Returns an error string or None."""
    if genre_held is None and "genre" in fields and row.get("genre"):
        genre_held = held("genre")
    gh = bool(genre_held) and row.get("path") in genre_held
    if not _no(rs := _rs("write_tags", con or db(), str(p), row, fields, gh, analysis.CACHE_VERSION, log, _rekey_rows)):
        return rs
    try:
        old_key = analysis._cache_key(p)
        f, mode = _open_tags(p)
        _backup_originals(con or db(), p, f, mode)
        skipped = []
        for k, v in _wanted(row, fields, genre_held or set()).items():
            try:
                _set_tag(f, mode, k, v)
            except (KeyError, ValueError):
                skipped.append(k)  # e.g. some formats have no standard key field
        f.save()
        _rekey_cache(old_key, p)
        return f"no {', '.join(skipped)} field in this format" if skipped else None
    except Exception as err:
        return str(err)


def under(path: str, folder: str) -> bool:
    """path is the folder or inside it. On Windows "\\" or "/" and any case, as Windows treats them."""
    if isinstance(path, str) and isinstance(folder, str) and not _no(rs := _rs("under", path, folder)):
        return rs
    p, d = os.path.normcase(path), os.path.normcase(folder)
    return p == d or p.startswith(d.rstrip("/" + os.sep) + os.sep)


def _under(path: str, roots: list[str] | None) -> bool:
    if not roots:
        return True
    return any(under(path, r) for r in roots)


def _refresh_stat(con: sqlite3.Connection, path: str) -> None:
    st = Path(path).stat()
    con.execute("UPDATE tracks SET size=?, mtime=? WHERE path=?", (st.st_size, int(st.st_mtime), path))


GENRE_SEP = "; "


def _overlaps(a: str, b: str) -> bool:
    a, b = a.lower(), b.lower()
    return a in b or b in a


def multi_genre(r: dict, ratio: float = 0.7, max_genres: int = 3) -> str | None:
    """Top genre plus runner-ups scoring at least `ratio` of it, joined with "; ".
    A runner-up that overlaps an already chosen name (Trance vs Hard Trance) is skipped,
    so Smartlists can tell them apart."""
    if not r.get("genre"):
        return None
    top = r.get("genre_score") or 0
    chosen = [r["genre"]]
    for g, sc in ((r.get("genre_2"), r.get("genre_2_score")), (r.get("genre_3"), r.get("genre_3_score"))):
        if len(chosen) >= max_genres or not g or sc is None or top <= 0:
            continue
        if sc >= ratio * top and not any(_overlaps(g, c) for c in chosen):
            chosen.append(g)
    return GENRE_SEP.join(chosen)


def tag_from_db(roots: list[str] | None, fields: list[str], min_score: float = 0.0,
                use_my_genre: bool = False, dry_run: bool = False,
                multi: bool = False, multi_ratio: float = 0.7, max_genres: int = 3) -> dict:
    """Write already-scanned results into the files. No re-analysis."""
    con = db()
    if not _no(rs := _rs("tag_from_db", con, list(roots) if roots else None, list(fields), float(min_score),
                         bool(use_my_genre), bool(dry_run), bool(multi), float(multi_ratio), int(max_genres),
                         held("genre") if "genre" in fields else set(), analysis.use_my_genres(),
                         analysis.CACHE_VERSION, log, _rekey_rows)):
        return rs
    roots_abs = [str(Path(os.path.expanduser(r)).resolve()) for r in roots] if roots else None
    rows = [dict(r) for r in con.execute("SELECT * FROM tracks WHERE error IS NULL OR error LIKE 'tags:%' ORDER BY path")]
    rows = [r for r in rows if _under(r["path"], roots_abs)]
    stats = {"written": 0, "unchanged": 0, "skipped_low_score": 0, "skipped_changed_since_scan": 0,
             "missing": 0, "errors": 0}
    examples = []
    genre_held = held("genre") if "genre" in fields else set()
    use_mine = analysis.use_my_genres()
    if genre_held:
        stats["genre_held"] = sum(r["path"] in genre_held for r in rows)  # their genre tag stays as it is
    for r in rows:
        p = Path(r["path"])
        if not p.exists():
            stats["missing"] += 1
            continue
        st = p.stat()
        if (st.st_size, int(st.st_mtime)) != (r["size"], r["mtime"]):
            stats["skipped_changed_since_scan"] += 1  # results may be stale; scan again first
            continue
        mine = r.get("my_genre") if use_mine else (r.get("my_genre") or r.get("trained_genre")) if use_my_genre else None
        if mine:  # your genre (the switch, or --use-my-genre: where one fits); tracks without one keep ours
            r["genre"] = mine
        elif "genre" in fields and (r["genre_score"] or 0) < min_score:
            stats["skipped_low_score"] += 1
            continue
        elif multi:
            if r.get("genre_2") and r.get("genre_2_score") is None:
                stats["single_genre_needs_rescan"] = stats.get("single_genre_needs_rescan", 0) + 1
            r["genre"] = multi_genre(r, multi_ratio, max_genres)
            if r["genre"] and GENRE_SEP in r["genre"]:
                stats["multi_genre_tracks"] = stats.get("multi_genre_tracks", 0) + 1
        wanted = _wanted(r, fields, genre_held)
        if not wanted:
            stats["unchanged"] += 1
            continue
        try:
            f, mode = _open_tags(p)
            current = {k: _get_tag(f, mode, k) for k in wanted}
        except Exception:
            current = {}
        if all(current.get(k) == v for k, v in wanted.items()):
            stats["unchanged"] += 1
            continue
        if len(examples) < 15:
            examples.append({"file": p.name, **{k: f"{current.get(k) or '(empty)'} → {v}" for k, v in wanted.items()}})
        if dry_run:
            stats["written"] += 1
            continue
        err = write_tags(p, r, fields, con, genre_held)
        if err and not err.startswith("no "):
            stats["errors"] += 1
            log(f"  {p.name}: {err}")
            continue
        _refresh_stat(con, r["path"])  # so the next scan doesn't treat the file as changed
        con.commit()
        stats["written"] += 1
        if stats["written"] % 100 == 0:
            log(f"  {stats['written']} files tagged...")
    if dry_run:
        stats["would_write"] = stats.pop("written")
    return {"dry_run": dry_run, "fields": fields, **stats, "examples": examples}


def untag(roots: list[str] | None, dry_run: bool = False) -> dict:
    """Put back the genre/BPM/key tags files had before this tool first changed them."""
    con = db()
    if not _no(rs := _rs("untag", con, list(roots) if roots else None, bool(dry_run), analysis.CACHE_VERSION, log,
                         _rekey_rows)):
        return rs
    con.execute("CREATE TABLE IF NOT EXISTS original_tags (path TEXT PRIMARY KEY, genre TEXT, bpm TEXT, "
                "initialkey TEXT, saved_at TEXT)")
    roots_abs = [str(Path(os.path.expanduser(r)).resolve()) for r in roots] if roots else None
    rows = [dict(r) for r in con.execute("SELECT * FROM original_tags ORDER BY path") if _under(r["path"], roots_abs)]
    done, missing, errors, examples = 0, 0, 0, []
    for r in rows:
        p = Path(r["path"])
        if not p.exists():
            missing += 1
            continue
        if len(examples) < 15:
            examples.append({"file": p.name, "genre": r["genre"] or "(empty)"})
        if dry_run:
            done += 1
            continue
        try:
            old_key = analysis._cache_key(p)
            f, mode = _open_tags(p)
            for k in TAG_KEYS:
                try:
                    _set_tag(f, mode, k, r[k])
                except (KeyError, ValueError):
                    pass
            f.save()
            _rekey_cache(old_key, p)
            con.execute("DELETE FROM original_tags WHERE path=?", (r["path"],))
            if con.execute("SELECT 1 FROM tracks WHERE path=?", (r["path"],)).fetchone():
                _refresh_stat(con, r["path"])
            con.commit()
            done += 1
        except Exception as err:
            errors += 1
            log(f"  {p.name}: {err}")
    return {"dry_run": dry_run, ("would_restore" if dry_run else "restored"): done,
            "missing": missing, "errors": errors, "examples": examples}


# ----------------------------------------------------------------------------
# Scanning
# ----------------------------------------------------------------------------


def ro_uri(db: str | Path) -> str:
    """SQLite's read-only URI for a database file. The path is percent-encoded: a plain "file:<path>?mode=ro" cuts
    the file name at a '#' or '?' in the path (docs/notes/bugs.md)."""
    return f"{Path(db).absolute().as_uri()}?mode=ro"


def nfc(path: str | Path) -> Path:
    """macOS hands out accented file names decomposed (é = e + accent), Traktor stores them
    composed. Use the composed form everywhere so both refer to the same track (the Mac's file
    system opens either spelling). Linux file systems don't: there the composed form is used only
    when a file has that name."""
    if not _no(rs := _rs("nfc", str(path))):
        return Path(rs)
    composed = unicodedata.normalize("NFC", str(path))
    return Path(composed if sys.platform == "darwin" or os.path.exists(composed) else path)


def _drop_decomposed_duplicates(con: sqlite3.Connection) -> None:
    """Rows saved under the decomposed spelling of a path that also exists composed (older scans)."""
    if not _no(n := _rs("drop_decomposed_duplicates", con)):
        if n:
            log(f"Removed {n} duplicate entries (same file, accented name spelled differently)")
        return
    paths = {r[0] for r in con.execute("SELECT path FROM tracks")}
    dupes = [p for p in paths if unicodedata.normalize("NFC", p) != p and unicodedata.normalize("NFC", p) in paths]
    if dupes:
        con.executemany("DELETE FROM tracks WHERE path = ?", [(p,) for p in dupes])
        con.commit()
        log(f"Removed {len(dupes)} duplicate entries (same file, accented name spelled differently)")


def sync_conflict(path: str | Path) -> bool:
    """Syncthing's '<name>.sync-conflict-<date>-<time>-<device>.mp3' copies: the same track twice."""
    if not _no(rs := _rs("sync_conflict", str(path))):
        return rs
    return ".sync-conflict-" in Path(path).name


def _missing_for_good(path: str) -> bool:
    """The file is gone, and not just on a drive that isn't plugged in right now."""
    if not _no(rs := _rs("missing_for_good", str(path), sys.platform)):
        return rs
    if os.path.exists(path):
        return False
    if sys.platform == "win32":  # a drive letter (or network share) that isn't there now: unplugged
        drive = os.path.splitdrive(path)[0]
        return not drive or os.path.isdir(drive + os.sep)
    parts = Path(path).parts
    if len(parts) > 2 and parts[1] == "Volumes":  # macOS: another drive
        return os.path.isdir(os.path.join(*parts[:3]))
    # Linux: /media/<user>/<disk>, /run/media/<user>/<disk>, /mnt/<disk> (an unplugged disk's folder may stay, empty)
    n = {"media": 4, "run": 5, "mnt": 3}.get(parts[1] if len(parts) > 1 else "", 0)
    if n and sys.platform.startswith("linux") and len(parts) > n and (parts[1] != "run" or parts[2] == "media"):
        return os.path.ismount(os.path.join(*parts[:n]))
    return True


def find_audio(roots: list[str]) -> list[Path]:
    if not _no(rs := _rs("find_audio", [str(r) for r in roots], sorted(AUDIO_EXTS))):
        for root in rs[1]:
            log(f"Skipping {root}: not found")
        return [Path(p) for p in rs[0]]
    files = []
    for r in roots:
        root = Path(os.path.expanduser(r)).resolve()
        if root.is_file():
            files.append(nfc(root))
            continue
        if not root.is_dir():
            log(f"Skipping {root}: not found")
            continue
        for dirpath, dirnames, filenames in os.walk(root):
            dirnames[:] = [d for d in dirnames if not d.startswith(".")]
            for name in filenames:
                if name.startswith("._") or name.startswith("."):
                    continue
                if os.path.splitext(name)[1].lower() in AUDIO_EXTS:
                    files.append(nfc(Path(dirpath) / name))
    return sorted(files)


def instruments_text(scores: dict | None) -> str | None:
    """Top 3 instruments plus vocals, as 'synthesizer 0.81; bass 0.55; piano 0.16; vocals 0.43'
    (vocals = share of the track with a voice)."""
    parts = [f"{k} {v:.2f}" for k, v in analysis.top_instruments(scores, n=3).items()]
    if scores and "vocal_share" in scores:
        parts.append(f"vocals {scores['vocal_share']:.2f}")
    return "; ".join(parts) or None


def to_row(p: Path, r: dict | None, err: str | None) -> dict:
    if not _no(rs := _rs("to_row", str(p), r, err, analysis.my_genres_mode() if r else "starter", list(analysis.MOODS),
                         list(analysis.VOICE_FEATURES))):
        return rs
    st = p.stat()
    row = {c: None for c in NAMES}
    row.update(path=str(p), folder=str(p.parent), filename=p.name, size=st.st_size,
               mtime=int(st.st_mtime), scanned_at=time.strftime("%Y-%m-%d %H:%M"), error=err)
    row.update(read_tags(p))
    if r:
        g = r.get("dj_genre") or []
        mine = r.get("my_genre") or []
        dur = r.get("duration", "0:00").split(":")
        row.update(
            type=r.get("type"),
            duration_sec=sum(int(x) * 60 ** i for i, x in enumerate(reversed(dur))),
            bpm=r.get("bpm"), bpm_confidence=r.get("bpm_confidence"),
            key=r.get("key"), camelot=r.get("camelot"), key_strength=r.get("key_strength"),
            cnn_key=r.get("cnn_key"), cnn_camelot=r.get("cnn_camelot"), cnn_confidence=r.get("cnn_confidence"),
            lufs=r["loudness"]["integrated_lufs"], loudness_range=r["loudness"]["loudness_range_lu"],
            genre=g[0]["genre"] if g else None, genre_score=g[0]["score"] if g else None,
            genre_2=g[1]["genre"] if len(g) > 1 else None, genre_3=g[2]["genre"] if len(g) > 2 else None,
            genre_2_score=g[1]["score"] if len(g) > 1 else None, genre_3_score=g[2]["score"] if len(g) > 2 else None,
            color=(r.get("color") or {}).get("color"), color_position=(r.get("color") or {}).get("position"),
            color_confidence=(r.get("color") or {}).get("confidence"),
            **{f"mood_{m}": (r.get("mood") or {}).get(m) for m in analysis.MOODS},
            instruments=instruments_text({**(r.get("instruments") or {}),
                                          **({"vocal_share": r["vocal_share"]} if "vocal_share" in r else {})}),
            approachability=r.get("approachability"),
            styles="; ".join(f'{s["style"]} {s["score"]:.2f}' for s in (r.get("discogs_styles") or [])[:3]),
            trained_genre=mine[0]["genre"] if mine else None,
            trained_genre_confidence=mine[0]["confidence"] if mine else None,
            nearest_genre=(r.get("my_genre_nearest") or {}).get("genre"),
            nearest_genre_confidence=(r.get("my_genre_nearest") or {}).get("confidence"),
        )
        used = {"both": "trained_genre", "mine": "nearest_genre"}.get(analysis.my_genres_mode())
        if used and row[used]:
            row.update(my_genre=row[used], my_genre_confidence=row[f"{used}_confidence"])
        if r.get("styles_error"):
            row["error"] = r["styles_error"]
    return row


def known_all(con: sqlite3.Connection) -> list[str]:
    return [r[0] for r in con.execute("SELECT path FROM tracks")]


def _scan_one(job):
    """Runs in a worker process. job: (path, Traktor's BPM or None)."""
    path, genre_bpm = job
    p = Path(path)
    try:
        return to_row(p, analysis.analyze_file(path, timeline=False, genre_bpm=genre_bpm), None)
    except Exception as err:
        try:
            return to_row(p, None, f"{type(err).__name__}: {err}")
        except Exception:
            return {"path": path, "error": str(err)}


def _worker_init():
    signal.signal(signal.SIGINT, signal.SIG_IGN)  # let the parent handle Ctrl-C
    if hasattr(signal, "SIGBREAK"):  # Windows: a stop from the page is a Ctrl-Break (jobs._interrupt)
        signal.signal(signal.SIGBREAK, signal.SIG_IGN)


# Come from Traktor, not the analysis; hype and the Cross-Key Analysis are judged within the collection,
# recomputed after a scan (kept meanwhile so a stopped scan doesn't leave tracks without them).
KEEP_ON_RESCAN = ("traktor_color", "traktor_bpm", "traktor_camelot", "hype")


def save_row(con: sqlite3.Connection, row: dict) -> None:
    if not _no(_rs("save_row", con, row)):
        return
    old = con.execute(f"SELECT {', '.join(KEEP_ON_RESCAN)} FROM tracks WHERE path=?", (row.get("path"),)).fetchone()
    if old:
        for c in KEEP_ON_RESCAN:
            if row.get(c) is None:
                row[c] = old[c]
    con.execute(
        f"INSERT OR REPLACE INTO tracks ({', '.join(NAMES)}) VALUES ({', '.join('?' * len(NAMES))})",
        [row.get(c) for c in NAMES],
    )
    con.commit()


def _app() -> str:
    from . import library

    return library.app()


def load_traktor_info(nml: str | None = None) -> dict[str, tuple[float | None, str | None]]:
    """{path: (BPM folded into our range, Camelot)} from the DJ app (Traktor or Rekordbox, chosen on the Setup tab),
    or {} without its library."""
    from . import library

    try:
        info = library.track_info(nml)
    except (SystemExit, OSError) as err:
        log(f"({library.app_name()}'s BPM/key not used: {err})")
        return {}
    hand = manual()
    if not _no(rs := _rs("traktor_info", {str(p): v for p, v in info.items()},
                         [(p, f["bpm"]) for p, f in hand.items() if "bpm" in f], analysis.BPM_MIN, analysis.BPM_MAX)):
        return rs
    # a BPM that isn't finite is no BPM (round_bpm raised on one, fold_bpm looped forever on infinity)
    out = {str(nfc(p)): (analysis.round_bpm(analysis.fold_bpm(b)) if b and math.isfinite(b) else None, c)
           for p, (b, c) in info.items()}
    for p, f in hand.items():  # a BPM set by hand wins over Traktor's (whose grid is never written)
        if "bpm" in f:
            out[p] = (float(f["bpm"]), (out.get(p) or (None, None))[1])
    return out


def store_traktor_info(con: sqlite3.Connection, info: dict) -> None:
    """Traktor's BPM/key on every row; tracks Traktor no longer lists (or lists without either) lose theirs,
    so a stale value doesn't keep winning in BPM_SQL / CAMELOT_SQL. Without a Traktor collection ({}),
    nothing changes."""
    if not info:
        return
    if not _no(_rs("store_traktor_info", con, info)):
        apply_manual(con)
        return
    con.executemany("UPDATE tracks SET traktor_bpm=?, traktor_camelot=? WHERE path=?",
                    [(b, c, p) for p, (b, c) in info.items()])
    stale = [p for (p,) in con.execute("SELECT path FROM tracks WHERE traktor_bpm IS NOT NULL "
                                       "OR traktor_camelot IS NOT NULL") if p not in info]
    con.executemany("UPDATE tracks SET traktor_bpm=NULL, traktor_camelot=NULL WHERE path=?", [(p,) for p in stale])
    con.commit()
    apply_manual(con)


def _scan_step(con, row: dict, tk_info: dict, tag_fields, genre_held: list, done: int, total: int, t0: float) -> bool:
    """One result of the scan: Traktor's BPM/key on it, its tags written (tag_fields), saved, its progress line.
    genre_held: [the held genres] once read (once per scan, not per file). Returns whether it counts as an error."""
    if row.get("path") in tk_info:  # before write_tags: BPM/key tags use Traktor's values
        row["traktor_bpm"], row["traktor_camelot"] = tk_info[row["path"]]
    if tag_fields and not row.get("error") and row.get("genre"):
        if not genre_held:
            genre_held.append(held("genre") if "genre" in tag_fields else set())
        terr = write_tags(Path(row["path"]), row, tag_fields, con, genre_held[0])
        if terr:
            row["error"] = f"tags: {terr}"
        st = Path(row["path"]).stat()  # tag writes change size/mtime; record the new ones
        row["size"], row["mtime"] = st.st_size, int(st.st_mtime)
    save_row(con, row)
    rate = done / max(time.time() - t0, 1e-6)
    eta = (total - done) / rate if rate else 0
    name = Path(row["path"]).name
    genres = multi_genre(row) if row.get("genre") else None  # what `tag --multi` would write
    colour = row.get("color") or "-"
    if row.get("color_confidence") is not None:
        colour += f' ({row["color_confidence"]:.2f})'
    info = (f'{row.get("bpm") or "-":>6} {row.get("cnn_camelot") or row.get("camelot") or "-":>3}  {colour:14s} '
            f'{genres or row.get("error") or ""}')
    log(f"[{done}/{total}  ~{analysis.fmt_time(eta)} left] {name[:44]:44s} {info[:80]}")
    return bool(row.get("error") and not str(row["error"]).startswith("tags:"))


class _ScanHooks:
    """What Rust's scan (docs/RUST.md stage 13-4) asks Python for: the worker pool, the DJ app's tracks, the cache
    pruning, hype, the CSV, and a result that can't cross into Rust (its loop body here: _scan_step)."""

    def __init__(self, con, nml, tag_fields, csv_out):
        self.con, self.nml, self.tag_fields, self.csv_out = con, nml, tag_fields, csv_out
        self.tk_info, self.genre_held, self.pool = {}, [], None
        self.log = log

    def dj_tracks(self):
        from . import library

        apps, files, missing = library.all_collection_tracks(self.nml)
        return list(apps), [str(f) for f in files], missing

    def recording_dirs(self):
        from . import traktor

        return [str(d) for d in traktor.recording_dirs(self.nml)]

    def traktor_info(self):
        self.tk_info = load_traktor_info(self.nml)
        return self.tk_info

    def store_py(self):
        store_traktor_info(self.con, self.tk_info)

    def prune(self):
        return analysis.prune_cache(_missing_for_good, sync_conflict)  # before the workers start writing to the cache

    def start(self, jobs, workers):
        jobs = [tuple(j) for j in jobs]
        if workers == 1:
            return map(_scan_one, jobs)
        import multiprocessing as mp

        self.pool = mp.get_context("spawn").Pool(workers, initializer=_worker_init)
        return self.pool.imap_unordered(_scan_one, jobs, chunksize=1)

    def step(self, row, done, total, t0):
        return _scan_step(self.con, row, self.tk_info, self.tag_fields, self.genre_held, done, total, t0)

    def stop(self):
        if self.pool:
            self.pool.terminate()
            self.pool = None

    def close(self):
        if self.pool:
            self.pool.close()
            self.pool.join()
            self.pool = None

    def held_genre(self):
        if not self.genre_held:
            self.genre_held.append(held("genre"))
        return self.genre_held[0]

    def write_tags_py(self, row, fields):
        return write_tags(Path(row["path"]), row, fields, self.con, self.held_genre() if "genre" in fields else set())

    def stat_py(self, path):
        st = Path(path).stat()
        return st.st_size, int(st.st_mtime)

    def multi_genre_py(self, row):
        return multi_genre(row)

    def hype(self):
        from . import hype

        try:
            hype.compute(self.con)
        except SystemExit as err:
            log(f"(hype not scored: {err})")

    def export_csv(self):
        if self.csv_out:
            export_csv(self.csv_out)

    def summary_py(self):
        from .traktor import python_only

        with python_only():
            return summary(self.con)

    def apply_manual_py(self):
        from .traktor import python_only

        with python_only():
            apply_manual(self.con)


def _score_hype(con, analysed: bool) -> None:
    """Hype ranks within the collection, so new and changed tracks move everyone's: re-scored after analysing
    anything, and whenever no track has hype yet (a first scan used to leave it to `hype`, so the column stayed
    empty, also on every later scan with nothing new)."""
    if not analysed and con.execute("SELECT 1 FROM tracks WHERE hype IS NOT NULL LIMIT 1").fetchone():
        return
    from . import hype

    try:
        hype.compute(con)
    except SystemExit as err:
        log(f"(hype not scored: {err})")


def scan(roots: list[str], workers: int | None = None, rescan: bool = False,
         tag_fields: list[str] | None = None, csv_out: Path | None = DEFAULT_CSV,
         traktor_nml: str | None = None, use_traktor: bool = False,
         exclude: list[str] | None = None, include_recordings: bool = False) -> dict:
    if not analysis.models_present():
        raise SystemExit("Style models missing. Run `uv run dj-track-analyzer setup` first.")
    analysis.warn_if_maest_missing()
    con = db()
    hooks = _ScanHooks(con, traktor_nml, tag_fields, csv_out)
    if not _no(rs := _rs("scan", con, hooks, [str(r) for r in roots], workers, rescan, list(tag_fields or []), use_traktor,
                         list(exclude or []), include_recordings, sorted(AUDIO_EXTS), str(NATIVE_DB),
                         list(analysis.COLOR_NAMES), sys.platform, os.cpu_count(), analysis.CACHE_VERSION, log,
                         _rekey_rows)):
        return rs
    _drop_decomposed_duplicates(con)
    files = find_audio(roots) if roots else []
    if use_traktor:
        from . import library

        apps, tk_files, tk_missing = library.all_collection_tracks(traktor_nml)
        log(f"DJ apps ({'; '.join(apps)}): {len(tk_files)} tracks found on disk"
            + (f", {tk_missing} listed but missing (moved or on a disconnected drive)" if tk_missing else ""))
        files = sorted(set(files) | set(tk_files))
    conflicts = [f for f in files if sync_conflict(f)]
    if conflicts:
        files = [f for f in files if not sync_conflict(f)]
        log(f"Skipping {len(conflicts)} Syncthing conflict copies (*.sync-conflict-*): the same tracks twice")
    old = [p for p in known_all(con) if sync_conflict(p)]
    if old:
        con.executemany("DELETE FROM tracks WHERE path = ?", [(x,) for x in old])
        con.commit()
        log(f"Removed {len(old)} earlier results for Syncthing conflict copies")
    # Leave out Traktor's own mix recordings, and any folders the user excluded.
    skip_dirs = [str(Path(os.path.expanduser(d)).resolve()) for d in (exclude or [])]
    if not include_recordings:  # Traktor's recordings/loops, whichever app is chosen: the scan reads every app
        from . import traktor

        skip_dirs += traktor.recording_dirs(traktor_nml)
    if skip_dirs:
        before = len(files)
        files = [f for f in files if not any(under(str(f), d) for d in skip_dirs)]
        if before - len(files):
            log(f"Skipping {before - len(files)} files in excluded folders (recordings, samples, --exclude): "
                + ", ".join(skip_dirs))
        # and drop results for those folders from earlier scans, so they don't show up in searches
        old = [p for p in known_all(con) if any(under(p, d) and p != d for d in skip_dirs)]
        if old:
            con.executemany("DELETE FROM tracks WHERE path = ?", [(x,) for x in old])
            con.commit()
            log(f"Removed {len(old)} earlier results from excluded folders")
    # Files that failed last time are retried; everything else is skipped unless it changed.
    known = {r["path"]: (r["size"], r["mtime"]) for r in con.execute(
        "SELECT path, size, mtime FROM tracks WHERE error IS NULL OR error LIKE 'tags:%'")}
    todo = []
    for f in files:
        try:
            st = f.stat()
        except OSError:
            continue
        if rescan or known.get(str(f)) != (st.st_size, int(st.st_mtime)):
            todo.append(str(f))
    # Forget files that were deleted or moved out of the scanned folders.
    roots_abs = [str(Path(os.path.expanduser(r)).resolve()) for r in roots]
    present = {str(f) for f in files}
    gone = [path for path in known_all(con) if any(under(path, r) for r in roots_abs) and path not in present]
    # tracks scanned before that no longer exist anywhere (a drive that isn't plugged in doesn't count)
    gone += [path for path in known_all(con) if path not in present and path not in gone and _missing_for_good(path)]
    if gone:
        con.executemany("DELETE FROM tracks WHERE path = ?", [(g,) for g in gone])
        con.commit()
        log(f"Removed {len(gone)} entries for files that no longer exist")
    log(f"{len(files)} audio files found, {len(files) - len(todo)} already scanned, {len(todo)} to analyze")
    tk_info = load_traktor_info(traktor_nml)
    store_traktor_info(con, tk_info)
    pruned = analysis.prune_cache(_missing_for_good, sync_conflict)  # before the workers start writing to the cache
    if pruned:
        log(f"Dropped {pruned} cache entries nothing can use any more (old versions, gone files, replaced keys)")
    if not todo:
        _score_hype(con, analysed=False)
        if csv_out:
            export_csv(csv_out)
        return summary(con)

    if workers is None:
        workers = max(1, min(5, (os.cpu_count() or 4) // 2))  # e.g. 5 on a 10-core M1 Pro
    workers = max(1, min(workers, len(todo)))
    log(f"Using {workers} worker{'s' if workers > 1 else ''}. Ctrl-C stops safely; run the same command to resume.\n")

    jobs = [(p, (tk_info.get(p) or (None, None))[0]) for p in todo]  # genres judged by Traktor's BPM if it has one
    t0, done, errors = time.time(), 0, 0
    hooks.tk_info = tk_info
    pool = None
    try:
        if workers == 1:
            results = map(_scan_one, jobs)
        else:
            import multiprocessing as mp

            pool = mp.get_context("spawn").Pool(workers, initializer=_worker_init)
            results = pool.imap_unordered(_scan_one, jobs, chunksize=1)
        for row in results:
            done += 1
            errors += hooks.step(row, done, len(todo), t0)
    except KeyboardInterrupt:
        log(f"\nStopped. {done} tracks saved; run the same command to continue.")
        if pool:
            pool.terminate()
            pool = None
    finally:
        if pool:
            pool.close()
            pool.join()

    _score_hype(con, analysed=bool(done))
    apply_manual(con)  # rescanned tracks got the analysis' genre again
    if csv_out:
        export_csv(csv_out)
    out = summary(con)
    out["this_run"] = {"analyzed": done, "errors": errors, "minutes": round((time.time() - t0) / 60, 1)}
    return out


# ----------------------------------------------------------------------------
# Export, stats, search
# ----------------------------------------------------------------------------


def regenre(csv_out: Path | None = DEFAULT_CSV) -> dict:
    """Genres of every scanned track again from the cached style scores and the current dj_genres.json,
    judged by the BPM you mix with (as `scan` does). Seconds, no audio decoding. Files and Traktor
    only change when you run `tag` / `traktor` afterwards."""
    from collections import Counter

    con = db()
    if not _no(rs := _rs("regenre", con, _GenreHooks(con, csv_out), BPM_SQL)):
        return rs
    rows = con.execute(f"SELECT path, genre, {BPM_SQL} AS b FROM tracks WHERE type='track' "
                       "AND (error IS NULL OR error LIKE 'tags:%')").fetchall()
    changed, missing = Counter(), 0
    for r in rows:
        p = Path(r["path"])
        hit = analysis.cache_get(p) if p.exists() else None
        if not hit:
            missing += 1
            continue
        m = analysis.maest_cached(p)
        g = analysis.dj_genre(analysis.label_scores(hit[2], m[0] if m else None), r["b"])
        new = g[0]["genre"] if g else None
        if new != r["genre"]:
            changed[f"{r['genre']} → {new}"] += 1
        con.execute("UPDATE tracks SET genre=?, genre_score=?, genre_2=?, genre_3=?, genre_2_score=?, genre_3_score=? "
                    "WHERE path=?", (new, g[0]["score"] if g else None, g[1]["genre"] if len(g) > 1 else None,
                                     g[2]["genre"] if len(g) > 2 else None, g[1]["score"] if len(g) > 1 else None,
                                     g[2]["score"] if len(g) > 2 else None, r["path"]))
    con.commit()
    refresh_my_genres(con)  # also puts hand-set genres back
    if csv_out:
        export_csv(csv_out)
    return {"tracks": len(rows) - missing, "not_in_cache": missing, "top_genre_changed": sum(changed.values()),
            "changes": dict(changed.most_common())}


class _GenreHooks:
    """regenre's Python parts for Rust (docs/RUST.md stage 13-4): a track's genres from its cache, the own genres."""

    def __init__(self, con, csv_out):
        self.con, self.csv_out = con, csv_out

    def genres(self, path, bpm):
        p = Path(path)
        hit = analysis.cache_get(p) if p.exists() else None
        if not hit:
            return None
        m = analysis.maest_cached(p)
        return [(g["genre"], g["score"]) for g in analysis.dj_genre(analysis.label_scores(hit[2], m[0] if m else None), bpm)]

    def refresh(self):
        refresh_my_genres(self.con)  # also puts hand-set genres back

    def export_csv(self):
        if self.csv_out:
            export_csv(self.csv_out)


def refresh_my_genres(con, predict: bool = True) -> dict:
    """Your trained and nearest genre for every scanned track again from its cached sound (`predict`: after
    training; False: only the switch changed), then my_genre per the switch (starter: nothing; both: the trained
    genre; mine: the nearest). Hand-set genres are put back afterwards (apply_manual). Seconds: no audio is decoded.
    Works on the database `con` (a tempo view's too, with that view's cache active)."""
    import numpy as np

    rows = None  # the predictions: (trained, confidence, nearest, confidence, path); None without a model or cache
    if predict:
        paths, X = [], []
        for (p,) in con.execute("SELECT path FROM tracks WHERE type='track' AND (error IS NULL OR error LIKE 'tags:%')").fetchall():
            hit = analysis.cache_get(Path(p)) if Path(p).exists() else None
            if hit is not None:
                paths.append(p)
                X.append(hit[1])
        if analysis.my_genre_model() is not None and X:
            X = np.vstack(X)
            fits = analysis.predict_my_genres(X, top=1)
            near = analysis.predict_my_genres(X, top=1, nearest=True)
            first = lambda m, k: m[0][k] if m else None
            rows = [(first(f, "genre"), first(f, "confidence"), first(n, "genre"), first(n, "confidence"), p)
                    for p, f, n in zip(paths, fits, near)]
    mode = analysis.my_genres_mode()
    if _no(_rs("refresh_my_genres", con, predict, rows, mode)):
        if predict:
            con.execute("UPDATE tracks SET trained_genre=NULL, trained_genre_confidence=NULL, "
                        "nearest_genre=NULL, nearest_genre_confidence=NULL")
            if rows:
                con.executemany("UPDATE tracks SET trained_genre=?, trained_genre_confidence=?, nearest_genre=?, "
                                "nearest_genre_confidence=? WHERE path=?", rows)
        if mode == "starter":
            con.execute("UPDATE tracks SET my_genre=NULL, my_genre_confidence=NULL")
        else:
            col = "trained_genre" if mode == "both" else "nearest_genre"
            con.execute(f"UPDATE tracks SET my_genre={col}, my_genre_confidence={col}_confidence")
        con.commit()
    apply_manual(con)
    n = con.execute("SELECT COUNT(*) FROM tracks WHERE trained_genre IS NOT NULL").fetchone()[0]
    return {"tracks_with_your_genre": n, "mode": mode, "in_use": mode != "starter"}


def my_genres_preview(con, mode: str = "both", limit: int = 500) -> dict:
    """What the genre switch set to `mode` ("both" or "mine") would show: tracks whose genre would differ from the
    built-in one (hand-set genres stay as they are, so they're left out). Rows carry `would_be` + `confidence`."""
    col = "trained_genre" if mode == "both" else "nearest_genre"
    hand = {p for p, f in manual().items() if "genre" in f} if _is_native(con) else set()
    if not _no(rs := _rs("my_genres_preview", con, mode, limit, hand)):
        return rs
    rows = [dict(r) for r in con.execute(
        f"SELECT path, artist, title, filename, genre, {col} AS would_be, {col}_confidence AS confidence "
        f"FROM tracks WHERE {col} IS NOT NULL ORDER BY {col}, {col}_confidence DESC")]
    changes = [r for r in rows if r["path"] not in hand and r["would_be"] != r["genre"]]
    by = {}
    for r in changes:
        by[r["would_be"]] = by.get(r["would_be"], 0) + 1
    return {"mode": mode, "changes": len(changes), "same": len(rows) - len(changes), "by_genre": by,
            "tracks": changes[:limit]}


BPM_COLUMNS = {"bpm", "traktor_bpm", "source_bpm"}


def csv_value(col: str, v):
    """BPMs as whole numbers (SQLite's REAL columns would print 126.0)."""
    return analysis.round_bpm(v) if col in BPM_COLUMNS and v is not None else v


def export_csv(path: Path) -> Path:
    path = Path(os.path.expanduser(str(path)))
    con = db()
    if not _no(text := _rs("export_csv_text", con)):
        path.parent.mkdir(parents=True, exist_ok=True)
        with open(path, "w", newline="", encoding="utf-8") as f:
            f.write(text)
        log(f"Spreadsheet: {path}")
        return path
    rows = con.execute("SELECT * FROM tracks ORDER BY folder, filename").fetchall()
    cols = [c for c in NAMES if c not in ("size", "mtime")]
    gi = cols.index("genre")
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(cols[:gi] + ["genres_multi"] + cols[gi:])  # what `tag --multi` would write
        for r in rows:
            vals = [csv_value(c, r[c]) for c in cols]
            w.writerow(vals[:gi] + [multi_genre(dict(r))] + vals[gi:])
    log(f"Spreadsheet: {path}")
    return path


def _bpm_bins(rows) -> dict:
    """5-BPM bins from the lowest to the highest, empty ones as 0, so the chart's axis has no silent gaps."""
    n = {r["b"]: r["n"] for r in rows}
    return {f"{b}-{b + 4}": n.get(b, 0) for b in range(min(n), max(n) + 1, 5)} if n else {}


def summary(con: sqlite3.Connection | None = None) -> dict:
    con = con or db()
    if not _no(rs := _rs("summary", con, list(analysis.COLOR_NAMES))):
        return rs
    total = con.execute("SELECT COUNT(*) FROM tracks").fetchone()[0]
    errors = con.execute("SELECT COUNT(*) FROM tracks WHERE error IS NOT NULL AND error NOT LIKE 'tags:%'").fetchone()[0]
    genres = con.execute(
        f"SELECT genre, COUNT(*) n, CAST(ROUND(AVG({BPM_SQL})) AS INTEGER) avg_bpm FROM tracks WHERE genre IS NOT NULL "
        "GROUP BY genre ORDER BY n DESC").fetchall()
    keys = con.execute(
        f"SELECT {CAMELOT_SQL} camelot, COUNT(*) n FROM tracks WHERE {CAMELOT_SQL} IS NOT NULL "
        "GROUP BY 1 ORDER BY n DESC LIMIT 8").fetchall()
    bpm = con.execute(
        f"SELECT CAST(ROUND({BPM_SQL})/5 AS INT)*5 b, COUNT(*) n FROM tracks WHERE {BPM_SQL} > 0 "
        "GROUP BY b ORDER BY b").fetchall()  # whole BPMs, as the Tracks tab's BPM filter compares them
    last = con.execute("SELECT MAX(scanned_at) FROM tracks").fetchone()[0]
    cols = con.execute(
        "SELECT COALESCE(traktor_color, color) c, COUNT(*) n FROM tracks WHERE COALESCE(traktor_color, color) "
        "IS NOT NULL GROUP BY c").fetchall()
    order = {n: i for i, n in enumerate(analysis.COLOR_NAMES)}
    return {
        "tracks": total, "errors": errors, "last_scan": last,
        "genres": {r["genre"]: {"tracks": r["n"], "avg_bpm": r["avg_bpm"]} for r in genres},
        "top_camelot_keys": {r["camelot"]: r["n"] for r in keys},
        "bpm_histogram": _bpm_bins(bpm),
        "colours": {r["c"]: r["n"] for r in sorted(cols, key=lambda r: order.get(r["c"], 99))},
    }


def camelot_neighbors(code: str) -> list[str]:
    """Harmonic mixing matches: same key, ±1 on the wheel, relative major/minor."""
    if isinstance(code, str) and not _no(rs := _rs("camelot_neighbors", code)):
        return rs
    code = code.strip().upper()
    num, letter = int(code[:-1]), code[-1]
    other = "B" if letter == "A" else "A"
    wrap = lambda n: (n - 1) % 12 + 1  # noqa: E731
    return [f"{num}{letter}", f"{wrap(num - 1)}{letter}", f"{wrap(num + 1)}{letter}", f"{num}{other}"]


SHOW = ["artist", "title", "filename", "bpm", "camelot", "key", "genre", "genre_2", "my_genre",
        "traktor_color", "color", "lufs", "duration_sec", "path"]
# bpm/camelot are shown as the user mixes with them (Traktor's where it has them)
SHOW_SQL = [f"CAST(ROUND({BPM_SQL}) AS INTEGER) AS bpm" if c == "bpm" else f"{CAMELOT_SQL} AS camelot" if c == "camelot"
            else "COALESCE(cnn_key, key) AS key" if c == "key" else c for c in SHOW]
# Traktor colour number for ordering: the user's own colour first, else the predicted position
COLOR_ORDER_SQL = ("COALESCE(CASE traktor_color " + " ".join(f"WHEN '{n}' THEN {i}" for i, n in
                   enumerate(analysis.COLOR_NAMES, 1)) + " END, color_position)")


def search(genre: str | None = None, bpm_min: float | None = None, bpm_max: float | None = None,
           camelot: str | None = None, harmonic: bool = False, text: str | None = None,
           track_type: str | None = "track", limit: int = 50, order: str = "bpm",
           color: str | None = None, exact_genre: str | None = None) -> dict:
    """genre: text anywhere in the genres, styles or genre tag ("trance" finds Hard Trance too).
    exact_genre: one of the track's genres is exactly this (as the genre Smartlists match)."""
    con = db()
    if not _no(rs := _rs("search", con, list(analysis.COLOR_NAMES), genre, bpm_min, bpm_max, camelot, harmonic, text,
                         track_type, limit, order, color, exact_genre)):
        return rs
    where, args = ["error IS NULL OR error LIKE 'tags:%'"], []
    if exact_genre:
        where.append("LOWER(?) IN (LOWER(genre), LOWER(genre_2), LOWER(my_genre))")
        args.append(exact_genre)
    if genre:
        where.append("(genre LIKE ? OR genre_2 LIKE ? OR my_genre LIKE ? OR styles LIKE ? OR tag_genre LIKE ?)")
        args += [f"%{genre}%"] * 5
    if bpm_min is not None:
        where.append(f"{BPM_SQL} >= ?"); args.append(bpm_min)
    if bpm_max is not None:
        where.append(f"{BPM_SQL} <= ?"); args.append(bpm_max)
    if camelot:
        keys = camelot_neighbors(camelot) if harmonic else [camelot.strip().upper()]
        where.append(f"{CAMELOT_SQL} IN ({','.join('?' * len(keys))})"); args += keys
    if text:
        where.append("(artist LIKE ? OR title LIKE ? OR filename LIKE ? OR folder LIKE ? OR album LIKE ?)")
        args += [f"%{text}%"] * 5
    if track_type:
        where.append("type = ?"); args.append(track_type)
    if color:  # the user's own Traktor colour when set, otherwise the predicted one
        where.append("LOWER(COALESCE(traktor_color, color)) = LOWER(?)"); args.append(color.strip())
    order_sql = {"bpm": BPM_SQL, "genre": f"genre, {BPM_SQL}", "key": f"{CAMELOT_SQL}, {BPM_SQL}",
                 "loudness": "lufs DESC", "artist": "artist, title", "recent": "scanned_at DESC",
                 "color": f"{COLOR_ORDER_SQL} IS NULL, {COLOR_ORDER_SQL}, {BPM_SQL}"}.get(order, BPM_SQL)
    sql = f"SELECT {', '.join(SHOW_SQL)} FROM tracks WHERE ({') AND ('.join(where)}) ORDER BY {order_sql}"
    count = con.execute(f"SELECT COUNT(*) FROM ({sql})", args).fetchone()[0]
    rows = con.execute(sql + " LIMIT ?", args + [limit]).fetchall()
    return {"matches": count, "showing": len(rows), "tracks": [{k: r[k] for k in SHOW if r[k] is not None} for r in rows]}


def find_one(query: str):
    con = db()
    q = os.path.expanduser(query)
    r = con.execute("SELECT * FROM tracks WHERE path = ?", (q,)).fetchone()
    if r:
        return r
    like = f"%{query}%"
    return con.execute(
        "SELECT * FROM tracks WHERE title LIKE ? OR filename LIKE ? OR (artist || ' - ' || title) LIKE ? "
        "ORDER BY LENGTH(filename) LIMIT 1", (like, like, like)).fetchone()


def mix_suggestions(query: str, bpm_tolerance_pct: float = 4.0, same_genre: bool = True, limit: int = 20) -> dict:
    if isinstance(query, str) and isinstance(limit, int) and not _no(
            rs := _rs("mix_suggestions", db(), query, bpm_tolerance_pct, bool(same_genre), limit, list(analysis.COLOR_NAMES))):
        return rs
    seed = find_one(query)
    if not seed:
        raise ValueError(f"No scanned track matches '{query}'. Use search_collection to find it first.")
    seed_bpm, seed_cam = mix_bpm(seed), mix_camelot(seed)
    if seed_bpm is None or seed_cam is None:
        raise ValueError(f"{seed['filename']} has no BPM/key (maybe a mix or a failed analysis).")
    tol = seed_bpm * bpm_tolerance_pct / 100
    res = search(
        exact_genre=(seed["my_genre"] or seed["genre"]) if same_genre else None,
        bpm_min=seed_bpm - tol, bpm_max=seed_bpm + tol,
        camelot=seed_cam, harmonic=True, limit=limit + 1,
    )
    before = len(res["tracks"])
    res["tracks"] = [t for t in res["tracks"] if t["path"] != seed["path"]][:limit]
    if len(res["tracks"]) < before:
        res["matches"] -= 1
    res["showing"] = len(res["tracks"])
    # our key as search shows it (was Essentia's, docs/notes/bugs.md)
    res["seed"] = {k: v for k in SHOW if (v := our_key(seed) if k == "key" else seed[k]) is not None}
    res["seed"].update(bpm=analysis.round_bpm(seed_bpm), camelot=seed_cam)
    res["rule"] = (f"BPM within ±{bpm_tolerance_pct:g}%, Camelot {', '.join(camelot_neighbors(seed_cam))}"
                   + (f", genre {seed['my_genre'] or seed['genre']}" if same_genre else ""))
    return res


def main_scan(args) -> None:
    fields = [f.strip().lower() for f in args.write_tags.split(",")] if args.write_tags else None
    if fields and not _no(rs := _rs("scan_fields", args.write_tags)):
        fields = rs
    elif fields:
        # in the order typed (a set's order changed from run to run)
        bad = [f for f in dict.fromkeys(fields) if f not in {"genre", "bpm", "key", "camelot"}]
        if bad:
            raise SystemExit(f"--write-tags accepts genre,bpm,key,camelot (got {', '.join(bad)})")
        if "key" in fields and "camelot" in fields:
            raise SystemExit("Pick either key or camelot for the key tag, not both.")
    use_traktor = args.traktor
    if not args.folders and not use_traktor:
        raise SystemExit("Tell scan what to analyze: one or more folders, and/or --traktor for every track "
                         "in your Traktor collection.\n  uv run dj-track-analyzer scan ~/Music/Collection\n"
                         "  uv run dj-track-analyzer scan --traktor")
    out = scan(args.folders, workers=args.workers, rescan=args.rescan, tag_fields=fields,
               csv_out=Path(args.csv) if args.csv else DEFAULT_CSV,
               traktor_nml=args.nml, use_traktor=use_traktor,
               exclude=args.exclude, include_recordings=args.include_recordings)
    print(json.dumps(out, indent=2, ensure_ascii=False))

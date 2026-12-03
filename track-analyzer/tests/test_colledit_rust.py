"""Stage 13-3: the rest of collection.py in Rust (crates/library colledit.rs) against the Python code
(traktor.python_only()) on the made-up library: tag writing and untag give the same files and collection.db, and
holds, hand values, feedback, guesses, summary, search and mix suggestions answer the same. dsp/check_colledit.py
runs the same on copies of the real data. Also the bugs fixed in 13-3 (docs/notes/bugs.md), on both sides."""
from __future__ import annotations

import contextlib
import re
import shutil
import sqlite3
from pathlib import Path

import pytest

from dj_track_analyzer import analysis, collection, traktor

needs_rust = pytest.mark.skipif(analysis._rust("collection_tag_from_db") is None, reason="module built before 13-3")
SIDES = [False, True]


def _mask(x):
    if isinstance(x, str):
        return re.sub(r"\d{4}-\d\d-\d\d \d\d:\d\d(:\d\d)?", "<t>", x)
    if isinstance(x, dict):
        return {k: _mask(v) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return [_mask(v) for v in x]
    return sorted(x) if isinstance(x, set) else x


def _dump(db) -> list:
    con = sqlite3.connect(db)
    out = []
    for (t,) in con.execute("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name"):
        cols = [d[0] for d in con.execute(f"SELECT * FROM {t} LIMIT 0").description]
        keep = [c for c in cols if c not in ("mtime", "scanned_at")]
        out.append((t, sorted(_mask(list(r)) for r in con.execute(f"SELECT {', '.join(keep)} FROM {t}"))))
    con.close()
    return out


@needs_rust
def test_writes_same_both_sides(library, fake_analysis, monkeypatch, tmp_path):
    music = library["music"]
    collection.scan([str(music)], workers=1, csv_out=None)
    base_db, base_music = tmp_path / "base.db", tmp_path / "base-music"
    shutil.copy2(collection.DB, base_db)
    shutil.copytree(music, base_music)
    outs = []
    for py in SIDES:
        shutil.rmtree(music)
        shutil.copytree(base_music, music)
        db = tmp_path / f"{py}.db"
        shutil.copy2(base_db, db)
        monkeypatch.setattr(collection, "DB", db)
        monkeypatch.setattr(collection, "NATIVE_DB", db)
        monkeypatch.setattr(collection, "_rekey_rows", lambda a, b: None)
        with sqlite3.connect(db) as c:
            paths = [r[0] for r in c.execute("SELECT path FROM tracks WHERE error IS NULL ORDER BY path")]
        res = []
        with traktor.python_only() if py else contextlib.nullcontext():
            res.append(collection.summary())
            res.append(collection.search(genre="", order="color"))
            res.append(collection.hold_matching("genre", Path(paths[0]).name))  # "\\" on Windows
            res.append(collection.holds_list())
            collection.set_manual(paths[1], "hype", "9")
            collection.set_manual(paths[1], "genre", "Mine")
            res.append(collection.manual())
            collection.log_feedback("grid_ignore", [(paths[2], {"bpm": 128.0, "é": True})])
            res.append(collection.feedback_counts())
            collection.add_guesses({paths[0]: 2, paths[1]: 3})
            res.append(collection.unchecked_guesses({paths[0]: 2, paths[1]: 4}))
            res.append(collection.accept_guesses([paths[0]]))
            res.append(collection.tag_from_db([str(music)], ["genre", "bpm", "key"], dry_run=True))
            res.append(collection.tag_from_db([str(music)], ["genre", "bpm", "key"]))
            res.append(collection.tag_from_db([str(music)], ["camelot"], multi=True))
            for p in paths:
                try:
                    res.append(collection.mix_suggestions(p))
                except ValueError as e:  # the fake analysis gives some no BPM
                    res.append(str(e))
            res.append(collection.untag([str(music)]))
        files = [p.read_bytes() for p in sorted(music.rglob("*")) if p.is_file()]
        outs.append((_mask(res), _dump(db), files))
    assert outs[0][0] == outs[1][0]
    assert outs[0][1] == outs[1][1]
    assert outs[0][2] == outs[1][2]
    assert outs[0][0][9]["written"] > 0


@pytest.mark.parametrize("py", SIDES)
def test_fixed_bugs(py, library, fake_analysis, monkeypatch, tmp_path):
    with traktor.python_only() if py else contextlib.nullcontext():
        # "8C" isn't a Camelot code (was C major)
        assert collection.camelot_to_key("8C") is None and collection.camelot_to_key("8b") == "C"
        # a key without its scale gives no key tag (was a ValueError)
        assert collection._wanted({"cnn_key": "A", "bpm": 127.5}, ["key", "bpm"], set()) == {"bpm": "128"}
        # a hand value for a track not scanned: a ValueError that says so (was a TypeError)
        monkeypatch.setattr(collection, "DB", tmp_path / "c.db")
        monkeypatch.setattr(collection, "NATIVE_DB", tmp_path / "c.db")
        collection.db().close()
        with pytest.raises(ValueError, match="not in the collection"):
            collection.set_manual("/no/such.mp3", "hype", "5")

"""collection.ro_uri: a library under a path with '#' or '?' opens read-only (a plain "file:<path>?mode=ro" cut the
name there and found no tracks; docs/notes/bugs.md), in mixreport._library_keys and tracklist._library, Rust and
Python alike."""
import sqlite3
import sys
from pathlib import Path

import pytest

from dj_track_analyzer import collection, mixreport, tracklist


@pytest.mark.parametrize("python", [True, False])
def test_library_under_odd_path(tmp_path, monkeypatch, python):
    odd = "a#b c%20d" if sys.platform == "win32" else "a#b?c%20d"  # Windows refuses '?' in a name
    db = tmp_path / odd / "collection.db"
    db.parent.mkdir()
    moods = ", ".join(f"mood_{m} REAL" for m in tracklist.analysis.MOODS)
    with sqlite3.connect(db) as con:
        con.execute(f"CREATE TABLE tracks (path TEXT, traktor_camelot TEXT, cnn_camelot TEXT, artist TEXT, title TEXT, "
                    f"genre TEXT, {moods})")
        con.execute("INSERT INTO tracks (path, traktor_camelot, cnn_camelot, artist, title, genre) "
                    "VALUES (?, '8A', '9A', 'Ar', 'Ti', 'Techno')", (str(Path("/m/x.mp3")),))  # str(Path): "\\m\\x.mp3" on Windows
    monkeypatch.setattr(collection, "NATIVE_DB", db)
    assert mixreport._library_keys({"/m/x.mp3", "/m/none.mp3"}, python) == {"/m/x.mp3": ("8A", "9A", "Ar", "Ti")}
    assert tracklist._library(["/m/x.mp3"], db, python)["/m/x.mp3"]["genre"] == "Techno"
    enc = "a%23b%20c%2520d" if sys.platform == "win32" else "a%23b%3Fc%2520d"
    assert collection.ro_uri(db).endswith(f"/{enc}/collection.db?mode=ro")

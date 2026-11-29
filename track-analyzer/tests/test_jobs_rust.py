"""Stage 13-5: jobs.py's pure parts in Rust (crates/library jobs.rs) against the Python code, and the bugs fixed
on both sides on the way (docs/notes/bugs.md)."""
from __future__ import annotations

import contextlib
import sqlite3
import sys

import pytest

from dj_track_analyzer import jobs, sync, traktor

needs_rust = pytest.mark.skipif(jobs._rs("command_line", ["x"], None, None) is traktor._NO,
                                reason="module built before 13-5")
sides = pytest.mark.parametrize("python", [False, True])


def _side(python):
    return traktor.python_only() if python else contextlib.nullcontext()


@sides
def test_tempo_view_name_float_cant_read(tmp_path, monkeypatch, python):
    """A folder "at-1.2.3" with a collection.db raised ValueError and broke the Setup tab."""
    monkeypatch.setattr(jobs, "HOME", tmp_path)
    for n in ("at-145", "at-1.2.3", "at-.", "at-135.5"):
        (tmp_path / n).mkdir()
        (tmp_path / n / "collection.db").write_text("")
    with _side(python):
        assert jobs._tempo_views() == [135.5, 145.0]


@sides
@pytest.mark.parametrize("content", ["[]", "null", '"traktor"', "3"])
def test_sync_record_not_an_object(tmp_path, monkeypatch, python, content):
    """JSON that isn't an object in sync-last.json raised AttributeError in setup_status."""
    monkeypatch.setattr(jobs, "HOME", tmp_path)
    (tmp_path / sync.LAST).write_text(content)
    with _side(python):
        assert jobs._sync_undoable() is False


@sides
def test_sync_record(tmp_path, monkeypatch, python):
    monkeypatch.setattr(jobs, "HOME", tmp_path)
    (tmp_path / sync.LAST).write_text('{"app": "traktor"}')
    with _side(python):
        assert jobs._sync_undoable() is True and jobs._sync_undoable(copy=True) is False


def test_rekordbox_caches_apart():
    """_rekordbox_files and dj_app_status shared one cache dict with different keys: each wiped the other's."""
    assert jobs._rb_files_cache is not jobs._rb_cache


@sides
def test_app_label(python):
    with _side(python):
        assert jobs.app_label("traktor", "Genres, colours and Smartlists into Traktor").endswith("into Traktor")


@needs_rust
@pytest.mark.skipif(sys.platform == "win32", reason="Windows: Python's")
def test_build_same(tmp_path, monkeypatch):
    monkeypatch.setenv("HOME", str(tmp_path))
    (tmp_path / "music").mkdir()
    (tmp_path / "Mix.flac").write_text("x")
    cases = [("scan", {"folders": ["~/music"], "rescan": True}), ("scan", {}), ("tempo_scan", {"bpm": "145.5"}),
             ("tempo_load", {"bpm": 300}), ("analyze_mix", {"file": "~/Mix.flac", "start": "bad"}),
             ("analyze_mix", {"file": str(tmp_path / "Mix.flac")}), ("sync", {"only": ["cues", "grids"]}),
             ("genres_train", {"playlists": ["A"]}), ("clips_describe", {"analysis": "x"})]
    for action, o in cases:
        out = []
        for python in (False, True):
            with _side(python):
                try:
                    out.append(jobs.build(action, o))
                except ValueError as e:
                    out.append(str(e))
        assert out[0] == out[1], (action, o)


@needs_rust
@pytest.mark.skipif(sys.platform == "win32", reason="Windows: Python's")
def test_scan_counts_same(tmp_path):
    f = tmp_path / "a.mp3"
    f.write_text("x")
    st = f.stat()
    with sqlite3.connect(tmp_path / "c.db") as con:
        con.execute("CREATE TABLE tracks (path TEXT, size, mtime, hype, error, color)")
        con.executemany("INSERT INTO tracks VALUES (?,?,?,?,?,?)",
                        [(str(f), st.st_size, int(st.st_mtime), 1, None, "Red"), (str(f), 9, 9, None, "boom", None),
                         (str(tmp_path / "gone"), 1, 1, None, "tags: x", None)])
        rust = jobs._scan_counts(con)
        with traktor.python_only():
            ref = jobs._scan_counts(con)
    assert rust == ref == ({str(f), str(tmp_path / "gone")}, 1, 1, 1, 1, 0)


@needs_rust
def test_coloured_and_command_line(tmp_path):
    nml = tmp_path / "c.nml"
    nml.write_text('<INFO COLOR="3"><INFO a COLOR="9"><INFOX COLOR="1"><INFO x COLOR="2" y COLOR="5">', encoding="utf-8")
    with traktor.python_only():
        ref = (jobs._coloured(nml), jobs.command_line(["scan", "it's", ""]))
    assert (jobs._coloured(nml), jobs.command_line(["scan", "it's", ""])) == ref == (2, "uv run dj-track-analyzer scan 'it'\"'\"'s' ''")

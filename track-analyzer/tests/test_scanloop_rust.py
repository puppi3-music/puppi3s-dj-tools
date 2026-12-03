"""Stage 13-4: collection.py's scan loop in Rust (crates/library scanloop.rs) against the Python code
(traktor.python_only()) on the made-up library, and the fixes made while porting it (docs/notes/bugs.md).
dsp/check_scanloop.py runs the same on the real data."""
from __future__ import annotations

import contextlib
import gc
import shutil
import sqlite3
import types
from pathlib import Path

import pytest

from dj_track_analyzer import analysis, collection, traktor

needs_rust = pytest.mark.skipif(analysis._rust("collection_scan") is None, reason="module built before 13-4")


def _dump(db) -> list:
    con = sqlite3.connect(db)
    out = [tuple(r) for r in con.execute(f"SELECT {', '.join(c for c in collection.NAMES if c not in ('scanned_at', 'mtime'))} "
                                         "FROM tracks ORDER BY path")]
    con.close()
    return out


def _both(tmp_path, monkeypatch, run):
    outs = []
    for py in (False, True):
        d = tmp_path / "side"  # the same folder on both sides: its path is in the log
        d.mkdir()
        monkeypatch.setattr(collection, "DB", d / "collection.db")
        monkeypatch.setattr(collection, "NATIVE_DB", d / "collection.db")
        logs = []
        monkeypatch.setattr(collection, "log", logs.append)
        with traktor.python_only() if py else contextlib.nullcontext():
            out = run(d)
        outs.append((out, [ln for ln in logs if "left]" not in ln], _dump(d / "collection.db")))
        # 3.11's sqlite3 connections sit in a cycle with their statement cache: one never close()d is closed by the
        # cycle collector, and Windows won't delete an open file
        gc.collect()
        shutil.rmtree(d)
    return outs


@needs_rust
def test_scan_loop_same_both_sides(library, fake_analysis, monkeypatch, tmp_path):
    calls = []
    real = collection.scan
    monkeypatch.setattr(collection, "_rs", lambda name, *a, _f=collection._rs: calls.append(name) or _f(name, *a))

    def run(d):
        r = real([str(library["music"])], workers=1, csv_out=d / "out.csv")
        r["this_run"]["minutes"] = 0
        again = real([str(library["music"])], workers=1, csv_out=d / "out.csv")
        return r, again

    outs = _both(tmp_path, monkeypatch, run)
    assert "scan" in calls
    assert outs[0][2] and outs[0] == outs[1]


@needs_rust
def test_scan_stops_on_ctrl_c_as_python(library, fake_analysis, monkeypatch, tmp_path):
    n = {"i": 0}
    one = collection._scan_one

    def stop_at_2(job):
        n["i"] += 1
        if n["i"] % 100 == 2:
            raise KeyboardInterrupt
        return one(job)

    monkeypatch.setattr(collection, "_scan_one", stop_at_2)

    def run(d):
        n["i"] = 0
        r = collection.scan([str(library["music"])], workers=1, csv_out=None)
        r["this_run"]["minutes"] = 0
        return r

    outs = _both(tmp_path, monkeypatch, run)
    assert outs[0][0]["this_run"]["analyzed"] == 1
    assert any(ln.startswith("\nStopped. 1 tracks saved") for ln in outs[0][1])
    assert outs[0] == outs[1]


@needs_rust
def test_sqlite_errors_keep_their_type(tmp_path):
    con = sqlite3.connect(tmp_path / "x.db")  # no tracks table
    with pytest.raises(sqlite3.OperationalError):
        analysis._rust("collection_drop_decomposed_duplicates")(con)


@pytest.mark.parametrize("text, msg", [("x,genre,y,x", "(got x, y)"), ("key,camelot", "not both")])
def test_write_tags_check_in_order_typed(text, msg):
    for ctx in (contextlib.nullcontext(), traktor.python_only()):
        with ctx, pytest.raises(SystemExit, match=msg.replace("(", r"\(").replace(")", r"\)")):
            collection.main_scan(types.SimpleNamespace(write_tags=text, traktor=False, folders=[]))


def test_fold_bpm_infinity_returns():
    assert analysis.fold_bpm(float("inf")) == float("inf")


def test_traktor_info_not_finite_is_none(monkeypatch):
    from dj_track_analyzer import library

    monkeypatch.setattr(library, "track_info", lambda nml=None: {"/a.mp3": (float("inf"), "8A"), "/b.mp3": (float("nan"), None),
                                                                  "/c.mp3": (63.0, "1B")})
    monkeypatch.setattr(collection, "manual", lambda: {})
    for ctx in (contextlib.nullcontext(), traktor.python_only()):
        with ctx:
            k = lambda p: str(Path(p))  # noqa: E731  (str(Path): "\\a.mp3" on Windows, in Python and Rust alike)
            assert collection.load_traktor_info() == {k("/a.mp3"): (None, "8A"), k("/b.mp3"): (None, None), k("/c.mp3"): (126, "1B")}

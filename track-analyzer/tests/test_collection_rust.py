"""Stage 13-2: collection.py's scan side in Rust (crates/library collection.rs) against the Python code
(traktor.python_only()) on the made-up library: a whole scan gives the same collection.db and CSV, and the helpers
answer the same. dsp/check_collection.py runs the same on the real data."""
from __future__ import annotations

import contextlib
import sqlite3
import unicodedata

import pytest

from dj_track_analyzer import analysis, collection, traktor

needs_rust = pytest.mark.skipif(analysis._rust("collection_to_row") is None, reason="module built before 13-2")


def _dump(db) -> list:
    con = sqlite3.connect(db)
    out = [tuple(r) for r in con.execute(f"SELECT {', '.join(c for c in collection.NAMES if c != 'scanned_at')} "
                                         "FROM tracks ORDER BY path")]
    con.close()
    return out


@needs_rust
def test_scan_same_both_sides(library, fake_analysis, monkeypatch, tmp_path):
    outs = []
    for py in (False, True):
        d = tmp_path / str(py)
        d.mkdir()
        monkeypatch.setattr(collection, "DB", d / "collection.db")
        with traktor.python_only() if py else contextlib.nullcontext():
            collection.scan([str(library["music"])], workers=1, csv_out=d / "out.csv")
            files = collection.find_audio([str(library["music"])])
        text = (d / "out.csv").read_text(encoding="utf-8")
        outs.append((_dump(d / "collection.db"), [ln.rsplit(",", 1)[0] for ln in text.splitlines()], files))
    assert outs[0][0] and outs[0] == outs[1]


@needs_rust
@pytest.mark.parametrize("p", ["/Volumes/NoSuchDisk/a.mp3", "/a/b.sync-conflict-1-2-X.mp3", "rel/a.mp3", "/",
                               unicodedata.normalize("NFD", "/tmp/Café.mp3")])
def test_helpers_same(p):
    for f, a in ((collection.nfc, (p,)), (collection.sync_conflict, (p,)), (collection._missing_for_good, (p,)),
                 (collection.under, (p, "/a")), (collection.under, (p, p + "/"))):
        mine = f(*a)
        with traktor.python_only():
            assert f(*a) == mine, (f.__name__, a)


@needs_rust
def test_to_row_odd_result_same(library):
    p = library["files"][0]
    r = {"loudness": {"integrated_lufs": -8.0, "loudness_range_lu": 5}, "duration": "1:02:03",
         "instruments": {"piano": 0.125, "bass": 0.125, "vocals": 0.9}, "vocal_share": 0.375,
         "discogs_styles": [{"style": "Techno", "score": 0.005}], "dj_genre": [{"genre": "A", "score": 1}]}
    mine = collection.to_row(p, r, None)
    with traktor.python_only():
        ref = collection.to_row(p, r, None)
    mine.pop("scanned_at"), ref.pop("scanned_at")
    assert mine == ref and mine["instruments"] == "piano 0.12; bass 0.12; vocals 0.38"

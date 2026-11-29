"""tracklist.check and summary (Rust's mixes_check / mixes_summary and python=True alike): the bugs found porting them
in stage 12b-4 (docs/notes/bugs.md): a tempo-view folder whose name isn't a number crashed float(), a timeline
segment led by a play with no title and no path crashed Path(None), a rejudged mix with no BPM said "at None BPM",
and _in_view left analysis.STRETCH as the view's and wrote the view's collection.db."""
import copy
import sqlite3
from datetime import datetime, timedelta

import numpy as np
import pytest

from dj_track_analyzer import analysis, collection, tempo, tracklist as tl

NAMES = [f"Electronic---S{i:02d}" for i in range(40)]
START = datetime(2026, 11, 3, 21, 0, 0)


class Pool:
    def measure(self, jobs, meter):
        meter(len(jobs))
        # the second track's key heard only at a 150 s blend lag (its window then starts at 400 s)
        return [{"bpm": 145.0} if j[2] else {"cnn_camelot": "8A" if abs(j[0] - 400) < 1e-6 else "1B"} for j in jobs]


def _run(python, monkeypatch):
    monkeypatch.setattr(analysis, "style_classes", lambda: NAMES)
    monkeypatch.setattr(analysis, "style_models", lambda: {"classes": NAMES})
    bad = analysis.HOME / "at-1.2.3"
    bad.mkdir(parents=True, exist_ok=True)
    (bad / "cache.db").write_bytes(b"")
    plays = [{"start": START, "seconds": 100.0, "public": True, "deck": "A", "bpm": 126.0, "key": None,
              "path": None, "artist": "A", "title": "First"},
             {"start": START + timedelta(seconds=100), "seconds": 900.0, "public": True, "deck": "B", "bpm": None,
              "key": ("A", "minor"), "path": None, "artist": None, "title": None}]
    result = {"file": "/x/mix.wav", "duration": "16:40", "genre_basis": {"models": "EffNet"},
              "timeline": [{"start": "0:00", "end": "16:40", "dj_genre": "House"}]}
    acts = np.random.default_rng(1).random((100, len(NAMES)), dtype=np.float32)
    tl.check(result, Pool(), acts, None, 1000.0, copy.deepcopy(plays), analysis.HOME / "history.nml", START,
             python=python)
    return result


@pytest.mark.parametrize("python", [False, True])
def test_check_odd_view_folder_no_title_no_bpm(python, monkeypatch):
    r = _run(python, monkeypatch)
    assert r["tracklist"]["tracks"][0]["played_bpm"] == 145
    assert r["tracklist"]["keylock"]["blend_lag_seconds"] == 150  # which leaves the first track's slot empty
    assert r["timeline"][0]["tracks"] == [""]  # the untitled, pathless play (the first has no slot at 150 s)
    assert r["genre_basis"]["dj_genre"].startswith("the mix as heard, psy and juke held")
    assert "None" not in r["genre_basis"]["dj_genre"]
    assert "Tracklist  2 tracks from history.nml" in tl.summary(r, python=python)


def test_check_rust_matches_python(monkeypatch):
    if analysis._rust("mixes_check") is None:
        pytest.skip("module built before stage 12b-4")
    a, b = _run(False, monkeypatch), _run(True, monkeypatch)
    assert a == b
    assert tl.summary(a) == tl.summary(b, python=True)


def test_in_view_restores_stretch_and_writes_nothing():
    view = analysis.HOME / "at-150"
    view.mkdir(parents=True, exist_ok=True)
    con = sqlite3.connect(view / "collection.db")
    con.execute("CREATE TABLE tracks (path TEXT, genre TEXT)")  # an old view: no source_bpm column
    con.commit()
    con.close()
    before = view.joinpath("collection.db").read_bytes()
    analysis.STRETCH.clear()
    analysis.STRETCH["/a.flac"] = 1.25
    db, ver = analysis.CACHE_DB, analysis.CACHE_VERSION
    with tl._in_view(150.0):
        assert analysis.CACHE_DB == view / "cache.db" and "|tempo-150|" in analysis.CACHE_VERSION
        assert analysis.STRETCH == {}
    assert analysis.STRETCH == {"/a.flac": 1.25}
    assert (analysis.CACHE_DB, analysis.CACHE_VERSION, collection.DB) == (db, ver, tempo.BASE_DB)
    assert view.joinpath("collection.db").read_bytes() == before
    analysis.STRETCH.clear()

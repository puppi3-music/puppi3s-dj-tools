"""Stage 11a (docs/RUST.md): tempo's and Lexicon's pure parts in Rust give what python=True gives."""
import json

import pytest
from conftest import cli

from dj_track_analyzer import analysis, lexicon, tempo

pytestmark = pytest.mark.skipif(analysis._rust("tempo_report") is None, reason="module built before stage 11a")


def test_shifted_colour_rounds_to_even_and_clips():
    for args in ((3, 1.5, 1.0), (3, 0.5, 1.0), (7, 9.0, 0.0), (1, -9.0, 0.0), (None, 1.0, 1.0)):
        assert tempo.shifted_colour(*args) == tempo.shifted_colour(*args, python=True)
    assert tempo.shifted_colour(3, 1.5, 1.0) == 4 and tempo.shifted_colour(3, 0.5, 1.0) == 2


def test_paths_and_smartlist():
    for loc in ("/Volumes/Macintosh HD/Users/a.mp3", "C:/Users/a.mp3", "/Volumes//x", "/Volumes/D/a\n", None, "e\u0301.mp3"):
        assert lexicon._paths(loc) == lexicon._paths(loc, python=True)
    for g in ("Trance", "Drum & Bass (UK)", "a.b*c?[d]{e}|f/g\\h^$"):
        assert lexicon.smartlist(g) == lexicon.smartlist(g, python=True)


def test_restore_plan_on_saved_state():
    state = json.loads(json.dumps({"1": {"title": "A", "genre": ["House", "Techno"], "energy": [0, 7]},
                                   "2": {"title": "B", "color": ["red", "blue"]}, "3": {"title": "C", "energy": [5, 6]}}))
    now = [{"id": 1, "genre": "Techno", "energy": 7.0}, {"id": "2", "color": "green"}, {"id": 4, "genre": None}]
    rs = lexicon._restore(state, now)
    assert rs == lexicon._restore(state, now, python=True)
    assert rs[0] == {"1": {"genre": "House", "energy": 0}, "2": {}} and rs[1:4] == (2, 1, 1)


def test_odd_values_fall_back_to_python():
    state = {"1": {"title": "A", "energy": [True, 7]}}
    assert lexicon._restore(state, [{"id": 1, "energy": 7}]) == lexicon._restore(state, [{"id": 1, "energy": 7}], python=True)


def _report_rows():
    import sqlite3

    con = sqlite3.connect(":memory:")
    con.row_factory = sqlite3.Row
    con.execute("CREATE TABLE tracks (path, type, error, artist, title, filename, source_bpm, genre, genre_score, genre_2, "
                "genre_2_score, genre_3, genre_3_score, color_position, native_color_position, hype, traktor_color)")
    rows = [(f"/m/{i}.mp3", "track", None, "A", f"T{i}", f"{i}.mp3", 120.0 + i, ("House", "Techno")[i % 2], 0.9,
             None, None, None, None, 2.0 + i / 3, 2.5, 3 + i, ("Red", "Blue", None)[i % 3]) for i in range(6)]
    con.executemany(f"INSERT INTO tracks VALUES ({', '.join('?' * 17)})", rows)
    native = {r["path"]: r for r in con.execute("SELECT * FROM tracks")}
    return con, native


def test_report_negative_limit_shows_none():
    con, native = _report_rows()
    for python in (True, False):
        r = tempo.report(145, -2, python=python, con=con, native=native)
        assert r == tempo.report(145, 0, python=python, con=con, native=native)
        assert r["genre_flips"] == [] and r["hardest_turns"] == [] and r["tracks"] == 6


def test_tempo_status_before_the_data_folder_exists(monkeypatch, tmp_path):
    """A fresh install: no data folder yet. The binary's tempo status (and the page's /api/libraries, which shares it)
    read the folder for at-* views and failed with FileNotFoundError, so the launcher's page never answered; Python's
    HOME.glob finds nothing."""
    monkeypatch.setenv("TRACK_ANALYZER_HOME", str(tmp_path / "not-yet"))
    out = json.loads(cli("tempo", "status").stdout)
    assert out["views"] == {} and out["loaded_in_traktor"] == "normal (no tempo view)"

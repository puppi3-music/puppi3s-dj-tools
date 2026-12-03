"""Stage 13-6: names.py, keys.py, edit.py and mygenres.py's pure parts in Rust (crates/library) against the Python
code, and the bugs fixed on both sides on the way (docs/notes/bugs.md)."""
from __future__ import annotations

import contextlib

import pytest

from dj_track_analyzer import analysis, edit, keys, mygenres, names, traktor

needs_rust = pytest.mark.skipif(keys._rs("relation", 0, 0) is traktor._NO, reason="module built before 13-6")
sides = pytest.mark.parametrize("python", [False, True])


def _side(python):
    return traktor.python_only() if python else contextlib.nullcontext()


@sides
@pytest.mark.parametrize("code", ["xA", "A", "13A", "0B", "²A", "-1A"])
def test_odd_camelot_is_no_key(python, code):
    """int("x") raised ValueError in the keys report, and "13A" came out as 1B."""
    with _side(python):
        assert keys.index_of(code) is None


@sides
def test_report_skips_odd_cnn_key(tmp_path, python):
    """An odd CNN key raised TypeError in compare."""
    import sqlite3

    con = sqlite3.connect(tmp_path / "c.db")
    con.row_factory = sqlite3.Row
    con.execute("CREATE TABLE tracks (path, camelot, traktor_camelot, cnn_camelot, cnn_confidence)")
    con.executemany("INSERT INTO tracks VALUES (?,?,?,?,?)",
                    [("/a.flac", "8A", "8A", "xA", 0.5), ("/b.flac", "8A", "8A", "8A", 0.9)])
    with _side(python):
        out = keys.report(con)
    assert out["against_traktor"]["cnn"]["tracks"] == 1
    assert out["cnn_against_essentia"]["same"] == 100.0


@sides
def test_report_negative_show_lists_none(tmp_path, python):
    """`keys --show -2` raised OverflowError in the Rust hook (the Python slice hid the last two instead)."""
    import sqlite3

    con = sqlite3.connect(tmp_path / "c.db")
    con.row_factory = sqlite3.Row
    con.execute("CREATE TABLE tracks (path, camelot, traktor_camelot, cnn_camelot, cnn_confidence)")
    con.executemany("INSERT INTO tracks VALUES (?,?,?,?,?)",
                    [(f"/{c}.flac", "8A", "8A", "8A", c / 10) for c in range(1, 5)])
    with _side(python):
        assert keys.report(con, -2)["least_confident"] == []
        assert len(keys.report(con, 3)["least_confident"]) == 3


@sides
@pytest.mark.parametrize("field,value", [("colour", "²"), ("hype", "²"), ("key", "²A")])
def test_superscript_digit_is_our_error(python, field, value):
    """"²".isdigit() let it through to int(), which raised its own ValueError text."""
    with _side(python), pytest.raises(ValueError, match=f"^{field if field != 'colour' else 'colour'}"):
        edit.parse(field, value)


@sides
@pytest.mark.parametrize("typed,cam", [("A Minor", "8A"), ("Eb Major", "5B"), ("e MINOR", "9A"), ("Am", "8A")])
def test_key_suffix_any_case(python, typed, cam):
    """"A Minor" was refused (removesuffix is case-sensitive)."""
    with _side(python):
        assert edit.parse("key", typed) == cam


@sides
def test_undo_in_field_order(monkeypatch, python):
    """undo's order came from a set (it changed with PYTHONHASHSEED)."""
    monkeypatch.setattr(edit, "current", lambda p: {"colour": "Red", "key": None, "by_hand": {"hype": "3"}, "held": []})
    with _side(python):
        changes, clear, undo = edit._plan("/x", {"bpm": 140, "genre": "Techno", "hype": 5, "colour": "Blue"}, [])
    assert list(changes) == ["bpm", "genre", "hype", "colour"]
    assert undo == {"changes": {"colour": "Red", "hype": "3"}, "clear": ["colour", "genre", "bpm"]}
    assert list(undo["changes"]) == ["colour", "hype"]


@sides
@pytest.mark.parametrize("content", ["[]", "null", '"x"', "3"])
def test_tempo_state_not_an_object(tmp_path, monkeypatch, python, content):
    """A tempo state file that isn't a JSON object raised AttributeError on the Setup tab."""
    monkeypatch.setattr(analysis, "HOME", tmp_path)
    (tmp_path / traktor.TEMPO_STATE).write_text(content)
    with _side(python):
        assert mygenres._tempo_view_loaded() is False


@needs_rust
def test_rust_answers():
    assert keys._rs("compare", [(0, 0), (0, 1)]) == {"tracks": 2, "weighted": 75.0, "same": 50.0, "fifth": 50.0,
                                                     "relative": 0.0, "parallel": 0.0, "other": 0.0}
    assert names._rs("usable", "/m/Ayū - S.flac", {"artist": "Ay", "title": "S"}) == [("title", "S")]
    assert edit._rs("parse", "bpm", "126.5") == 127

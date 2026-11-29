"""Stage 11a (docs/RUST.md): tempo's and Lexicon's pure parts in Rust give what python=True gives."""
import json

import pytest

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

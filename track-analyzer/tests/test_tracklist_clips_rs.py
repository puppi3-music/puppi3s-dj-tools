"""Stage 12a-1b (docs/RUST.md): chapters, clip picks and the tracks heard, Rust (mixes.rs) and python=True alike."""
import copy

import numpy as np
import pytest

from dj_track_analyzer import tracklist as tl

RESULT = {"duration": "6:00", "first_sound_seconds": 2.0, "highlights": [{"start": "1:00", "end": "1:40"}],
          "tracklist": {"tracks": [{"n": 1, "artist": "A", "title": "One", "start": "0:30"},
                                   {"n": 2, "title": "Two", "start": "0:35"},
                                   {"n": 3, "start": "1:20"}, {"n": 4, "artist": "D", "start": "3:00"}]}}


@pytest.mark.parametrize("python", [False, True])
def test_chapters_fold_short_plays(python):
    assert tl.chapters(RESULT, 14.0, python=python) == ["0:00 Intro", "0:14 A - One / Two", "1:04 ?", "2:44 D"]
    assert tl.chapters({"tracklist": None}, 0, python=python) == []


@pytest.mark.parametrize("python", [False, True])
def test_describe_highlights(python):
    r = copy.deepcopy(RESULT)
    tl.describe_highlights(r, 14.0, python=python)
    assert r["highlights"][0] == {"start": "1:00", "end": "1:40", "video": "0:44-1:24", "track": "Two",
                                  "tracks": [{"name": "Two", "seconds": 20}, {"name": "track 3", "seconds": 20}]}


@pytest.mark.parametrize("python", [False, True])
def test_offset_and_runs(python):
    assert tl.parse_offset("1:02:03.5", python=python) == 3723.5
    with pytest.raises(SystemExit):
        tl.parse_offset("0:1x", python=python)
    segs = [{"start": "0:00", "end": "2:00", "g": "Trance"}, {"start": "2:00", "end": "4:00", "g": "Trance"},
            {"start": "4:00", "end": "6:00"}]
    assert tl._runs(segs, "g", python=python) == ["0:00-4:00 Trance"]


@pytest.mark.parametrize("python", [False, True])
def test_highlights_pick_the_rise(python):
    short = np.full(3000, -20.0, np.float32)  # 300 s at 0.1 s hops: quiet, then a drop at 150 s
    short[1500:2000] = -8.0
    short[:50] = np.nan
    e = tl.mood_energy({"party": np.linspace(0, 1, 100), "aggressive": np.linspace(0, 1, 100)}, 300.0, python=python)
    assert e.shape == (300,) and e.dtype == np.float64
    h = tl.highlights(short, 300.0, 1, energy=e, energy_weight=1.0, python=python)
    assert [(x["start"], x["rank"], x["lufs"]) for x in h] == [("2:36", 1, -8.0)]  # the rising energy moves it on

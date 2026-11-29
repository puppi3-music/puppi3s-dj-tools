"""tracklist._speed looped forever on an inf or negative BPM and gave NaN for a NaN one (then _off_key raised), and
mixing_effect ordered tied styles by numpy's unstable default sort (docs/notes/bugs.md). Rust (mixes.rs) and
python=True alike."""
import numpy as np
import pytest

from dj_track_analyzer import analysis, tracklist as tl


@pytest.mark.parametrize("python", [False, True])
@pytest.mark.parametrize("played, own", [(145.0, float("inf")), (145.0, -126.0), (float("nan"), 126.0),
                                         (float("inf"), 126.0)])
def test_speed_odd_bpm(python, played, own):
    assert tl._speed(played, own, python=python) is None


@pytest.mark.parametrize("python", [False, True])
def test_speed_folds(python):
    assert tl._speed(290.0, 145.0, python=python) == 1.0
    assert tl._off_key({"key": ("A", "minor"), "speed": 2 ** (2 / 12)}, python=python) == "10A"
    assert tl._off_key({"key": ("A", "minor"), "speed": tl._speed(145.0, 126.0, python=python)}, python=python) is None


@pytest.mark.parametrize("python", [False, True])
def test_mixing_ties_in_index_order(python, monkeypatch):
    names = [f"Electronic---S{i:02d}" for i in range(40)]
    monkeypatch.setattr(analysis, "style_classes", lambda: names)
    diff = np.zeros(40, np.float32)
    diff[[5, 17, 30, 33]] = 0.25
    diff[[2, 9]] = -0.5
    out = tl.mixing_effect(diff, python=python)
    assert out == {"up": ["S33 +0.25", "S30 +0.25", "S17 +0.25"], "down": ["S02 -0.50", "S09 -0.50"]}

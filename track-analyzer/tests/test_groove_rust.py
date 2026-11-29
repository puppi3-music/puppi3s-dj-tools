"""Stage 12b-3 (docs/RUST.md): groove_genre's mix side and groove_headline in Rust give Python's answers, and a NaN
style score no longer panics Rust's sort (docs/notes/bugs.md)."""
import copy
import math

import numpy as np
import pytest

from dj_track_analyzer import analysis
from dj_track_analyzer.groove_genre import groove_genre as gg

rust = pytest.mark.skipif(analysis._rust("groove_headline") is None, reason="module built before stage 12b-3")

GROOVE = dict(bpm=145.0, gallop=0.24, hat_16ths=0.3, hat_offbeat=2.2, bass_swell=1.3, chord_change=0.2,
              minor_share=0.7, rumble=0.12, melodic_ratio=0.6, psy_windows=0.12, long_breakdown_share=0.3)
SCORES = {"Electronic---Psy-Trance": 0.56, "Electronic---Techno": 0.2, "Electronic---Hard Trance": 0.15,
          "Electronic---House": 0.05}


def _win(i, rng):
    return dict(bpm=145.0, kick_contrast=3.0, kick_level=1.0 + i % 3, kick_ms=120.0, rumble=0.1, gallop=rng.random(),
                bass_swell=1.0, hat_offbeat=2.0, hat_16ths=0.2, pump=0.3, chord_change=rng.random(), chroma_dist=0.1,
                minor=bool(i % 2), key_conf=0.5, melodic_ratio=0.6, t=30.0 * i,
                profiles=dict(kick=[0.0] * 64, bass=rng.random(64).tolist(), hats=[0.0] * 64))


@rust
def test_summarize_and_breakdowns_match_python():
    rng = np.random.default_rng(3)
    wins = [_win(i, rng) for i in range(9)]
    y = (0.1 * rng.standard_normal(22050 * 120)).astype(np.float32)
    a, b = gg.summarize(copy.deepcopy(wins), y), gg.summarize(copy.deepcopy(wins), y, python=True)
    assert math.isclose(a.pop("gallop_profile"), b.pop("gallop_profile"), abs_tol=1e-12)
    assert repr(a) == repr(b)
    assert repr(gg.find_breakdowns(y, 140.0)) == repr(gg.find_breakdowns(y, 140.0, python=True))


@rust
def test_evidence_why_headline_match_python():
    ev = gg.genre_evidence(GROOVE, SCORES)
    assert repr(ev) == repr(gg.genre_evidence(GROOVE, SCORES, python=True))
    assert gg.why(ev, SCORES) == gg.why(ev, SCORES, python=True)
    assert any("demoted" in line for line in gg.why(ev, SCORES))
    r1, r2 = {"groove": dict(GROOVE)}, {"groove": dict(GROOVE)}
    analysis.groove_headline(r1, SCORES, None)
    analysis.groove_headline(r2, SCORES, None, python=True)
    assert repr(r1) == repr(r2)


def test_nan_score_does_not_panic():
    """A NaN style score (from a groove with a NaN BPM) made Rust's sort panic in top_styles / dj_genre; now it
    runs Python's sort and gives Python's answer."""
    scores = {**SCORES, "Electronic---Trance": float("nan")}
    assert repr(analysis.top_styles(scores)) == repr(analysis.top_styles(scores, python=True))
    assert repr(analysis.dj_genre(scores, 140.0)) == repr(analysis.dj_genre(scores, 140.0, python=True))
    r1, r2 = {"groove": {**GROOVE, "bpm": float("nan")}}, {"groove": {**GROOVE, "bpm": float("nan")}}
    analysis.groove_headline(r1, SCORES, None)
    analysis.groove_headline(r2, SCORES, None, python=True)
    assert repr(r1) == repr(r2)

"""The analysis glue in Rust (crates/analysis, docs/RUST.md stage 4a) against analysis.py's numpy + Python reference
(python=True), on random data: every result identical, to the bit. Skipped when the installed track_analyzer_dsp is
older than stage 4. Real tracks and mixes are checked by dsp/check.py --steps glue."""

import json
from pathlib import Path

import numpy as np
import pytest

from dj_track_analyzer import analysis as a

pytestmark = pytest.mark.skipif(not hasattr(a.dsp(), "label_scores"), reason="track_analyzer_dsp is older than stage 4")
RULES = json.loads((Path(a.__file__).with_name("dj_genres.json")).read_text())["genres"]


def _bits(x, y) -> bool:
    x, y = np.asarray(x), np.asarray(y)
    return x.dtype == y.dtype and x.shape == y.shape and x.tobytes() == y.tobytes()


def test_means_and_sums():
    rng = np.random.default_rng(1)
    for n in (1, 2, 7, 8, 9, 127, 128, 129, 255, 1000, 8193, 100_000, 1_000_003):
        x = (rng.standard_normal(n) * 30 - 20).astype(np.float32)
        mask = rng.random(n) < 0.7
        mask[0] = True
        assert _bits(a.mean1d(x), a.mean1d(x, python=True)), n
        assert _bits(a.masked_mean(x, mask), a.masked_mean(x, mask, python=True)), n
        assert a.dsp().share_above(x, 0.5) == float((x > 0.5).mean())
    for rows, cols in ((1, 5), (3, 1280), (400, 400), (2000, 87)):
        m = rng.standard_normal((rows, cols)).astype(np.float32)
        mask = rng.random(rows) < 0.5
        mask[-1] = True
        assert _bits(a.masked_rows_mean(m, mask), a.masked_rows_mean(m, mask, python=True)), (rows, cols)
    v = rng.random(100).astype(np.float32)[::3]  # a strided view, as run_instruments' voice column
    assert _bits(a.mean1d(v), a.mean1d(v, python=True))


def test_window_energy_and_main_section():
    rng = np.random.default_rng(2)
    for n_samples in (0, 100, 32768, 15872 * 40 + 77, 16000 * 200):
        x = (rng.standard_normal(n_samples) * rng.random(n_samples) ** 3).astype(np.float32)
        n = 1 + max(0, (n_samples - 32768) // 15872) + 2  # a few windows past the end
        e = a.window_energy_db(x, n)
        assert _bits(e, a.window_energy_db(x, n, python=True)), n_samples
    for n in (1, 5, 7, 8, 9, 50, 300, 3000):
        for shape in ("noise", "dynamic", "flat", "steps"):
            e = {"noise": rng.standard_normal(n) * 10 - 30, "dynamic": rng.standard_normal(n) * 40 - 30,
                 "flat": np.full(n, -12.0), "steps": np.repeat(rng.integers(-60, 0, 8), n // 8 + 1)[:n]}[shape]
            e = e.astype(np.float32)
            assert _bits(a.main_section_mask(e), a.main_section_mask(e, python=True)), (n, shape)


def test_energy_arc_and_curve():
    rng = np.random.default_rng(3)
    for k in range(400):
        n = int(rng.integers(0, 4000))
        s = (rng.standard_normal(n) * rng.choice([1, 5, 15]) - 14).astype(np.float32)
        for _ in range(int(rng.integers(0, 4))):  # silence, -inf and NaN in places
            i = int(rng.integers(0, max(1, n)))
            s[i:i + int(rng.integers(1, 300))] = rng.choice([-np.inf, np.nan, -80.0, -70.0])
        if k % 7 == 0:
            s[-int(rng.integers(1, max(2, n))):] = -np.inf  # trailing silence
        assert a.energy_arc(s) == a.energy_arc(s, python=True), k
        d = float(n / 10 + rng.random())
        for points in (16, 3, 1):
            assert a.energy_curve(s, d, points) == a.energy_curve(s, d, points, python=True), (k, points)


def test_label_scores_genres_and_styles(monkeypatch):
    rng = np.random.default_rng(4)
    styles = sorted({s for r in RULES.values() for g in r.get("needs", []) for s in g})
    effnet = [f"Electronic---{s}" for s in styles] + ["Rock---Punk", "Pop---Indie Pop", "Electronic---Tie A", "Electronic---Tie B"]
    maest = [c for c in effnet if c != "Pop---Indie Pop"] + ["Electronic---Neo Trance", "Electronic---UK Funky", "Jazz---Bop"]
    monkeypatch.setattr(a, "style_models", lambda: {"classes": effnet})
    monkeypatch.setattr(a, "maest_classes", lambda: maest)
    for k in range(300):
        e = (rng.random(len(effnet)) ** 4).astype(np.float32)
        m = (rng.random(len(maest)) ** 4).astype(np.float32)
        e[-2:] = e[-1]  # an exact tie for top_styles' order
        for args in ((e,), (e, m), (e, np.zeros(len(maest), np.float32))):
            got, ref = a.label_scores(*args), a.label_scores(*args, python=True)
            assert list(got.items()) == list(ref.items()), k
            for n, lo in ((5, 0.05), (3, 0.08), (1, 0.0)):
                assert a.top_styles(got, n, lo) == a.top_styles(ref, n, lo, python=True)
            for bpm in (None, 0, 85, 118, 126, 130, 131.5, 140, 145, 174, 210):
                for top in (1, 3):
                    assert a.dj_genre(got, bpm, top) == a.dj_genre(ref, bpm, top, python=True), (k, bpm)


def test_rounding_and_times():
    rng = np.random.default_rng(5)
    xs = np.concatenate([rng.random(20000), rng.random(20000) * 200 - 100, rng.integers(0, 16000, 5000) / 16000,
                         [0.125, 0.0625, 2.675, 0.3125, 1e-9, 123456.5, -0.0005]])
    for x in xs:
        for nd in (1, 2, 3):
            assert a.dsp().py_round(float(x), nd) == round(float(x), nd), (x, nd)
        if x >= 0:
            assert a.dsp().fmt_time(float(x) * 40) == a.fmt_time(float(x) * 40), x

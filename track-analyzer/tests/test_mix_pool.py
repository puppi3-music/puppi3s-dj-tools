"""MixPool (docs/RUST.md stage 12b-5): analysis._measure's jobs on threads, the same answers and meter as AudioPool."""
import numpy as np
import pytest

from dj_track_analyzer import analysis


@pytest.fixture(scope="module")
def mono44():
    rng = np.random.default_rng(3)
    t = np.arange(int(44100 * 12)) / 44100
    beat = (np.sin(2 * np.pi * 2.1 * t) > 0.95).astype(np.float32)  # clicks at ~126 BPM
    tone = 0.3 * np.sin(2 * np.pi * 220 * t) + 0.2 * np.sin(2 * np.pi * 277.2 * t)
    return np.ascontiguousarray(tone + beat + 0.01 * rng.standard_normal(len(t)), dtype=np.float32)


def test_mix_pool_matches_measure(mono44, capsys):
    if getattr(analysis.dsp(), "MixPool", None) is None:
        pytest.skip("module built before stage 12b-5")
    jobs = [(0.5, 9.0, True, False), (1.0, 8.5, False, "cnn"),  (3.0, 11.0, True, True), (11.5, 40.0, True, False), (0, 4, False, False), (6.0, 5.0, True, False)]
    analysis._AUDIO["mono44"] = mono44
    try:
        ref = [analysis._measure(j) for j in jobs]
    finally:
        analysis._AUDIO.pop("mono44", None)
    with analysis._mix_pool(mono44, mono44[:10]) as pool:
        assert analysis._is_mix_pool(pool)
        capsys.readouterr()
        got = pool.measure(jobs, lambda n: f"  done: {n}/{len(jobs)}")
    assert got == ref
    err = capsys.readouterr().err
    assert err.startswith("\r  done: 0/6") and err.endswith("\r  done: 6/6\n")
    with pytest.raises(TypeError):
        pool.measure(jobs, None, fn=analysis._groove_window)


@pytest.mark.parametrize("job", [(20.0, 30.0, False, True), (2.0, 3.0, False, "cnn")])  # no audio; 1 s for the CNN
def test_mix_pool_raises_as_measure(mono44, job):
    if getattr(analysis.dsp(), "MixPool", None) is None:
        pytest.skip("module built before stage 12b-5")
    analysis._AUDIO["mono44"] = mono44
    try:
        with pytest.raises(ValueError) as ref:
            analysis._measure(job)
    finally:
        analysis._AUDIO.pop("mono44", None)
    with analysis._mix_pool(mono44, mono44[:10]) as pool, pytest.raises(ValueError) as got:
        pool.measure([job])
    assert str(got.value) == str(ref.value)

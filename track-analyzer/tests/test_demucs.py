"""Demucs gives the same stems for the same audio on every run (docs/notes/bugs.md: with shifts=1 it moved the input
by a random 0-0.5 s each time). The Rust side runs the same separation through ONNX (docs/RUST.md stage 8b)."""

import numpy as np
import pytest

pytest.importorskip("demucs")


def test_same_stems_every_run():
    from dj_track_analyzer import cues

    rng = np.random.default_rng(0)
    t = np.arange(3 * 44100) / 44100
    x = np.stack([np.sin(2 * np.pi * 110 * t) * 0.3 + rng.normal(0, 0.05, t.size)] * 2).astype(np.float32)
    a, sr = cues.demucs_stems(x, 44100)
    b, _ = cues.demucs_stems(x, 44100)
    assert sr == 44100 and a.shape == (4, 2, x.shape[1])
    assert np.array_equal(a.numpy(), b.numpy())

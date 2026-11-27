"""KeyCNN and groove_genre's window features in Rust (crates/features, docs/RUST.md stage 3) against their librosa +
numpy reference, on signals made here: the CQT's 2:1 downsampling against soxr, KeyCNN's spectrogram (within 1e-5),
logits and key, and every groove feature (within 1e-5), on a made-up groove, silence and windows shorter than the
filters. Skipped when the installed track_analyzer_dsp is older than stage 3. Real tracks and mixes are checked by
dsp/check.py --steps keycnn groove."""

import numpy as np
import pytest

from dj_track_analyzer import analysis as a
from dj_track_analyzer import keycnn
from dj_track_analyzer.groove_genre import groove_genre as gg

pytestmark = pytest.mark.skipif(not hasattr(a.dsp(), "KeyNet"), reason="track_analyzer_dsp is older than stage 3")
TOL = 1e-5


def _tones(sr: int, seconds: float, seed: int) -> np.ndarray:
    """Chords that change every 2 s, a little noise: something with a key."""
    rng = np.random.default_rng(seed)
    t = np.arange(int(sr * seconds)) / sr
    y = 0.02 * rng.standard_normal(len(t))
    for k, start in enumerate(np.arange(0, seconds, 2.0)):
        root = 110 * 2 ** (rng.integers(0, 12) / 12)
        on = (t >= start) & (t < start + 2)
        for ratio in (1, 1.26, 1.5, 2):
            y[on] += 0.15 * np.sin(2 * np.pi * root * ratio * t[on])
    return y.astype(np.float32)


def _groove(seconds: float = 30.0, bpm: float = 128.0, seed: int = 3) -> np.ndarray:
    """A kick on every beat, off-beat hats, a bass and chords at 22.05 kHz."""
    sr = gg.SR
    t = np.arange(int(sr * seconds)) / sr
    beat = 60 / bpm
    ph = (t % beat) / beat
    kick = np.sin(2 * np.pi * 55 * t) * np.exp(-ph * beat * 18)
    hats = np.random.default_rng(seed).standard_normal(len(t)) * np.exp(-((ph + 0.5) % 1) * beat * 60) * 0.2
    bass = 0.3 * np.sin(2 * np.pi * 110 * t) * (((t / beat * 4) % 1) < 0.5)
    return (0.6 * kick + hats + bass + _tones(int(sr), seconds, seed) * 0.5).astype(np.float32)


def test_halving_is_soxr_hq():
    soxr = pytest.importorskip("soxr")
    rng = np.random.default_rng(1)
    for n in (1, 2, 3, 389, 2001, 30000):
        x = rng.standard_normal(n).astype(np.float32)
        ours = np.frombuffer(a.dsp()._halve(x))
        ref = soxr.resample(x, 2, 1, quality="soxr_hq").astype(np.float64)
        assert ours.shape == ref.shape
        assert np.abs(ours - ref).max() < 2e-6, n  # soxr's own float32 rounding


@pytest.mark.parametrize("seconds", [2.5, 20.0, 61.3])
def test_keycnn_spectrogram_and_key(seconds):
    pytest.importorskip("librosa")
    y = _tones(44100, seconds, seed=int(seconds * 10))
    ref = keycnn.spectrogram(y)
    b, shape = a.dsp().keycnn_spectrogram(y)
    ours = np.frombuffer(b).reshape(shape)
    assert ours.shape == ref.shape
    assert np.abs(ours - ref).max() < TOL
    r, p = keycnn.logits(y), keycnn.logits(y, python=True)
    assert np.abs(r - p).max() < TOL
    assert keycnn.key_cnn(y)["camelot"] == keycnn.key_cnn(y, python=True)["camelot"]


def test_keycnn_net_alone():
    spec = np.ascontiguousarray(np.random.default_rng(5).random((105, 40)) * 3, dtype=np.float32)
    ref = keycnn.forward(spec).astype(np.float64)
    assert np.abs(np.array(keycnn._rust_net().forward(spec)) - ref).max() < TOL


def test_keycnn_too_short():
    """Under 8 frames (1.8 s) the reference's pooling runs out of frames and numpy raises; Rust refuses at the
    same length, and key_cnn raises as it always did."""
    pytest.importorskip("librosa")
    for seconds, ok in ((1.7, False), (1.81, True)):  # 7 and 8 frames after the last two are dropped
        y = _tones(44100, seconds, seed=2)
        assert keycnn.spectrogram(y).shape[1] == (8 if ok else 7)
        if ok:
            assert keycnn.key_cnn(y)["camelot"] == keycnn.key_cnn(y, python=True)["camelot"]
            continue
        with pytest.raises(ValueError):
            keycnn._rust_net().logits(y)
        for python in (False, True):
            with pytest.raises(ValueError):
                keycnn.key_cnn(y, python=python)


def test_keynet_rejects_wrong_weights():
    w = keycnn.weights()
    layers = [(w[f"{n}.w"], w[f"{n}.scale"], w[f"{n}.shift"]) for n in keycnn.LAYERS]
    with pytest.raises(ValueError):
        a.dsp().KeyNet(layers[:-1])
    with pytest.raises(ValueError):
        a.dsp().KeyNet([layers[1]] + layers[1:])


def _same_window(y, hint=None):
    with np.errstate(all="ignore"):
        ref = gg.analyze_window(y, bpm_hint=hint, python=True)
    ours = gg.analyze_window(y, bpm_hint=hint)
    assert list(ours) == list(ref)
    for k, v in ref.items():
        if k == "profiles":
            for p in v:
                assert np.abs(np.array(ours[k][p]) - np.array(v[p])).max() < TOL, p
        elif k == "minor":
            assert ours[k] == v
        else:
            assert abs(ours[k] - v) <= TOL * max(1.0, abs(v)), (k, ours[k], v)
    return ours


def test_groove_window():
    pytest.importorskip("librosa")
    w = _same_window(_groove())
    assert abs(w["bpm"] - 128) < 1
    _same_window(_groove(), hint=127.0)


@pytest.mark.parametrize("n", [0, 100, 2048, 22050 * 5])
def test_groove_short_and_silent(n):
    pytest.importorskip("librosa")
    _same_window(np.zeros(max(n, 1), np.float32))
    if n:
        _same_window(_groove(seconds=n / gg.SR + 0.01)[:n])


def test_groove_spectra():
    librosa = pytest.importorskip("librosa")
    y = _groove(10.0)
    S = np.abs(librosa.stft(y, n_fft=gg.NFFT, hop_length=gg.HOP))
    H, P = librosa.decompose.hpss(S, margin=1.0)
    C = librosa.feature.chroma_stft(S=H ** 2, sr=gg.SR, tuning=0.0)
    s, h, p, c, bins, frames = a.dsp()._groove_spectra(y)
    for ref, b in ((S, s), (H, h), (P, p), (C, c)):
        ours = np.frombuffer(b).reshape(-1, frames)
        assert ours.shape == ref.shape
        assert np.abs(ours - ref).max() <= 1e-5 * np.abs(ref).max()

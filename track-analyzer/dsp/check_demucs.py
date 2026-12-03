"""Stage 14-3c-3b (docs/RUST.md): Demucs in Rust (crates/demucs) against Python's cues.demucs_stems (PyTorch on the
CPU, shifts=0), on made-up music only: a short loop, exactly one chunk, several chunks with a partial last one, 48 kHz
and 22.05 kHz input (julius.resample_frac), and a mono one. Per case and device (cpu, and coreml on macOS): each
stem's SNR against PyTorch (bar MIN_SNR dB) and the per-beat stem levels as cues.separate_parts rounds them
(identical). julius.resample_frac on its own: within 1e-5 of the signal's peak. Python's stems are kept in
target/demucs/ref (keyed by the case and the inputs' hash).

    .venv/bin/python dsp/check_demucs.py [plant]     plant: the Rust stems of one case nudged; the gate must fail
"""
from __future__ import annotations

import hashlib
import math
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parents[1]
MODEL = Path(os.environ.get("DEMUCS_ONNX", ROOT / "target/demucs/htdemucs.onnx"))
PROBE = ROOT / "target/release/demucs-probe"
REF = ROOT / "target/demucs/ref"
MIN_SNR = 60.0
SEG = 343980


def music(sec: float, seed: int, sr: int = 44100, mono: bool = False) -> np.ndarray:
    rng = np.random.default_rng(seed)
    t = np.arange(int(sec * sr)) / sr
    beat = 60 / 126
    ph = t % beat
    kick = np.sin(2 * np.pi * (50 + 120 * np.exp(-ph * 30)) * ph) * np.exp(-ph * 8)
    hat = rng.normal(0, 1, t.size) * np.exp(-((t + beat / 2) % beat) * 60) * 0.15
    bass = np.sign(np.sin(2 * np.pi * 55 * t)) * 0.2 * (ph > beat / 2)
    pad = sum(np.sin(2 * np.pi * f * t + i) for i, f in enumerate([220, 277.2, 329.6])) * 0.08
    voc = np.sin(2 * np.pi * (440 + 30 * np.sin(2 * np.pi * 5 * t)) * t) * 0.1 * (np.sin(2 * np.pi * t / 4) > 0)
    left = kick * 0.6 + hat + bass + pad + voc
    right = left if mono else kick * 0.6 + hat * 0.8 + bass + pad * 1.1 + voc
    return np.stack([left, right]).astype(np.float32)


CASES = [("short 5 s", lambda: music(5, 1), 44100), ("one chunk", lambda: music(SEG / 44100, 2), 44100),
         ("chunked 20 s", lambda: music(20, 3), 44100), ("48 kHz 9 s", lambda: music(9, 4, 48000), 48000),
         ("22.05 kHz 6 s", lambda: music(6, 5, 22050), 22050), ("mono 8 s", lambda: music(8, 6, mono=True), 44100)]


def python_stems(x: np.ndarray, sr: int) -> np.ndarray:
    key = hashlib.sha256(x.tobytes() + str(sr).encode() + MODEL.name.encode()).hexdigest()[:16]
    f = REF / f"{key}.npy"
    if f.exists():
        return np.load(f)
    import threading

    import torch
    from demucs.pretrained import get_model
    from dj_track_analyzer import cues

    if "model" not in cues._sep or cues._sep["device"] != "cpu":
        cues._sep.update(model=get_model("htdemucs").eval().cpu(), device="cpu", lock=threading.Lock())
    with torch.no_grad():
        st, out_sr = cues.demucs_stems(x, sr)
    assert out_sr == 44100
    REF.mkdir(parents=True, exist_ok=True)
    np.save(f, st.numpy())
    return st.numpy()


def rust_stems(x: np.ndarray, sr: int, device: str, tmp: Path) -> tuple[np.ndarray, str, float]:
    i, o = tmp / "in.f32", tmp / "out.f32"
    x.astype("<f4").tofile(i)
    t0 = time.time()
    r = subprocess.run([PROBE, "stems", MODEL, i, str(sr), o, device], capture_output=True, text=True)
    if r.returncode:
        raise SystemExit(f"demucs-probe failed: {r.stderr[-800:]}")
    st = np.fromfile(o, "<f4")
    dev = next((ln.split()[1] for ln in r.stderr.splitlines() if ln.startswith("device ")), "?")
    return st.reshape(4, 2, -1), dev, time.time() - t0


def beats(st: np.ndarray) -> np.ndarray:
    """Per-beat level of each stem against the mix, dB to 0.1, as cues.separate_parts measures (126 BPM)."""
    m = st.mean(1)
    mix = m.sum(0)
    nb = max(1, int(round(len(mix) / 44100 * 126 / 60)))
    hop = len(mix) // nb
    db = lambda y: 10 * np.log10(np.mean(y ** 2) + 1e-12)  # noqa: E731
    return np.array([[round(db(m[j, k * hop:(k + 1) * hop]) - db(mix[k * hop:(k + 1) * hop]), 1) for k in range(nb)]
                     for j in range(4)])


def check_resample(tmp: Path) -> int:
    import julius
    import torch

    bad = 0
    for old, new, n in [(48000, 44100, 48000 * 3 + 17), (22050, 44100, 22050 * 2 + 5), (96000, 44100, 96000 + 3),
                        (32000, 44100, 32000 * 2), (44100, 48000, 44100 + 1)]:
        x = np.random.default_rng(n).normal(0, 0.3, n).astype(np.float32)
        x.astype("<f4").tofile(tmp / "r.f32")
        subprocess.run([PROBE, "resample", tmp / "r.f32", str(old), str(new), tmp / "o.f32"], check=True)
        got = np.fromfile(tmp / "o.f32", "<f4")
        want = julius.resample_frac(torch.from_numpy(x), old, new).numpy()
        exact = n * new // old
        m = min(len(got), len(want))
        err = float(np.abs(got[:m] - want[:m]).max() / np.abs(want).max())
        ok = err < 1e-5 and len(got) == exact and len(want) in (exact, exact + 1)
        bad += not ok
        print(f"  resample {old}->{new} n={n}: rel max err {err:.1e}, length {len(got)} (julius {len(want)})"
              + ("" if ok else "  FAIL"))
    return bad


def main(plant: str | None) -> int:
    if not MODEL.exists() or not PROBE.exists():
        print(f"demucs: needs {MODEL} and {PROBE} (cargo build --release -p demucs)")
        return 1
    devices = ["cpu"] + (["coreml"] if sys.platform == "darwin" else [])
    bad = total = 0
    with tempfile.TemporaryDirectory() as t:
        tmp = Path(t)
        bad += check_resample(tmp)
        total += 5
        for ci, (name, make, sr) in enumerate(CASES):
            x = make()
            t0 = time.time()
            want = python_stems(x, sr)
            tp = time.time() - t0
            wb = beats(want)
            for dev in devices:
                got, used, tr = rust_stems(x, sr, dev, tmp)
                if plant == "plant" and ci == 2 and dev == "cpu":
                    got[1, :, :44100] *= 1.05  # the bass's first second 5% louder
                total += 1
                if got.shape != want.shape:
                    bad += 1
                    print(f"  {name} [{dev}]: shape {got.shape} vs python {want.shape}  FAIL")
                    continue
                snr = [10 * math.log10(np.sum(want[j].astype(np.float64) ** 2)
                                       / (np.sum((want[j].astype(np.float64) - got[j]) ** 2) + 1e-30)) for j in range(4)]
                d = np.abs(beats(got) - wb)
                ok = min(snr) >= MIN_SNR and not (d > 0).any() and used == dev
                bad += not ok
                print(f"  {name} [{used}]: SNR dB " + " ".join(f"{v:.1f}" for v in snr)
                      + f" | per-beat dB {int((d > 0).sum())} of {d.size} differ | rust {tr:.1f}s python {tp:.1f}s"
                      + ("" if ok else "  FAIL"), flush=True)
    print(f"demucs: {total - bad} of {total} pass")
    return bad


if __name__ == "__main__":
    raise SystemExit(1 if main(sys.argv[1] if len(sys.argv) > 1 else None) else 0)

"""Probe C (docs/RUST.md stage 0), the Python half: run analysis.load_audio on each track, exactly as the app
does (PyAV 18.1), and save its outputs for the Rust half (src/main.rs) to compare with.

    python dump.py <tracks.txt> <out dir>

Writes <out>/<nn>/stereo.bin, mono44.bin, mono16.bin (raw float32), track (its path) and meta: the rate, the
channel count, seconds in decode and seconds in all of load_audio. A track PyAV can't read gets meta
"error <message>" instead, so the Rust half checks that it fails too."""
import sys
import time
from pathlib import Path

import numpy as np

from dj_track_analyzer import analysis


def main(tracks: Path, out: Path) -> None:
    analysis.pyav(), analysis.dsp()  # imports outside the timings
    decode, spent = analysis.decode, {}

    def timed(p):
        t = time.perf_counter()
        r = decode(p)
        spent["decode"] = time.perf_counter() - t
        spent["nch"] = r[2]
        return r

    analysis.decode = timed  # load_audio looks the name up in its module
    paths = [Path(p) for p in tracks.read_text().splitlines() if p.strip()]
    for i, p in enumerate(paths):
        d = out / f"{i:02d}"
        d.mkdir(parents=True, exist_ok=True)
        (d / "track").write_text(str(p) + "\n")
        t = time.perf_counter()
        try:
            stereo, mono44, mono16, sr = analysis.load_audio(p)
        except Exception as e:  # noqa: BLE001 - recorded for the comparison
            (d / "meta").write_text(f"error {type(e).__name__}: {e}\n")
            print(f"[{i + 1}/{len(paths)}] {p.name}: error {type(e).__name__}: {e}", flush=True)
            continue
        load = time.perf_counter() - t
        for name, a in (("stereo", stereo), ("mono44", mono44), ("mono16", mono16)):
            assert a.dtype == np.float32, (name, a.dtype)
            (d / f"{name}.bin").write_bytes(np.ascontiguousarray(a).tobytes())
        (d / "meta").write_text(f"{int(sr)} {spent['nch']} {spent['decode']:.4f} {load:.4f}\n")
        print(f"[{i + 1}/{len(paths)}] {p.name}: {len(stereo) / sr:.0f} s at {int(sr)} Hz, decode "
              f"{spent['decode']:.2f} s, load_audio {load:.2f} s", flush=True)


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))

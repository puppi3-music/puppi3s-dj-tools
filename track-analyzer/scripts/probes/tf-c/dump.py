"""Probe A (docs/RUST.md stage 0), the Python half: decode each track as the app does, run EffNet, the 400-style
head and MAEST through Python TF 2.15 (analysis.Graph and Head), and save every tensor fed to a session and every
tensor it returned, so the Rust half (src/main.rs) can feed the same bytes to the TF C library and compare.

    python dump.py <tracks.txt> <out dir>

Writes <out>/<nn>/calls.txt (one session run per line: graph, input name, file, shape, then name, file, shape per
output) with the raw float32 files next to it, and <out>/<nn>/python_seconds (time inside session.run, by graph)."""
import sys
import time
from pathlib import Path

import numpy as np

from dj_track_analyzer import analysis


class Recorder:
    """Stands in for a tf.compat.v1.Session: runs the real one and records exactly what it was fed and gave."""

    def __init__(self, sess, graph):
        self.sess, self.graph, self.dir, self.calls, self.seconds = sess, graph, None, None, None

    def run(self, fetches, feed_dict):
        t = time.perf_counter()
        got = self.sess.run(fetches, feed_dict)
        self.seconds[self.graph] = self.seconds.get(self.graph, 0.0) + time.perf_counter() - t
        names, outs = (fetches, got) if isinstance(fetches, list) else ([fetches], [got])
        (feed_name, feed), = feed_dict.items()
        n = len(self.calls)
        fields = [self.graph] + save(self.dir, f"{n:03d}_in", feed_name, feed)
        for k, (name, out) in enumerate(zip(names, outs)):
            fields += save(self.dir, f"{n:03d}_out{k}", name, out)
        self.calls.append("\t".join(fields))
        return got


def save(d: Path, stem: str, name: str, a) -> list[str]:
    a = np.asarray(a)
    assert a.dtype == np.float32, (name, a.dtype)
    (d / f"{stem}.bin").write_bytes(np.ascontiguousarray(a).tobytes())
    return [name, f"{stem}.bin", ",".join(map(str, a.shape))]


def main(tracks: Path, out: Path) -> None:
    m = analysis.style_models()
    mm = analysis.maest_model()
    assert mm is not None, analysis._maest.get("why")
    recs = [Recorder(m["embed"]._sess, "effnet"), Recorder(m["styles"]._sess, "styles"),
            Recorder(mm["model"]._sess, "maest")]
    m["embed"]._sess, m["styles"]._sess, mm["model"]._sess = recs
    paths = [Path(p) for p in tracks.read_text().splitlines() if p.strip()]
    for i, p in enumerate(paths):
        d = out / f"{i:02d}"
        d.mkdir(parents=True, exist_ok=True)
        calls, seconds = [], {}
        for r in recs:
            r.dir, r.calls, r.seconds = d, calls, seconds
        t = time.perf_counter()
        _, _, mono16, _ = analysis.load_audio(p)
        decode = time.perf_counter() - t
        analysis.run_style_model(mono16)
        preds, _ = analysis.run_maest(mono16)
        assert preds is not None, analysis._maest.get("why")
        (d / "calls.txt").write_text("\n".join(calls) + "\n")
        (d / "python_seconds").write_text(" ".join(f"{k}={v:.3f}" for k, v in seconds.items()) + "\n")
        (d / "track").write_text(str(p) + "\n")
        print(f"[{i + 1}/{len(paths)}] {p.name}: {len(calls)} runs, {len(mono16) / 16000:.0f} s of audio, "
              f"decode {decode:.1f} s, TF " + ", ".join(f"{k} {v:.1f} s" for k, v in seconds.items()), flush=True)


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))

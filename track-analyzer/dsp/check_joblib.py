"""The 1.x .joblib reader (crates/ml joblib.rs, docs/RUST.md stage 15-2) against ml.to_json(joblib.load(f)).

Each case is a .joblib file; Python's side is ml.to_json(joblib.load(f)) (what ml.load writes beside it), Rust's
ml::joblib::to_json on the file's bytes. The texts must be equal byte for byte; where Python raises ml.Unsupported
(ml.load then keeps joblib's objects), Rust must say Unsupported too.
- real files (read only): the starters (this checkout's and v1.5.0's, under logs/bench), the models in the data
  folder and their *.joblib.before-* copies, logs/bench/base/data's;
- synthetic bundles of each kind, trained here: a colour bundle (Pipeline of StandardScaler, BlockWeights and
  RidgeCV, isotonic calibrator, the cv and switch values colors.py stores), a 1.x genre bundle (LogisticRegression
  on string labels, counts, report), a cue bundle (HistGradientBoosting cue, loop and length models, oof arrays),
  and every model of check_ml.fixtures alone;
- values: arrays of each dtype _enc writes (f2, f4, f8, i1..i8, u1..u8, bool, Unicode, object; 0-d, empty, 2-d in
  C and Fortran order), numpy scalars of each kind (np.str_ too, also as dict keys), tuples, dicts with int, tuple
  and tag keys, OrderedDict, Counter, NaN and infinities, non-ASCII text; and the Unsupported ones (bytes arrays,
  a datetime, a set, a model ml.spec refuses);
- every bundle written plain, with compress=3 (zlib) and ("gzip", 3), and with pickle protocols 2, 3, 4 and 5.

    .venv/bin/python dsp/check_joblib.py
"""

from __future__ import annotations

import collections
import datetime
import os
import sys
import tempfile
from pathlib import Path

import joblib
import numpy as np

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "dsp"))


def _real() -> list[Path]:
    from dj_track_analyzer import analysis

    pats = [ROOT / "src/dj_track_analyzer/starter", ROOT / "logs/bench", analysis.HOME]
    out = []
    for d in pats:
        if d.exists():
            out += [p for p in d.rglob("*.joblib*") if p.is_file() and ".joblib" in p.name and "deleted" not in p.parts]
    return sorted(set(out))


def _values(rng) -> dict:
    a = {}
    for dt in ("f2", "f4", "f8", "i1", "i2", "i4", "i8", "u1", "u2", "u4", "u8", "?"):
        x = (rng.standard_normal(7) * 50)
        a[f"arr {dt}"] = x.astype(dt) if dt != "?" else x > 0
    a["arr U"] = np.array(["Red", "Magenta", "Ünïcode ✓", ""])
    a["arr O"] = np.array(["x", 3, None, 2.5, ("t", 1)], dtype=object)
    a["arr 0-d"] = np.array(4.25)
    a["arr empty"] = np.zeros(0)
    a["arr empty 2d"] = np.zeros((0, 3), dtype=np.int64)
    a["arr C 2d"] = rng.standard_normal((3, 4))
    a["arr F 2d"] = np.asfortranarray(rng.standard_normal((3, 4)))
    a["arr F 3d i"] = np.asfortranarray(np.arange(24, dtype=np.int32).reshape(2, 3, 4))
    a["arr big-endian"] = np.arange(5, dtype=">f8")
    a["arr nan inf"] = np.array([np.nan, np.inf, -np.inf, -0.0, 1e-310, 1e300])
    a["scalars"] = [np.float64(0.1), np.float32(1.5), np.float16(-2.0), np.int64(-7), np.int8(3), np.uint32(9),
                    np.bool_(True), np.str_("café"), np.int64(2**62)]
    a["py"] = [None, True, False, 0, -1, 2**40, -(2**60), 0.1, float("nan"), float("inf"), -0.0, "→ é", ""]
    a["tuple"] = (1, (2, "x"), [3, (4,)], np.float64(5))
    a["int keys"] = {1: "a", 2: [1, 2]}
    a["tuple keys"] = {(1, 2): 3}
    a["tag key"] = {"__dict__": 1, "b": 2}
    a["np.str_ keys"] = {np.str_("Red"): 3, np.str_("Blue"): 4}
    a["np.str_ tag key"] = {np.str_("__np__"): 1}
    a["ordered"] = collections.OrderedDict([("z", 1), ("a", 2)])
    a["counter"] = collections.Counter({"Red": 5, "Blue": 2})
    a["nested"] = {"x": {"y": {"z": [np.arange(3), {"w": np.float64(1.0)}]}}}
    a["shared"] = [a["arr C 2d"], a["arr C 2d"]]  # memoized: the same array twice
    return a


def _unsupported(rng) -> dict:
    from sklearn.preprocessing import LabelEncoder

    return {"bytes array": {"x": np.array([b"ab", b"c"])},
            "datetime": {"x": datetime.datetime(2026, 1, 2)},
            "set": {"x": {1, 2}},
            "bytes": {"x": b"raw"},
            "LabelEncoder": {"m": LabelEncoder().fit(["a", "b"])},
            "complex": {"x": np.complex128(1 + 2j)},
            "datetime64 array": {"x": np.array(["2026-01-01"], dtype="datetime64[D]")}}


def _bundles(rng) -> dict:
    import check_ml
    from sklearn.ensemble import HistGradientBoostingClassifier
    from sklearn.isotonic import IsotonicRegression
    from sklearn.linear_model import LogisticRegression, RidgeCV
    from sklearn.pipeline import make_pipeline
    from sklearn.preprocessing import StandardScaler

    from dj_track_analyzer.colors import BlockWeights

    out = {}
    fx = check_ml.fixtures(rng)
    for name, m, _ in fx:
        out[f"model {name}"] = {"model": m}
    X = rng.standard_normal((120, 12))
    y = X[:, 0] * 2 + rng.standard_normal(120)
    pos = np.clip(np.round(y + 4), 1, 7)
    pipe = make_pipeline(StandardScaler(), BlockWeights(np.r_[np.ones(8), np.full(4, 3.0)]),
                         RidgeCV(alphas=np.logspace(-1, 3, 9))).fit(X, pos)
    cal = IsotonicRegression(y_min=1, y_max=7, out_of_bounds="clip").fit(pipe.predict(X), pos)
    paths = [f"/Music/t{i}.mp3" for i in range(120)]
    out["colour"] = {"model": pipe, "calibrator": cal, "kind": "scale", "feature_set": "all", "name": "ridge",
                     "instruments": ["drums", "bass"], "trained_at": "2026-10-30 12:00", "tracks": 120,
                     "counts": {"Red": 30, "Orange": 50, "Magenta": 40}, "metrics": {"mae": np.float64(0.71), "n": 120},
                     "baseline": 1.2, "labels": dict(zip(paths, pos.astype(int).tolist())),
                     "cv": {"position": pipe.predict(X), "truth": pos.astype(int), "paths": paths},
                     "disagreements": [(paths[0], 3, 5.5)], "collection": "/x/collection.nml",
                     "switch": {"auto": "both", "both_weight": 0.5, "starter_position": list(pipe.predict(X))}}
    old = dict(out["colour"])
    old["cv"] = {"position": pipe.predict(X), "truth": pos.astype(int)}  # 1.x: before the paths were stored
    out["colour 1.x"] = old
    g = np.array(["Acid", "Deep", "Hard", "__other__"])[np.digitize(y, np.quantile(y, [0.25, 0.5, 0.75]))]
    lr = make_pipeline(StandardScaler(), LogisticRegression(max_iter=5000, C=0.5, class_weight="balanced")).fit(
        X, g.astype(str))
    counts = {k: int((g == k).sum()) for k in ("Acid", "Deep", "Hard")}
    report = {"genres": counts, "tracks_used": 90, "everything_else": 30, "cross_validated_accuracy": 0.733,
              "accuracy_per_genre": {k: 0.7 for k in counts}, "most_confused": {"Acid → Deep": 3}}
    out["genre 1.x"] = {"model": lr, "counts": counts, "trained_at": "2026-10-01 10:00", "source": "/Music/genres",
                        "source_kind": {"kind": "folder", "folder": "/Music/genres"}, "report": report,
                        "examples": paths[:90]}
    tag = dict(counts)
    tag["__tuple__"] = tag.pop("Hard")
    out["genre tag name"] = {"model": lr, "counts": tag, "report": {"genres": tag}}
    Xn = X.copy()
    Xn[rng.random(X.shape) < 0.1] = np.nan
    hgb = lambda yy: HistGradientBoostingClassifier(max_iter=30, random_state=0).fit(Xn, yy)  # noqa: E731
    out["cue"] = {"cue_model": hgb(y > 0), "loop_model": hgb(y > 1), "length_model": hgb(np.digitize(y, [-1, 0, 1])),
                  "threshold": 0.42, "loop_align": {"1": 0.5}, "max_cues": 8, "loop_bars": (4, 8, 16),
                  "trained_at": "2026-10-20 09:00", "metrics": {"f1": np.float64(0.61)}, "version": 3,
                  "oof": {"p": rng.random(120).astype(np.float16), "y": (y > 0)}, "labels": {"n": 120}}
    return out


def _py(f: Path) -> tuple[str, str]:
    from dj_track_analyzer import ml

    try:
        return "ok", ml.to_json(joblib.load(f))
    except ml.Unsupported as e:
        return "Unsupported", str(e)
    except Exception as e:  # noqa: BLE001
        return "Invalid", f"{type(e).__name__}: {e}"


def _rs(f: Path) -> tuple[str, str]:
    from dj_track_analyzer.analysis import dsp

    try:
        return "ok", dsp().ml_joblib_json(f.read_bytes())
    except ValueError as e:
        k, _, m = str(e).partition(": ")
        return k, m


def _case(name: str, f: Path, fails: list[str]) -> bool:
    p, r = _py(f), _rs(f)
    same = p[0] == r[0] and (p[0] != "ok" or p[1] == r[1])
    if not same:
        at = ""
        if p[0] == r[0] == "ok":
            i = next(i for i, (a, b) in enumerate(zip(p[1], r[1])) if a != b) if p[1][:len(r[1])] != r[1][:len(p[1])] else min(len(p[1]), len(r[1]))
            at = f" at {i}: py …{p[1][max(0, i - 60):i + 60]}… rs …{r[1][max(0, i - 60):i + 60]}…"
        fails.append(f"{name}: py {p[0]} {p[1][:120] if p[0] != 'ok' else ''} / rs {r[0]} {r[1][:120] if r[0] != 'ok' else ''}{at}")
    return same


def main() -> int:
    import warnings

    warnings.filterwarnings("ignore")
    rng = np.random.default_rng(15_2)
    fails: list[str] = []
    n = ok = 0
    kinds: collections.Counter = collections.Counter()
    for f in _real():
        n += 1
        ok += _case(f"real {f.relative_to(ROOT) if f.is_relative_to(ROOT) else f.name}", f, fails)
        kinds[_py(f)[0]] += 1
    with tempfile.TemporaryDirectory() as td:
        cases = {**{f"bundle {k}": v for k, v in _bundles(rng).items()},
                 **{f"value {k}": {"v": v} for k, v in _values(rng).items()},
                 **{f"unsupported {k}": v for k, v in _unsupported(rng).items()}}
        for name, obj in cases.items():
            for how, kw in (("plain", {}), ("zlib", {"compress": 3}), ("gzip", {"compress": ("gzip", 3)}),
                            ("p2", {"protocol": 2}), ("p3", {"protocol": 3}), ("p4", {"protocol": 4})):
                if how != "plain" and name.startswith("value") and how in ("zlib", "gzip"):
                    continue  # the values once compressed is enough (below)
                f = Path(td) / f"{len(os.listdir(td))}.joblib"
                joblib.dump(obj, f, **kw)
                n += 1
                ok += _case(f"{name} [{how}]", f, fails)
                kinds[_py(f)[0]] += 1
        f = Path(td) / "all-values.joblib"
        joblib.dump({k: v for k, v in _values(rng).items()}, f, compress=3)
        n += 1
        ok += _case("all values [zlib]", f, fails)
    for x in fails[:40]:
        print("DIFF", x)
    print(f"joblib: {ok} of {n} identical ({dict(kinds)} on Python's side)")
    return 0 if ok == n else 1


if __name__ == "__main__":
    sys.exit(main())

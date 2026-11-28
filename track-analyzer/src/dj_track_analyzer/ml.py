"""The app's saved models as JSON, predicted in Rust (crates/ml; docs/RUST.md stage 6).

Colours and genres (crates/ml train.rs, stage 7) and cues (boost.rs, stage 8) train on the Rust fits and are saved
straight to `.json` (`save`); older `.joblib` bundles (trained before that, or the starters made from them) still load. `load` reads the `.json`
beside each such bundle instead: written here the first time (and again whenever the joblib is newer), with every sklearn model in it replaced by a `RustModel`, which predicts as sklearn does (crates/ml says how
exactly) and answers to the same `predict`, `predict_proba` and `classes_`. The rest of the bundle (counts, metrics,
labels, out-of-fold scores...) round-trips exactly: arrays keep their dtype and shape, tuples stay tuples, numpy
scalars stay numpy scalars, dicts with non-string keys keep their keys.

A bundle holding anything else (a model type crates/ml doesn't know, the tests' stand-in models) is used as
joblib loads it; so is every bundle with python=True (the reference, for dsp/check_ml.py) or on a module built
before stage 6.
"""
from __future__ import annotations

import json
import os
from pathlib import Path

import numpy as np

FORMAT = 1  # the JSON layout below; a file of another version is exported again
TAGS = ("__ndarray__", "__tuple__", "__dict__", "__np__", "__model__")


class Unsupported(TypeError):
    """Something in a bundle the JSON can't hold."""


def _f(a) -> list:
    return np.asarray(a, dtype=np.float64).tolist()


def spec(est) -> dict:
    """The JSON spec crates/ml reads for one fitted estimator (Unsupported for the rest)."""
    name = type(est).__name__
    if name == "Pipeline":
        steps = [s for _, s in est.steps if s not in (None, "passthrough")]
        for s in steps[:-1]:
            if type(s).__name__ not in ("StandardScaler", "BlockWeights", "PCA"):
                raise Unsupported(f"pipeline step {type(s).__name__}")
        return {"type": "pipeline", "steps": [spec(s) for s in steps]}
    if name == "StandardScaler":
        if not (est.with_mean or est.with_std):
            raise Unsupported("a StandardScaler that does nothing")
        return {"type": "standard_scaler", "mean": _f(est.mean_) if est.with_mean else None,
                "scale": _f(est.scale_) if est.with_std else None}
    if name == "BlockWeights":
        return {"type": "block_weights", "weights": _f(est.weights)}
    if name == "PCA":
        if est.whiten:
            raise Unsupported("PCA with whiten")
        return {"type": "pca", "mean": _f(est.mean_), "components": _f(est.components_)}
    if name in ("Ridge", "RidgeCV", "LinearRegression"):
        if np.ndim(est.coef_) != 1:
            raise Unsupported(f"{name} with several targets")
        return {"type": "linear", "coef": _f(est.coef_), "intercept": float(est.intercept_)}
    if name in ("LogisticRegression", "LogisticRegressionCV"):
        if getattr(est, "multi_class", "deprecated") not in ("auto", "deprecated", "multinomial"):
            raise Unsupported(f"{name} with multi_class={est.multi_class!r}")
        return {"type": "logistic", "coef": _f(est.coef_), "intercept": _f(est.intercept_),
                "n_classes": len(est.classes_), "classes": _enc(est.classes_)}
    if name == "KNeighborsRegressor":
        if est.effective_metric_ != "euclidean" or est.weights not in ("uniform", "distance") or np.ndim(est._y) != 1:
            raise Unsupported(f"KNeighborsRegressor with {est.effective_metric_}, weights {est.weights!r}")
        return {"type": "knn", "fit_x": _f(est._fit_X), "y": _f(est._y), "n_neighbors": int(est.n_neighbors),
                "weights": est.weights}
    if name == "IsotonicRegression":
        if est.out_of_bounds not in ("clip", "nan") or len(est.X_thresholds_) < 2:
            raise Unsupported(f"IsotonicRegression with out_of_bounds={est.out_of_bounds!r}")
        return {"type": "isotonic", "x": _f(est.X_thresholds_), "y": _f(est.y_thresholds_),
                "x_min": float(est.X_min_), "x_max": float(est.X_max_), "out_of_bounds": est.out_of_bounds}
    if name == "HistGradientBoostingClassifier":
        if est._preprocessor is not None or est.is_categorical_ is not None:
            raise Unsupported("HistGradientBoostingClassifier with categorical features")
        trees = []
        for it in est._predictors:
            row = []
            for p in it:
                n = p.nodes
                if n["is_categorical"].any():
                    raise Unsupported("a categorical split")
                row.append({"feature": n["feature_idx"].tolist(), "threshold": _f(n["num_threshold"] + 0.0),
                            "missing_left": n["missing_go_to_left"].astype(bool).tolist(),
                            "left": n["left"].tolist(), "right": n["right"].tolist(),
                            "leaf": n["is_leaf"].astype(bool).tolist(), "value": _f(n["value"])})
            trees.append(row)
        return {"type": "hgb", "n_classes": len(est.classes_), "n_features": int(est._n_features),
                "baseline": _f(np.ravel(est._baseline_prediction)), "trees": trees, "classes": _enc(est.classes_)}
    raise Unsupported(f"{type(est).__module__}.{name}")


HGB_NODE = ("feature", "threshold", "missing_left", "left", "right", "leaf", "value")


def hgb_spec(text: str) -> dict:
    """The spec crates/ml's HistGradientBoosting fit returns (ml_hgb_fit), as `spec` writes sklearn's: the fields
    predicting needs (not sklearn's count, depth, gain, bin_threshold or the early-stopping scores), the
    thresholds' -0.0 as 0.0 (a split on either sign sends every value the same way). So a model trained in Rust saves
    the same JSON as sklearn's would, byte for byte (dsp/check_train.py)."""
    d = json.loads(text)
    trees = [[{k: ([t + 0.0 for t in node[k]] if k == "threshold" else node[k]) for k in HGB_NODE} for node in it]
             for it in d["trees"]]
    return {"type": "hgb", "n_classes": d["n_classes"], "n_features": d["n_features"], "baseline": d["baseline"],
            "trees": trees}


def _enc(o):
    if isinstance(o, np.generic):  # before the Python types: np.float64 is a float, np.str_ a str
        if o.dtype.kind not in "biufU":
            raise Unsupported(f"a numpy {o.dtype}")
        return {"__np__": o.dtype.str, "value": o.item()}
    if o is None or isinstance(o, (bool, int, float, str)):
        return o
    if isinstance(o, np.ndarray):
        if o.dtype.kind not in "biufUSO":
            raise Unsupported(f"an array of {o.dtype}")
        data = [_enc(x) for x in o.ravel().tolist()] if o.dtype.kind in "OS" else o.ravel().tolist()
        if o.dtype.kind == "S":
            raise Unsupported("an array of bytes")
        return {"__ndarray__": {"dtype": o.dtype.str if o.dtype.kind != "O" else "object", "shape": list(o.shape),
                                "data": data}}
    if isinstance(o, tuple):
        return {"__tuple__": [_enc(x) for x in o]}
    if isinstance(o, list):
        return [_enc(x) for x in o]
    if isinstance(o, dict):
        if all(isinstance(k, str) for k in o) and not any(k in TAGS for k in o):
            return {k: _enc(v) for k, v in o.items()}
        return {"__dict__": [[_enc(k), _enc(v)] for k, v in o.items()]}
    if isinstance(o, RustModel):
        return {"__model__": o.spec}
    if hasattr(o, "fit") and hasattr(o, "get_params"):
        return {"__model__": spec(o)}
    raise Unsupported(type(o).__name__)


def _dec(o):
    if isinstance(o, list):
        return [_dec(x) for x in o]
    if not isinstance(o, dict):
        return o
    if len(o) == 1:
        (k, v), = o.items()
        if k == "__ndarray__":
            data = [_dec(x) for x in v["data"]] if v["dtype"] == "object" else v["data"]
            a = np.empty(len(data), dtype=object) if v["dtype"] == "object" else None
            if a is not None:
                a[:] = data
            else:
                a = np.array(data, dtype=np.dtype(v["dtype"])) if data else np.empty(0, dtype=np.dtype(v["dtype"]))
            return a.reshape(v["shape"])
        if k == "__tuple__":
            return tuple(_dec(x) for x in v)
        if k == "__dict__":
            return {_dec(a): _dec(b) for a, b in v}
        if k == "__model__":
            return RustModel(v)
    if set(o) == {"__np__", "value"}:
        return np.dtype(o["__np__"]).type(o["value"])
    return {k: _dec(v) for k, v in o.items()}


def to_json(bundle: dict) -> str:
    """The bundle as JSON (Unsupported when something in it can't be written)."""
    return json.dumps({"format": FORMAT, "bundle": _enc(bundle)}, separators=(",", ":"), allow_nan=True)


def from_json(text: str) -> dict | None:
    d = json.loads(text)
    return _dec(d["bundle"]) if isinstance(d, dict) and d.get("format") == FORMAT else None


class RustModel:
    """A saved sklearn model predicted by crates/ml, with sklearn's predict / predict_proba / classes_."""

    def __init__(self, spec: dict):
        from .analysis import dsp

        self.spec = spec
        self._m = dsp().MlModel(json.dumps(spec, allow_nan=True))
        self.n_features_in_ = self._m.n_features
        self.kind = spec["steps"][-1]["type"] if spec["type"] == "pipeline" else spec["type"]
        last = spec["steps"][-1] if spec["type"] == "pipeline" else spec
        if "classes" in last:
            self.classes_ = _dec(last["classes"])

    def __repr__(self) -> str:
        return f"RustModel({self.kind}, {self.n_features_in_} features)"

    def _x(self, X) -> np.ndarray:
        X = np.asarray(X, dtype=np.float64)
        if self.kind == "isotonic":
            X = X.reshape(-1, 1)
        elif X.ndim != 2:
            raise ValueError(f"Expected a 2-d array, got {X.ndim}-d")
        if self.kind != "hgb" and not np.isfinite(X).all():  # as sklearn's check_array; trees take NaN as missing
            raise ValueError("Input contains NaN or infinity.")
        return np.ascontiguousarray(X)

    def predict(self, X) -> np.ndarray:
        X = self._x(X)
        out = np.frombuffer(self._m.predict(X), dtype=np.float64)
        if self._m.n_classes is not None:
            return self.classes_[out.astype(np.intp)]
        return out.copy()

    def predict_proba(self, X) -> np.ndarray:
        X = self._x(X)
        k = self._m.n_classes
        if k is None:
            raise AttributeError(f"{self.kind} has no predict_proba")
        return np.frombuffer(self._m.predict_proba(X), dtype=np.float64).reshape(len(X), k).copy()


def rust_ok() -> bool:
    from .analysis import dsp

    try:
        return getattr(dsp(), "MlModel", None) is not None
    except ImportError:
        return False


def json_path(path: Path) -> Path:
    return Path(path).with_suffix(".json")


def write_json(path: Path, bundle: dict | str) -> bool:
    """Writes the bundle's JSON (or that JSON text) beside `path`, atomically. False when the bundle can't be
    written as JSON or the folder can't be written to (an installed starter in a read-only place)."""
    js = json_path(path)
    try:
        text = bundle if isinstance(bundle, str) else to_json(bundle)
    except Unsupported:
        return False
    tmp = js.with_name(f".{js.name}.{os.getpid()}.tmp")
    try:
        tmp.write_text(text, encoding="utf-8")
        os.replace(tmp, js)
        return True
    except OSError:
        tmp.unlink(missing_ok=True)
        return False


def saved(path: Path) -> Path | None:
    """The file a model saved as `path` (my_colors.json) is in: that, else the `.joblib` of a model trained before
    stage 7 (still loaded, and exported to JSON beside it on first use), else None."""
    js, old = Path(path).with_suffix(".json"), Path(path).with_suffix(".joblib")
    if old.exists() and (not js.exists() or old.stat().st_mtime_ns > js.stat().st_mtime_ns):
        return old  # newer than its JSON (load exports it again), or never exported
    return js if js.exists() else None


def save(path: Path, bundle: dict) -> None:
    """Writes a bundle of RustModels (and plain data) as `path` (.json), atomically, and removes the `.joblib` it
    replaces, so an older model can never be picked up again in its place."""
    path = Path(path).with_suffix(".json")
    tmp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    try:
        tmp.write_text(to_json(bundle), encoding="utf-8")
        os.replace(tmp, path)
    finally:
        tmp.unlink(missing_ok=True)
    path.with_suffix(".joblib").unlink(missing_ok=True)


def from_spec(spec: str | dict, classes=None) -> RustModel:
    """A RustModel from the JSON spec a crates/ml trainer returns; `classes`, the labels its class codes stand for."""
    spec = json.loads(spec) if isinstance(spec, str) else spec
    if classes is not None:
        last = spec["steps"][-1] if spec["type"] == "pipeline" else spec
        last["classes"] = _enc(np.asarray(classes))
    return RustModel(spec)


def load(path: Path, python: bool = False):
    """The bundle saved at `path`: a `.json` written by `save`, or a `.joblib`, its models predicted in Rust from
    the JSON beside it (with python=True, or when that isn't possible, as joblib loads it)."""
    path = Path(path)
    if path.suffix == ".json":
        b = from_json(path.read_text(encoding="utf-8"))
        if b is None:
            raise ValueError(f"{path.name} is in a format this version can't read; train it again")
        return b
    import joblib

    if python or not rust_ok():
        return joblib.load(path)
    js = json_path(path)
    try:
        fresh = js.exists() and (not path.exists() or js.stat().st_mtime_ns >= path.stat().st_mtime_ns)
        if fresh:
            b = from_json(js.read_text(encoding="utf-8"))
            if b is not None:
                return b
    except (OSError, ValueError, KeyError):
        pass  # unreadable or half-written: export it again
    b = joblib.load(path)
    try:
        text = to_json(b)
    except Unsupported:
        return b
    write_json(path, text)
    return from_json(text)
